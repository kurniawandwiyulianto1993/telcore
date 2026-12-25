use chrono::Duration;
use chrono::Utc;
use serde_json::json;
use sqlx::PgPool;
use telcore_db::platform::outbox::*;

#[sqlx::test(migrations = "./migrations")]
async fn business_tx_rollback_leaves_zero_orphan_outbox_events(pool: PgPool) {
    let mut tx = pool.begin().await.expect("begin tx");

    sqlx::query("INSERT INTO branches (code, name) VALUES ($1, $2)")
        .bind("RB-01")
        .bind("Rollback Test Branch")
        .execute(&mut *tx)
        .await
        .expect("insert branch");

    let _ev = OutboxRepo::enqueue_in_tx(
        &mut tx,
        NewOutboxEvent {
            aggregate_type: "branch".to_string(),
            aggregate_id: "RB-01".to_string(),
            event_type: "branch.created".to_string(),
            subject: "telcore.platform.branch.created".to_string(),
            trace_id: "trace-rb-001".to_string(),
            payload: json!({"code": "RB-01"}),
            max_attempts: 3,
        },
    )
    .await
    .expect("enqueue in tx");

    // Simulate business failure -> rollback
    tx.rollback().await.expect("rollback");

    let due = OutboxRepo::fetch_due_pending(&pool, Utc::now() + Duration::minutes(1), 50)
        .await
        .expect("fetch due");
    assert!(
        due.is_empty(),
        "rolled-back transaction must leave ZERO outbox events"
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn exhausted_retries_move_event_to_dlq_and_requeue_restores_pending(pool: PgPool) {
    let ev = OutboxRepo::enqueue(
        &pool,
        NewOutboxEvent {
            aggregate_type: "branch".to_string(),
            aggregate_id: "DLQ-01".to_string(),
            event_type: "branch.created".to_string(),
            subject: "telcore.platform.branch.created".to_string(),
            trace_id: "trace-dlq-001".to_string(),
            payload: json!({"code": "DLQ-01"}),
            max_attempts: 2,
        },
    )
    .await
    .expect("enqueue");

    // Attempt 1 fails -> still pending
    let after_1 = OutboxRepo::record_failure(
        &pool,
        ev.id,
        "nats timeout #1",
        Utc::now() + Duration::seconds(5),
        false,
    )
    .await
    .expect("record failure 1")
    .expect("event exists");
    assert_eq!(after_1.status, "pending");
    assert_eq!(after_1.attempt_count, 1);

    // Attempt 2 fails -> moves to DLQ
    let after_2 = OutboxRepo::record_failure(
        &pool,
        ev.id,
        "nats timeout #2",
        Utc::now() + Duration::seconds(10),
        true,
    )
    .await
    .expect("record failure 2")
    .expect("event exists");
    assert_eq!(after_2.status, "dlq");
    assert_eq!(after_2.attempt_count, 2);
    assert!(after_2.dlq_at.is_some());

    let dlq_items = OutboxRepo::list_dlq(&pool, 20).await.expect("list dlq");
    assert_eq!(dlq_items.len(), 1);
    assert_eq!(dlq_items[0].id, ev.id);

    // Admin requeue restores to pending with reset attempt_count
    let requeued = OutboxRepo::requeue_dlq(&pool, ev.id)
        .await
        .expect("requeue")
        .expect("requeued event");
    assert_eq!(requeued.status, "pending");
    assert_eq!(requeued.attempt_count, 0);
    assert!(requeued.dlq_at.is_none());
}

#[sqlx::test(migrations = "./migrations")]
async fn claim_due_pending_prevents_duplicate_dispatch_across_replicas(pool: PgPool) {
    let ev = OutboxRepo::enqueue(
        &pool,
        NewOutboxEvent {
            aggregate_type: "customer".to_string(),
            aggregate_id: "CUST-001".to_string(),
            event_type: "customer.created".to_string(),
            subject: "telcore.crm.customer.created".to_string(),
            trace_id: "trace-claim-001".to_string(),
            payload: json!({"code": "CUST-001"}),
            max_attempts: 3,
        },
    )
    .await
    .expect("enqueue");

    let now = Utc::now() + Duration::seconds(1);
    let replica_a = OutboxRepo::claim_due_pending(&pool, now, 30, 10)
        .await
        .expect("replica a claim");
    assert_eq!(replica_a.len(), 1);
    assert_eq!(replica_a[0].id, ev.id);

    // Replica B polling at the same timestamp must not receive the already-leased event
    let replica_b = OutboxRepo::claim_due_pending(&pool, now, 30, 10)
        .await
        .expect("replica b claim");
    assert!(
        replica_b.is_empty(),
        "concurrent replica must not receive already-claimed outbox rows"
    );
}
