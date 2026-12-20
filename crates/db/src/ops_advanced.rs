use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Row};
use telcore_core::{
    aggregate_csat_nps, rank_technicians_for_dispatch, suggest_kb_articles, validate_asn,
    validate_vlan_id, CsatNpsAnalytics, CsatNpsSample, DispatchRecommendation, KbArticleCandidate,
    TechnicianCandidate,
};
use uuid::Uuid;

use crate::DbError;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateCarrierServiceInput {
    pub subscription_id: Uuid,
    pub service_type: String,
    pub asn: Option<u32>,
    pub bgp_peer_ip: Option<String>,
    pub vlan_id: Option<i32>,
    pub svlan_id: Option<i32>,
    pub bandwidth_mbps: i32,
    pub circuit_id: String,
    pub dc_facility: Option<String>,
    pub patch_panel_ref: Option<String>,
    pub loa_reference: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CarrierServiceRecord {
    pub id: Uuid,
    pub subscription_id: Uuid,
    pub service_type: String,
    pub asn: Option<i64>,
    pub bgp_peer_ip: Option<String>,
    pub vlan_id: Option<i32>,
    pub svlan_id: Option<i32>,
    pub bandwidth_mbps: i32,
    pub circuit_id: String,
    pub dc_facility: Option<String>,
    pub patch_panel_ref: Option<String>,
    pub loa_reference: Option<String>,
    pub status: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpsertTechnicianProfileInput {
    pub user_id: Uuid,
    pub latitude: f64,
    pub longitude: f64,
    pub skills: Vec<String>,
    pub is_available: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateKbArticleInput {
    pub slug: String,
    pub title: String,
    pub category: String,
    pub body_markdown: String,
    pub tags: Vec<String>,
    pub created_by: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KbArticleRecord {
    pub id: Uuid,
    pub slug: String,
    pub title: String,
    pub category: String,
    pub body_markdown: String,
    pub tags: Vec<String>,
    pub created_at: DateTime<Utc>,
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubmitCsatNpsInput {
    pub ticket_id: Uuid,
    pub technician_id: Option<Uuid>,
    pub customer_id: Uuid,
    pub channel: String,
    pub csat_score: i32,
    pub nps_score: i32,
    pub feedback: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CsatNpsSurveyRecord {
    pub id: Uuid,
    pub ticket_id: Uuid,
    pub technician_id: Option<Uuid>,
    pub customer_id: Uuid,
    pub channel: String,
    pub csat_score: i32,
    pub nps_score: i32,
    pub feedback: String,
    pub submitted_at: DateTime<Utc>,
}

pub async fn create_carrier_service(
    pool: &PgPool,
    input: CreateCarrierServiceInput,
) -> Result<CarrierServiceRecord, DbError> {
    let stype = input.service_type.trim().to_ascii_lowercase();
    if !matches!(
        stype.as_str(),
        "bgp_transit" | "metro_e" | "leased_line" | "cross_connect"
    ) {
        return Err(DbError::Validation(
            "service_type carrier tidak valid".into(),
        ));
    }
    if let Some(asn) = input.asn {
        validate_asn(asn).map_err(|e| DbError::Validation(e.to_string()))?;
    }
    if let Some(vlan) = input.vlan_id {
        validate_vlan_id(vlan).map_err(|e| DbError::Validation(e.to_string()))?;
    }
    if let Some(svlan) = input.svlan_id {
        validate_vlan_id(svlan).map_err(|e| DbError::Validation(e.to_string()))?;
    }
    let circuit = input.circuit_id.trim().to_uppercase();
    if circuit.is_empty() || input.bandwidth_mbps <= 0 {
        return Err(DbError::Validation(
            "circuit_id dan bandwidth_mbps > 0 wajib diisi".into(),
        ));
    }

    let row = sqlx::query(
        r#"
        INSERT INTO carrier_services (
            subscription_id, service_type, asn, bgp_peer_ip, vlan_id, svlan_id,
            bandwidth_mbps, circuit_id, dc_facility, patch_panel_ref, loa_reference, status
        )
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, 'active')
        RETURNING id, subscription_id, service_type, asn, bgp_peer_ip, vlan_id, svlan_id,
                  bandwidth_mbps, circuit_id, dc_facility, patch_panel_ref, loa_reference, status, created_at
        "#,
    )
    .bind(input.subscription_id)
    .bind(&stype)
    .bind(input.asn.map(i64::from))
    .bind(input.bgp_peer_ip.as_deref().map(str::trim))
    .bind(input.vlan_id)
    .bind(input.svlan_id)
    .bind(input.bandwidth_mbps)
    .bind(&circuit)
    .bind(input.dc_facility.as_deref().map(str::trim))
    .bind(input.patch_panel_ref.as_deref().map(str::trim))
    .bind(input.loa_reference.as_deref().map(str::trim))
    .fetch_one(pool)
    .await
    .map_err(|e| match &e {
        sqlx::Error::Database(db) if db.is_unique_violation() => {
            DbError::Conflict("circuit_id sudah terdaftar".into())
        }
        _ => DbError::Sqlx(e),
    })?;

    Ok(CarrierServiceRecord {
        id: row.get("id"),
        subscription_id: row.get("subscription_id"),
        service_type: row.get("service_type"),
        asn: row.get("asn"),
        bgp_peer_ip: row.get("bgp_peer_ip"),
        vlan_id: row.get("vlan_id"),
        svlan_id: row.get("svlan_id"),
        bandwidth_mbps: row.get("bandwidth_mbps"),
        circuit_id: row.get("circuit_id"),
        dc_facility: row.get("dc_facility"),
        patch_panel_ref: row.get("patch_panel_ref"),
        loa_reference: row.get("loa_reference"),
        status: row.get("status"),
        created_at: row.get("created_at"),
    })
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

pub async fn create_kb_article(
    pool: &PgPool,
    input: CreateKbArticleInput,
) -> Result<KbArticleRecord, DbError> {
    let slug = input.slug.trim().to_ascii_lowercase();
    if slug.is_empty() || input.title.trim().is_empty() || input.body_markdown.trim().is_empty() {
        return Err(DbError::Validation(
            "slug, title, dan body_markdown KB wajib diisi".into(),
        ));
    }
    let row = sqlx::query(
        r#"
        INSERT INTO kb_articles (slug, title, category, body_markdown, tags, created_by)
        VALUES ($1, $2, $3, $4, $5, $6)
        RETURNING id, slug, title, category, body_markdown, tags, created_at
        "#,
    )
    .bind(&slug)
    .bind(input.title.trim())
    .bind(input.category.trim().to_ascii_lowercase())
    .bind(input.body_markdown.trim())
    .bind(&input.tags)
    .bind(input.created_by)
    .fetch_one(pool)
    .await
    .map_err(|e| match &e {
        sqlx::Error::Database(db) if db.is_unique_violation() => {
            DbError::Conflict("slug artikel KB sudah terdaftar".into())
        }
        _ => DbError::Sqlx(e),
    })?;

    Ok(KbArticleRecord {
        id: row.get("id"),
        slug: row.get("slug"),
        title: row.get("title"),
        category: row.get("category"),
        body_markdown: row.get("body_markdown"),
        tags: row.get("tags"),
        created_at: row.get("created_at"),
    })
}

pub async fn suggest_kb_for_ticket(
    pool: &PgPool,
    category: &str,
    query_text: &str,
    limit: usize,
) -> Result<Vec<KbArticleCandidate>, DbError> {
    let rows = sqlx::query(
        "SELECT id, slug, title, category, tags FROM kb_articles WHERE is_published = TRUE",
    )
    .fetch_all(pool)
    .await?;

    let articles: Vec<KbArticleCandidate> = rows
        .into_iter()
        .map(|r| KbArticleCandidate {
            id: r.get("id"),
            slug: r.get("slug"),
            title: r.get("title"),
            category: r.get("category"),
            tags: r.get("tags"),
        })
        .collect();

    Ok(suggest_kb_articles(category, query_text, &articles, limit))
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

pub async fn submit_csat_nps_survey(
    pool: &PgPool,
    input: SubmitCsatNpsInput,
) -> Result<CsatNpsSurveyRecord, DbError> {
    let channel = input.channel.trim().to_ascii_lowercase();
    if !matches!(channel.as_str(), "whatsapp" | "email" | "portal") {
        return Err(DbError::Validation(
            "channel survei harus whatsapp, email, atau portal".into(),
        ));
    }
    let _ = aggregate_csat_nps(&[CsatNpsSample {
        csat_score: input.csat_score,
        nps_score: input.nps_score,
    }])
    .map_err(|e| DbError::Validation(e.to_string()))?;

    let row = sqlx::query(
        r#"
        INSERT INTO csat_nps_surveys (ticket_id, technician_id, customer_id, channel, csat_score, nps_score, feedback)
        VALUES ($1, $2, $3, $4, $5, $6, $7)
        RETURNING id, ticket_id, technician_id, customer_id, channel, csat_score, nps_score, feedback, submitted_at
        "#,
    )
    .bind(input.ticket_id)
    .bind(input.technician_id)
    .bind(input.customer_id)
    .bind(&channel)
    .bind(input.csat_score)
    .bind(input.nps_score)
    .bind(input.feedback.trim())
    .fetch_one(pool)
    .await
    .map_err(|e| match &e {
        sqlx::Error::Database(db) if db.is_unique_violation() => {
            DbError::Conflict("survei CSAT/NPS untuk tiket ini sudah tercatat".into())
        }
        _ => DbError::Sqlx(e),
    })?;

    Ok(CsatNpsSurveyRecord {
        id: row.get("id"),
        ticket_id: row.get("ticket_id"),
        technician_id: row.get("technician_id"),
        customer_id: row.get("customer_id"),
        channel: row.get("channel"),
        csat_score: row.get("csat_score"),
        nps_score: row.get("nps_score"),
        feedback: row.get("feedback"),
        submitted_at: row.get("submitted_at"),
    })
}

pub async fn get_csat_nps_analytics(
    pool: &PgPool,
    technician_id: Option<Uuid>,
) -> Result<CsatNpsAnalytics, DbError> {
    let rows = match technician_id {
        Some(tid) => {
            sqlx::query(
                "SELECT csat_score, nps_score FROM csat_nps_surveys WHERE technician_id = $1",
            )
            .bind(tid)
            .fetch_all(pool)
            .await?
        }
        None => {
            sqlx::query("SELECT csat_score, nps_score FROM csat_nps_surveys")
                .fetch_all(pool)
                .await?
        }
    };

    let samples: Vec<CsatNpsSample> = rows
        .into_iter()
        .map(|r| CsatNpsSample {
            csat_score: r.get("csat_score"),
            nps_score: r.get("nps_score"),
        })
        .collect();

    aggregate_csat_nps(&samples).map_err(|e| DbError::Validation(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal::Decimal;
    use serde_json::json;

    #[sqlx::test(migrations = "./migrations")]
    async fn carrier_oss_autodispatch_kb_offline_dedup_and_csat_nps_e2e(pool: PgPool) {
        let branch_id: Uuid = sqlx::query_scalar(
            "INSERT INTO branches (code, name, is_active) VALUES ('OPS-30', 'Cabang Ops 30', true) RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .expect("branch");

        let tech_id: Uuid = sqlx::query_scalar(
            "INSERT INTO users (username, email, password_hash, full_name, is_active)
             VALUES ('tech_30', 'tech30@telcore.local', 'hash', 'Teknisi Lapangan 30', true) RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .expect("tech");

        let cust_id: Uuid = sqlx::query_scalar(
            "INSERT INTO customers (customer_code, customer_type, full_name, phone, billing_address)
             VALUES ('CUST-OPS-30', 'corporate', 'PT Carrier Prima', '081200030', 'Jakarta') RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .expect("cust");

        let loc_id: Uuid = sqlx::query_scalar(
            "INSERT INTO customer_service_locations (customer_id, branch_id, site_label, installation_address)
             VALUES ($1, $2, 'DC Cyber', 'Jakarta') RETURNING id",
        )
        .bind(cust_id)
        .bind(branch_id)
        .fetch_one(&pool)
        .await
        .expect("loc");

        let pkg_id: Uuid = sqlx::query_scalar(
            "INSERT INTO service_packages (code, name, download_mbps, upload_mbps, otc_amount, mrc_amount, sla_tier, radius_profile)
             VALUES ('PKG-CAR-30', 'IP Transit 1G', 1000, 1000, 0, 15000000, 'platinum', 'prof-bgp-1g') RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .expect("pkg");

        let sub_id: Uuid = sqlx::query_scalar(
            "INSERT INTO subscriptions (subscription_code, customer_id, service_location_id, package_id, status)
             VALUES ('SUB-CAR-30', $1, $2, $3, 'active') RETURNING id",
        )
        .bind(cust_id)
        .bind(loc_id)
        .bind(pkg_id)
        .fetch_one(&pool)
        .await
        .expect("sub");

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
