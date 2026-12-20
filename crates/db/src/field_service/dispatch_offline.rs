use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Row};
use telcore_core::{rank_technicians_for_dispatch, DispatchRecommendation, TechnicianCandidate};
use uuid::Uuid;

use crate::DbError;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpsertTechnicianProfileInput {
    pub user_id: Uuid,
    pub latitude: f64,
    pub longitude: f64,
    pub skills: Vec<String>,
    pub is_available: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OfflineWoSyncItemInput {
    pub client_sync_id: String,
    pub work_order_id: Uuid,
    pub technician_id: Option<Uuid>,
    pub notes: String,
    pub photos: Vec<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OfflineWoSyncOutcome {
    pub client_sync_id: String,
    pub work_order_id: Uuid,
    pub deduplicated: bool,
    pub photo_count: usize,
    pub synced_at: DateTime<Utc>,
}

pub async fn upsert_technician_profile(
    pool: &PgPool,
    input: UpsertTechnicianProfileInput,
) -> Result<(), DbError> {
    if !(-90.0..=90.0).contains(&input.latitude) || !(-180.0..=180.0).contains(&input.longitude) {
        return Err(DbError::Validation(
            "koordinat GPS teknisi tidak valid".into(),
        ));
    }
    sqlx::query(
        r#"
        INSERT INTO technician_profiles (user_id, latitude, longitude, skills, is_available, updated_at)
        VALUES ($1, $2, $3, $4, $5, NOW())
        ON CONFLICT (user_id)
        DO UPDATE SET latitude = EXCLUDED.latitude, longitude = EXCLUDED.longitude,
                      skills = EXCLUDED.skills, is_available = EXCLUDED.is_available, updated_at = NOW()
        "#,
    )
    .bind(input.user_id)
    .bind(input.latitude)
    .bind(input.longitude)
    .bind(&input.skills)
    .bind(input.is_available)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn recommend_auto_dispatch(
    pool: &PgPool,
    target_lat: f64,
    target_lon: f64,
    required_skill: &str,
) -> Result<Vec<DispatchRecommendation>, DbError> {
    let rows = sqlx::query(
        r#"
        SELECT tp.user_id, u.full_name, tp.latitude, tp.longitude, tp.skills,
               (SELECT COUNT(*)::int FROM field_work_orders wo
                WHERE wo.assigned_technician_id = tp.user_id
                  AND wo.status IN ('assigned', 'accepted', 'checked_in')) AS active_wo
        FROM technician_profiles tp
        JOIN users u ON u.id = tp.user_id
        WHERE tp.is_available = TRUE
        "#,
    )
    .fetch_all(pool)
    .await?;

    let candidates: Vec<TechnicianCandidate> = rows
        .into_iter()
        .map(|r| TechnicianCandidate {
            technician_id: r.get("user_id"),
            name: r.get("full_name"),
            latitude: r.get("latitude"),
            longitude: r.get("longitude"),
            skills: r.get("skills"),
            active_work_orders: r.get("active_wo"),
        })
        .collect();

    rank_technicians_for_dispatch(target_lat, target_lon, required_skill, &candidates)
        .map_err(|e| DbError::Validation(e.to_string()))
}

pub async fn sync_offline_work_order_submission(
    pool: &PgPool,
    input: OfflineWoSyncItemInput,
) -> Result<OfflineWoSyncOutcome, DbError> {
    let sync_id = input.client_sync_id.trim();
    if sync_id.is_empty() {
        return Err(DbError::Validation("client_sync_id wajib diisi".into()));
    }

    let photos_json =
        serde_json::to_value(&input.photos).map_err(|e| DbError::Validation(e.to_string()))?;

    let inserted = sqlx::query(
        r#"
        INSERT INTO offline_wo_sync_logs (client_sync_id, work_order_id, technician_id, notes, photos_json)
        VALUES ($1, $2, $3, $4, $5)
        ON CONFLICT (client_sync_id) DO NOTHING
        RETURNING synced_at
        "#,
    )
    .bind(sync_id)
    .bind(input.work_order_id)
    .bind(input.technician_id)
    .bind(input.notes.trim())
    .bind(&photos_json)
    .fetch_optional(pool)
    .await?;

    if let Some(row) = inserted {
        return Ok(OfflineWoSyncOutcome {
            client_sync_id: sync_id.to_string(),
            work_order_id: input.work_order_id,
            deduplicated: false,
            photo_count: input.photos.len(),
            synced_at: row.get("synced_at"),
        });
    }

    let existing = sqlx::query(
        "SELECT work_order_id, photos_json, synced_at FROM offline_wo_sync_logs WHERE client_sync_id = $1",
    )
    .bind(sync_id)
    .fetch_one(pool)
    .await?;

    let existing_photos: Vec<serde_json::Value> =
        serde_json::from_value(existing.get("photos_json")).unwrap_or_default();

    Ok(OfflineWoSyncOutcome {
        client_sync_id: sync_id.to_string(),
        work_order_id: existing.get("work_order_id"),
        deduplicated: true,
        photo_count: existing_photos.len(),
        synced_at: existing.get("synced_at"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::oss::carrier::*;
    use crate::test_fixtures::{
        seed_active_subscription, seed_branch, seed_customer_with_type, seed_package,
        seed_service_location, seed_user,
    };
    use crate::ticketing::kb_csat::*;
    use rust_decimal::Decimal;
    use serde_json::json;

    #[sqlx::test(migrations = "./migrations")]
    async fn carrier_oss_autodispatch_kb_offline_dedup_and_csat_nps_e2e(pool: PgPool) {
        let branch_id = seed_branch(&pool, "OPS-30", "Cabang Ops 30").await;
        let tech_id = seed_user(&pool, "tech_30", "tech30@telcore.local").await;
        let cust_id =
            seed_customer_with_type(&pool, "CUST-OPS-30", "PT Carrier Prima", "corporate").await;
        let loc_id = seed_service_location(&pool, cust_id, branch_id, "DC Cyber").await;
        let pkg_id = seed_package(&pool, "PKG-CAR-30", "IP Transit 1G", "15000000.0000").await;
        let sub_id = seed_active_subscription(&pool, "SUB-CAR-30", cust_id, loc_id, pkg_id).await;

        // 1. Carrier BGP/VLAN/Cross-Connect attributes
        let car = create_carrier_service(
            &pool,
            CreateCarrierServiceInput {
                subscription_id: sub_id,
                service_type: "bgp_transit".into(),
                asn: Some(138_999),
                bgp_peer_ip: Some("103.10.20.1".into()),
                vlan_id: Some(2100),
                svlan_id: Some(100),
                bandwidth_mbps: 1000,
                circuit_id: "CIR-CYBER-001".into(),
                dc_facility: Some("Cyber 1 Jakarta".into()),
                patch_panel_ref: Some("MMR-R04-P12".into()),
                loa_reference: Some("LOA-2026-001".into()),
            },
        )
        .await
        .expect("carrier");
        assert_eq!(car.asn, Some(138_999));
        assert_eq!(car.vlan_id, Some(2100));

        // 2. Technician profile & Auto-Dispatch recommendation
        upsert_technician_profile(
            &pool,
            UpsertTechnicianProfileInput {
                user_id: tech_id,
                latitude: 3.5952,
                longitude: 98.6722,
                skills: vec!["ftth".into(), "splicing".into()],
                is_available: true,
            },
        )
        .await
        .expect("profile");

        let recs = recommend_auto_dispatch(&pool, 3.5960, 98.6730, "splicing")
            .await
            .expect("dispatch");
        assert_eq!(recs.len(), 1);
        assert_eq!(recs[0].technician_id, tech_id);

        // 3. Knowledge Base & Runbook suggestion
        create_kb_article(
            &pool,
            CreateKbArticleInput {
                slug: "bgp-flap-runbook".into(),
                title: "Runbook Investigasi BGP Session Flap".into(),
                category: "incident".into(),
                body_markdown: "1. Cek optical power\n2. Cek hold timer BGP".into(),
                tags: vec!["bgp".into(), "flap".into(), "carrier".into()],
                created_by: Some(tech_id),
            },
        )
        .await
        .expect("kb");
        let suggested = suggest_kb_for_ticket(&pool, "incident", "BGP session flap carrier", 3)
            .await
            .expect("suggest");
        assert_eq!(suggested.len(), 1);
        assert_eq!(suggested[0].slug, "bgp-flap-runbook");

        // 4. Offline-First WO + photo sync idempotency (zero duplicates on replay)
        let wo_id: Uuid = sqlx::query_scalar(
            "INSERT INTO field_work_orders (wo_number, wo_kind, subscription_id, branch_id, assigned_technician_id, scheduled_at, status)
             VALUES ('WO-OFF-30', 'incident_repair', $1, $2, $3, NOW(), 'checked_in') RETURNING id",
        )
        .bind(sub_id)
        .bind(branch_id)
        .bind(tech_id)
        .fetch_one(&pool)
        .await
        .expect("wo");

        let first = sync_offline_work_order_submission(
            &pool,
            OfflineWoSyncItemInput {
                client_sync_id: "offline-sync-uuid-30".into(),
                work_order_id: wo_id,
                technician_id: Some(tech_id),
                notes: "Splicing ulang konektor SC/APC".into(),
                photos: vec![json!({"filename": "odp_after.jpg", "sha256": "abc123"})],
            },
        )
        .await
        .expect("first sync");
        assert!(!first.deduplicated);
        assert_eq!(first.photo_count, 1);

        let replay = sync_offline_work_order_submission(
            &pool,
            OfflineWoSyncItemInput {
                client_sync_id: "offline-sync-uuid-30".into(),
                work_order_id: wo_id,
                technician_id: Some(tech_id),
                notes: "Splicing ulang konektor SC/APC".into(),
                photos: vec![json!({"filename": "odp_after.jpg", "sha256": "abc123"})],
            },
        )
        .await
        .expect("replay sync");
        assert!(replay.deduplicated);

        // 5. CSAT/NPS survey recorded per ticket & aggregated per technician
        let ticket_id: Uuid = sqlx::query_scalar(
            "INSERT INTO tickets (ticket_number, ticket_type, category, subject, description, impact, urgency, priority, response_target_minutes, resolution_target_minutes, customer_id, subscription_id, branch_id, status)
             VALUES ('TKT-OPS-30', 'incident', 'connectivity', 'BGP Flap', 'Session down', 'high', 'medium', 'p2', 30, 240, $1, $2, $3, 'resolved') RETURNING id",
        )
        .bind(cust_id)
        .bind(sub_id)
        .bind(branch_id)
        .fetch_one(&pool)
        .await
        .expect("ticket");

        let survey = submit_csat_nps_survey(
            &pool,
            SubmitCsatNpsInput {
                ticket_id,
                technician_id: Some(tech_id),
                customer_id: cust_id,
                channel: "whatsapp".into(),
                csat_score: 5,
                nps_score: 10,
                feedback: "Penanganan sangat cepat".into(),
            },
        )
        .await
        .expect("survey");
        assert_eq!(survey.csat_score, 5);

        let analytics = get_csat_nps_analytics(&pool, Some(tech_id))
            .await
            .expect("analytics");
        assert_eq!(analytics.total_responses, 1);
        assert_eq!(analytics.avg_csat, Decimal::from(5));
        assert_eq!(analytics.nps_score, Decimal::from(100));
    }
}
