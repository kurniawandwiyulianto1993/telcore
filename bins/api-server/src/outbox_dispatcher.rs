use chrono::{DateTime, Utc};
use serde_json::Value;
use sqlx::PgPool;
use std::future::Future;
use telcore_core::{IdempotencyKey, OutboxRetryPolicy, TraceId};
use telcore_db::platform::outbox::{OutboxEventRecord, OutboxRepo};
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

    /// Runs the polling loop until `shutdown_rx` receives `true` (or its sender drops).
    /// Any in-flight `dispatch_once` batch finishes cleanly before returning.
    pub async fn run_until_shutdown<P: OutboxPublisher>(
        &self,
        publisher: &P,
        poll_interval: std::time::Duration,
        batch_size: i64,
        mut shutdown_rx: tokio::sync::watch::Receiver<bool>,
    ) {
        if *shutdown_rx.borrow() {
            tracing::info!("outbox dispatcher shutting down before first tick");
            return;
        }

        let mut interval = tokio::time::interval(poll_interval);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                biased;
                changed = shutdown_rx.changed() => {
                    if changed.is_err() || *shutdown_rx.borrow() {
                        tracing::info!("outbox dispatcher shutting down gracefully");
                        break;
                    }
                }
                _ = interval.tick() => {
                    if *shutdown_rx.borrow() {
                        tracing::info!("outbox dispatcher shutting down gracefully");
                        break;
                    }
                    if let Err(err) = self.dispatch_once(publisher, Utc::now(), batch_size).await {
                        tracing::error!(error = %err, "outbox dispatcher polling error");
                    }
                }
            }
        }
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
