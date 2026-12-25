use rust_decimal::Decimal;
use serde_json::json;
use sqlx::PgPool;
use telcore_db::field_service::dispatch_offline::*;
use telcore_db::oss::carrier::*;
use telcore_db::test_fixtures::{
    seed_active_subscription, seed_branch, seed_customer_with_type, seed_package,
    seed_service_location, seed_user,
};
use telcore_db::ticketing::kb_csat::*;
use uuid::Uuid;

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
