use crate::DbError;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, utoipa::ToSchema)]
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
        tx: &mut Transaction<'_, Postgres>,
        input: NewOutboxEvent,
    ) -> Result<OutboxEventRecord, DbError> {
        let max_attempts = input.max_attempts.max(1);
        let row = sqlx::query_as!(
            OutboxEventRecord,
            r#"
            INSERT INTO outbox_events (
                aggregate_type,
                aggregate_id,
                event_type,
                subject,
                trace_id,
                payload,
                max_attempts
            )
            VALUES ($1, $2, $3, $4, $5, $6, $7)
            RETURNING
                id,
                aggregate_type,
                aggregate_id,
                event_type,
                subject,
                trace_id,
                payload,
                status,
                attempt_count,
                max_attempts,
                next_attempt_at,
                last_error,
                published_at,
                dlq_at,
                created_at,
                updated_at
            "#,
            input.aggregate_type,
            input.aggregate_id,
            input.event_type,
            input.subject,
            input.trace_id,
            input.payload,
            max_attempts,
        )
        .fetch_one(&mut **tx)
        .await?;
        Ok(row)
    }

    pub async fn enqueue(
        pool: &PgPool,
        input: NewOutboxEvent,
    ) -> Result<OutboxEventRecord, DbError> {
        let mut tx = pool.begin().await?;
        let row = Self::enqueue_in_tx(&mut tx, input).await?;
        tx.commit().await?;
        Ok(row)
    }

    /// Atomically claims due pending events using `FOR UPDATE SKIP LOCKED`
    /// and advances `next_attempt_at` by `lease_seconds` so concurrent replicas
    /// never double-dispatch the same batch.
    pub async fn claim_due_pending(
        pool: &PgPool,
        now: DateTime<Utc>,
        lease_seconds: i64,
        limit: i64,
    ) -> Result<Vec<OutboxEventRecord>, DbError> {
        let capped = limit.clamp(1, 500);
        let lease_until = now + chrono::Duration::seconds(lease_seconds.max(1));
        let rows = sqlx::query_as!(
            OutboxEventRecord,
            r#"
            WITH due AS (
                SELECT id
                FROM outbox_events
                WHERE status = 'pending'
                  AND next_attempt_at <= $1
                ORDER BY next_attempt_at ASC, created_at ASC
                LIMIT $2
                FOR UPDATE SKIP LOCKED
            )
            UPDATE outbox_events o
            SET next_attempt_at = $3,
                updated_at = NOW()
            FROM due
            WHERE o.id = due.id
            RETURNING
                o.id,
                o.aggregate_type,
                o.aggregate_id,
                o.event_type,
                o.subject,
                o.trace_id,
                o.payload,
                o.status,
                o.attempt_count,
                o.max_attempts,
                o.next_attempt_at,
                o.last_error,
                o.published_at,
                o.dlq_at,
                o.created_at,
                o.updated_at
            "#,
            now,
            capped,
            lease_until,
        )
        .fetch_all(pool)
        .await?;
        Ok(rows)
    }

    pub async fn fetch_due_pending(
        pool: &PgPool,
        now: DateTime<Utc>,
        limit: i64,
    ) -> Result<Vec<OutboxEventRecord>, DbError> {
        let capped = limit.clamp(1, 500);
        let rows = sqlx::query_as!(
            OutboxEventRecord,
            r#"
            SELECT
                id,
                aggregate_type,
                aggregate_id,
                event_type,
                subject,
                trace_id,
                payload,
                status,
                attempt_count,
                max_attempts,
                next_attempt_at,
                last_error,
                published_at,
                dlq_at,
                created_at,
                updated_at
            FROM outbox_events
            WHERE status = 'pending'
              AND next_attempt_at <= $1
            ORDER BY next_attempt_at ASC, created_at ASC
            LIMIT $2
            "#,
            now,
            capped,
        )
        .fetch_all(pool)
        .await?;
        Ok(rows)
    }

    pub async fn mark_published(pool: &PgPool, id: Uuid) -> Result<bool, DbError> {
        let res = sqlx::query!(
            r#"
            UPDATE outbox_events
            SET status = 'published',
                published_at = NOW(),
                last_error = NULL,
                updated_at = NOW()
            WHERE id = $1 AND status = 'pending'
            "#,
            id,
        )
        .execute(pool)
        .await?;
        Ok(res.rows_affected() > 0)
    }

    pub async fn record_failure(
        pool: &PgPool,
        id: Uuid,
        error_message: &str,
        next_attempt_at: DateTime<Utc>,
        move_to_dlq: bool,
    ) -> Result<Option<OutboxEventRecord>, DbError> {
        let row = if move_to_dlq {
            sqlx::query_as!(
                OutboxEventRecord,
                r#"
                UPDATE outbox_events
                SET attempt_count = attempt_count + 1,
                    status = 'dlq',
                    last_error = $2,
                    dlq_at = NOW(),
                    updated_at = NOW()
                WHERE id = $1 AND status = 'pending'
                RETURNING
                    id,
                    aggregate_type,
                    aggregate_id,
                    event_type,
                    subject,
                    trace_id,
                    payload,
                    status,
                    attempt_count,
                    max_attempts,
                    next_attempt_at,
                    last_error,
                    published_at,
                    dlq_at,
                    created_at,
                    updated_at
                "#,
                id,
                error_message,
            )
            .fetch_optional(pool)
            .await?
        } else {
            sqlx::query_as!(
                OutboxEventRecord,
                r#"
                UPDATE outbox_events
                SET attempt_count = attempt_count + 1,
                    last_error = $2,
                    next_attempt_at = $3,
                    updated_at = NOW()
                WHERE id = $1 AND status = 'pending'
                RETURNING
                    id,
                    aggregate_type,
                    aggregate_id,
                    event_type,
                    subject,
                    trace_id,
                    payload,
                    status,
                    attempt_count,
                    max_attempts,
                    next_attempt_at,
                    last_error,
                    published_at,
                    dlq_at,
                    created_at,
                    updated_at
                "#,
                id,
                error_message,
                next_attempt_at,
            )
            .fetch_optional(pool)
            .await?
        };
        Ok(row)
    }

    pub async fn list_dlq(pool: &PgPool, limit: i64) -> Result<Vec<OutboxEventRecord>, DbError> {
        let capped = limit.clamp(1, 500);
        let rows = sqlx::query_as!(
            OutboxEventRecord,
            r#"
            SELECT
                id,
                aggregate_type,
                aggregate_id,
                event_type,
                subject,
                trace_id,
                payload,
                status,
                attempt_count,
                max_attempts,
                next_attempt_at,
                last_error,
                published_at,
                dlq_at,
                created_at,
                updated_at
            FROM outbox_events
            WHERE status = 'dlq'
            ORDER BY dlq_at DESC NULLS LAST, created_at DESC
            LIMIT $1
            "#,
            capped,
        )
        .fetch_all(pool)
        .await?;
        Ok(rows)
    }

    pub async fn requeue_dlq(
        pool: &PgPool,
        id: Uuid,
    ) -> Result<Option<OutboxEventRecord>, DbError> {
        let row = sqlx::query_as!(
            OutboxEventRecord,
            r#"
            UPDATE outbox_events
            SET status = 'pending',
                attempt_count = 0,
                next_attempt_at = NOW(),
                dlq_at = NULL,
                last_error = NULL,
                updated_at = NOW()
            WHERE id = $1 AND status = 'dlq'
            RETURNING
                id,
                aggregate_type,
                aggregate_id,
                event_type,
                subject,
                trace_id,
                payload,
                status,
                attempt_count,
                max_attempts,
                next_attempt_at,
                last_error,
                published_at,
                dlq_at,
                created_at,
                updated_at
            "#,
            id,
        )
        .fetch_optional(pool)
        .await?;
        Ok(row)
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
}
