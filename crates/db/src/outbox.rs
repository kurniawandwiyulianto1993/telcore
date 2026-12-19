use crate::DbError;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OutboxEventRecord {
    pub id: Uuid,
    pub aggregate_type: String,
    pub aggregate_id: String,
    pub event_type: String,
    pub subject: String,
    pub trace_id: String,
    pub payload: Value,
    pub status: String,
    pub attempt_count: i32,
    pub max_attempts: i32,
    pub next_attempt_at: DateTime<Utc>,
    pub last_error: Option<String>,
    pub published_at: Option<DateTime<Utc>>,
    pub dlq_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct NewOutboxEvent {
    pub aggregate_type: String,
    pub aggregate_id: String,
    pub event_type: String,
    pub subject: String,
    pub trace_id: String,
    pub payload: Value,
    pub max_attempts: i32,
}

pub struct OutboxRepo;

impl OutboxRepo {
    pub async fn enqueue_in_tx(
        _tx: &mut Transaction<'_, Postgres>,
        _input: NewOutboxEvent,
    ) -> Result<OutboxEventRecord, DbError> {
        todo!("implement OutboxRepo::enqueue_in_tx")
    }

    pub async fn enqueue(
        _pool: &PgPool,
        _input: NewOutboxEvent,
    ) -> Result<OutboxEventRecord, DbError> {
        todo!("implement OutboxRepo::enqueue")
    }

    pub async fn fetch_due_pending(
        _pool: &PgPool,
        _now: DateTime<Utc>,
        _limit: i64,
    ) -> Result<Vec<OutboxEventRecord>, DbError> {
        todo!("implement OutboxRepo::fetch_due_pending")
    }

    pub async fn mark_published(_pool: &PgPool, _id: Uuid) -> Result<bool, DbError> {
        todo!("implement OutboxRepo::mark_published")
    }

    pub async fn record_failure(
        _pool: &PgPool,
        _id: Uuid,
        _error_message: &str,
        _next_attempt_at: DateTime<Utc>,
        _move_to_dlq: bool,
    ) -> Result<Option<OutboxEventRecord>, DbError> {
        todo!("implement OutboxRepo::record_failure")
    }

    pub async fn list_dlq(
        _pool: &PgPool,
        _limit: i64,
    ) -> Result<Vec<OutboxEventRecord>, DbError> {
        todo!("implement OutboxRepo::list_dlq")
    }

    pub async fn requeue_dlq(
        _pool: &PgPool,
        _id: Uuid,
    ) -> Result<Option<OutboxEventRecord>, DbError> {
        todo!("implement OutboxRepo::requeue_dlq")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;
    use serde_json::json;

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
}
