use chrono::{DateTime, Utc};
use serde_json::Value;
use sqlx::PgPool;
use std::future::Future;
use telcore_core::{IdempotencyKey, OutboxRetryPolicy, TraceId};
use telcore_db::outbox::{OutboxEventRecord, OutboxRepo};
use telcore_events::{EventEnvelope, JetStreamBus};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct DispatchStats {
    pub published: usize,
    pub retried: usize,
    pub dead_lettered: usize,
}

/// Abstract event publisher so `OutboxDispatcher` works with real NATS JetStream
/// and allows deterministic failure injection in retry/DLQ tests.
pub trait OutboxPublisher: Send + Sync {
    fn publish_event(
        &self,
        subject: &str,
        envelope: &EventEnvelope<Value>,
    ) -> impl Future<Output = Result<(), String>> + Send;
}

impl OutboxPublisher for JetStreamBus {
    async fn publish_event(
        &self,
        subject: &str,
        envelope: &EventEnvelope<Value>,
    ) -> Result<(), String> {
        self.publish(subject, envelope)
            .await
            .map(|_| ())
            .map_err(|err| err.to_string())
    }
}

pub struct OutboxDispatcher {
    pool: PgPool,
    policy: OutboxRetryPolicy,
}

impl OutboxDispatcher {
    pub fn new(pool: PgPool, policy: OutboxRetryPolicy) -> Self {
        Self { pool, policy }
    }

    pub fn policy(&self) -> OutboxRetryPolicy {
        self.policy
    }

    /// Runs a single polling tick: fetches due pending outbox rows and publishes them.
    pub async fn dispatch_once<P: OutboxPublisher>(
        &self,
        publisher: &P,
        now: DateTime<Utc>,
        batch_size: i64,
    ) -> Result<DispatchStats, telcore_db::DbError> {
        let events = OutboxRepo::claim_due_pending(&self.pool, now, 30, batch_size).await?;
        let mut stats = DispatchStats::default();

        for event in events {
            let envelope = Self::build_envelope(&event);
            match publisher.publish_event(&event.subject, &envelope).await {
                Ok(()) => {
                    OutboxRepo::mark_published(&self.pool, event.id).await?;
                    stats.published += 1;
                }
                Err(err_msg) => {
                    let next_attempt_num = event.attempt_count + 1;
                    let move_to_dlq = self
                        .policy
                        .should_dead_letter(next_attempt_num, event.max_attempts);
                    let delay = self.policy.backoff_delay(next_attempt_num);
                    let next_attempt_at = now + delay;

                    OutboxRepo::record_failure(
                        &self.pool,
                        event.id,
                        &err_msg,
                        next_attempt_at,
                        move_to_dlq,
                    )
                    .await?;

                    if move_to_dlq {
                        tracing::error!(
                            event_id = %event.id,
                            subject = %event.subject,
                            trace_id = %event.trace_id,
                            attempts = next_attempt_num,
                            "outbox event moved to DLQ after exhausting retries"
                        );
                        stats.dead_lettered += 1;
                    } else {
                        tracing::warn!(
                            event_id = %event.id,
                            subject = %event.subject,
                            trace_id = %event.trace_id,
                            attempts = next_attempt_num,
                            retry_in_secs = delay.num_seconds(),
                            "outbox publish failed; scheduled exponential backoff retry"
                        );
                        stats.retried += 1;
                    }
                }
            }
        }

        Ok(stats)
    }

    pub fn build_envelope(event: &OutboxEventRecord) -> EventEnvelope<Value> {
        let trace_id = TraceId::parse(&event.trace_id).unwrap_or_default();
        let idempotency_key =
            IdempotencyKey::parse(&event.id.to_string()).expect("uuid is valid idempotency key");
        EventEnvelope {
            event_id: event.id,
            event_type: event.event_type.clone(),
            trace_id,
            idempotency_key,
            occurred_at: event.created_at,
            payload: event.payload.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;
    use serde_json::json;
    use telcore_db::outbox::NewOutboxEvent;
    use uuid::Uuid;

    struct AlwaysFailPublisher;

    impl OutboxPublisher for AlwaysFailPublisher {
        async fn publish_event(
            &self,
            _subject: &str,
            _envelope: &EventEnvelope<Value>,
        ) -> Result<(), String> {
            Err("simulated jetstream unavailable".to_string())
        }
    }

    #[sqlx::test(migrations = "../../crates/db/migrations")]
    async fn dispatcher_moves_failing_event_to_dlq_and_replays_to_real_jetstream_after_requeue(
        pool: PgPool,
    ) {
        let nats_url =
            std::env::var("NATS_URL").unwrap_or_else(|_| "nats://127.0.0.1:4222".to_string());
        let bus = JetStreamBus::connect(&nats_url)
            .await
            .expect("connect real NATS JetStream");

        let suffix = Uuid::new_v4().simple().to_string();
        let stream_name = format!("TELCORE_OUTBOX_TEST_{suffix}");
        let subject = format!("telcore.outbox_test.{suffix}.branch_created");
        let durable = format!("outbox_test_consumer_{suffix}");

        bus.ensure_stream(
            &stream_name,
            vec![format!("telcore.outbox_test.{suffix}.>")],
        )
        .await
        .expect("ensure stream");

        let ev = OutboxRepo::enqueue(
            &pool,
            NewOutboxEvent {
                aggregate_type: "branch".to_string(),
                aggregate_id: "MDN-DLQ".to_string(),
                event_type: "branch.created".to_string(),
                subject: subject.clone(),
                trace_id: "trace-outbox-dlq-001".to_string(),
                payload: json!({"code": "MDN-DLQ", "name": "POP DLQ Replay"}),
                max_attempts: 2,
            },
        )
        .await
        .expect("enqueue");

        let dispatcher = OutboxDispatcher::new(
            pool.clone(),
            OutboxRetryPolicy {
                base_delay_seconds: 5,
                max_delay_seconds: 60,
                max_attempts: 2,
            },
        );

        // Failure #1 -> retried with backoff
        let t0 = Utc::now();
        let s1 = dispatcher
            .dispatch_once(&AlwaysFailPublisher, t0, 10)
            .await
            .expect("dispatch 1");
        assert_eq!(s1.retried, 1);
        assert_eq!(s1.dead_lettered, 0);

        // Failure #2 (after backoff window) -> moved to DLQ
        let s2 = dispatcher
            .dispatch_once(&AlwaysFailPublisher, t0 + Duration::seconds(10), 10)
            .await
            .expect("dispatch 2");
        assert_eq!(s2.dead_lettered, 1);

        let dlq = OutboxRepo::list_dlq(&pool, 10).await.expect("list dlq");
        assert!(dlq.iter().any(|r| r.id == ev.id));

        // Admin requeues event from DLQ -> dispatcher publishes to REAL JetStream
        OutboxRepo::requeue_dlq(&pool, ev.id)
            .await
            .expect("requeue")
            .expect("exists");

        let s3 = dispatcher
            .dispatch_once(&bus, Utc::now() + Duration::seconds(1), 10)
            .await
            .expect("dispatch real jetstream");
        assert_eq!(s3.published, 1);

        let consumed: EventEnvelope<Value> = bus
            .fetch_next(&stream_name, &durable, &subject)
            .await
            .expect("fetch from jetstream")
            .expect("message should exist in jetstream");
        assert_eq!(consumed.event_id, ev.id);
        assert_eq!(consumed.trace_id.as_str(), "trace-outbox-dlq-001");
        assert_eq!(consumed.payload["code"], "MDN-DLQ");
    }
}
