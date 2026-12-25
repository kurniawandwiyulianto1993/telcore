use chrono::{Duration, Utc};
use sqlx::PgPool;
use telcore_core::{NasStrategy, NasVendorProfile, ProvisioningEventType};
use telcore_db::oss::provisioning::*;
use telcore_db::test_fixtures::seed_active_subscription_bundle;
use uuid::Uuid;

async fn seed_sub(pool: &PgPool) -> Uuid {
    let sfx = &Uuid::new_v4().to_string()[..6];
    seed_active_subscription_bundle(pool, &format!("PRV-{sfx}"))
        .await
        .subscription_id
}

#[sqlx::test(migrations = "./migrations")]
async fn provisioning_queue_enforces_idempotency_backoff_and_manual_retry(pool: PgPool) {
    let sub_id = seed_sub(&pool).await;

    upsert_nas_coa_config(
        &pool,
        UpsertNasCoaConfigInput {
            device_id: None,
            nas_ip: "10.250.0.1".into(),
            coa_port: Some(3799),
            vendor_profile: NasVendorProfile::AccelPpp,
            strategy: NasStrategy::Coa,
            secret_id: None,
            timeout_ms: Some(2000),
        },
    )
    .await
    .expect("nas cfg");

    let j1 = enqueue_provisioning_job(
        &pool,
        EnqueueProvisioningJobInput {
            idempotency_key: "idem-plan-change-001".into(),
            trace_id: "trace-001".into(),
            subscription_id: sub_id,
            event_type: ProvisioningEventType::ServicePlanChanged,
            username: "cust1@telcore.id".into(),
            nas_ip: "10.250.0.1".into(),
            coa_port: None,
            strategy: None,
            payload: serde_json::json!({"rate_limit": "50M/100M"}),
            max_attempts: Some(2),
        },
    )
    .await
    .expect("j1");

    // Duplicate idempotency_key returns same job ID without duplicating
    let j1_dup = enqueue_provisioning_job(
        &pool,
        EnqueueProvisioningJobInput {
            idempotency_key: "idem-plan-change-001".into(),
            trace_id: "trace-001".into(),
            subscription_id: sub_id,
            event_type: ProvisioningEventType::ServicePlanChanged,
            username: "cust1@telcore.id".into(),
            nas_ip: "10.250.0.1".into(),
            coa_port: None,
            strategy: None,
            payload: serde_json::json!({"rate_limit": "50M/100M"}),
            max_attempts: Some(2),
        },
    )
    .await
    .expect("j1 dup");
    assert_eq!(j1.id, j1_dup.id);
    assert_eq!(j1.packet_type, "coa_request");

    // Attempt 1 -> claim & fail -> retrying
    let claimed1 = claim_due_provisioning_jobs(&pool, Utc::now(), 10)
        .await
        .expect("claim 1");
    assert_eq!(claimed1.len(), 1);
    assert_eq!(claimed1[0].attempts, 1);

    let f1 = mark_provisioning_job_failure(
        &pool,
        j1.id,
        Some("CoA-NAK"),
        Some("Session Context Not Found"),
        "NAS returned CoA-NAK",
        1,
        30,
    )
    .await
    .expect("f1");
    assert_eq!(f1.status, "retrying");
    assert_eq!(f1.nas_response_code.as_deref(), Some("CoA-NAK"));

    // Attempt 2 -> claim in future & fail -> failed (exhausted max_attempts=2)
    let claimed2 = claim_due_provisioning_jobs(&pool, Utc::now() + Duration::seconds(10), 10)
        .await
        .expect("claim 2");
    assert_eq!(claimed2.len(), 1);
    assert_eq!(claimed2[0].attempts, 2);

    let f2 = mark_provisioning_job_failure(&pool, j1.id, None, None, "UDP timeout", 1, 30)
        .await
        .expect("f2");
    assert_eq!(f2.status, "failed");

    // NOC manual retry resets to queued
    let retried = manual_retry_provisioning_job(&pool, j1.id)
        .await
        .expect("manual retry");
    assert_eq!(retried.status, "queued");
    assert_eq!(retried.attempts, 0);
}
