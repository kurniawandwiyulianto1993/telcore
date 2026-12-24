pub mod delivery;
pub mod storage;

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use std::time::Instant;
use telcore_core::{calculate_invoice_draft, resolve_billing_period, TraceId};
use telcore_db::billing::BillingRepo;
use telcore_events::EventEnvelope;
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct BillingWorkerConfig {
    pub database_url: String,
    pub nats_url: String,
    pub stream_name: String,
    pub durable_name: String,
    pub chunk_size: usize,
    pub due_days: u32,
}

impl BillingWorkerConfig {
    pub fn from_env() -> Result<Self, anyhow::Error> {
        let database_url = std::env::var("DATABASE_URL")
            .unwrap_or_else(|_| "postgres://telcore:telcore@127.0.0.1:5432/telcore".to_string());
        let nats_url =
            std::env::var("NATS_URL").unwrap_or_else(|_| "nats://127.0.0.1:4222".to_string());
        let stream_name =
            std::env::var("BILLING_NATS_STREAM").unwrap_or_else(|_| "TELCORE_BILLING".to_string());
        let durable_name =
            std::env::var("BILLING_NATS_DURABLE").unwrap_or_else(|_| "billing_worker".to_string());
        let chunk_size = std::env::var("BILLING_BATCH_CHUNK_SIZE")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(1000);
        let due_days = std::env::var("BILLING_INVOICE_DUE_DAYS")
            .ok()
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(14);

        Ok(Self {
            database_url,
            nats_url,
            stream_name,
            durable_name,
            chunk_size,
            due_days,
        })
    }
}

#[derive(Debug, Clone, Copy)]
pub struct BillingBatchConfig {
    pub chunk_size: usize,
    pub due_days: u32,
    pub enqueue_outbox: bool,
}

impl Default for BillingBatchConfig {
    fn default() -> Self {
        Self {
            chunk_size: 1000,
            due_days: 14,
            enqueue_outbox: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BillingBatchReport {
    pub billing_run_id: Uuid,
    pub run_date: NaiveDate,
    pub eligible_count: usize,
    pub created_count: usize,
    pub skipped_duplicate_count: usize,
    pub elapsed_ms: u128,
}

/// Processes a billing event within a tracing span correlated to its `trace_id`.
pub fn process_event_with_trace<T>(envelope: &EventEnvelope<T>) -> TraceId {
    let span = tracing::info_span!(
        "billing_worker_event",
        trace_id = %envelope.trace_id,
        event_id = %envelope.event_id,
        event_type = %envelope.event_type,
        idempotency_key = %envelope.idempotency_key,
    );
    let _guard = span.enter();
    metrics::counter!(
        "telcore_billing_worker_events_total",
        "event_type" => envelope.event_type.clone()
    )
    .increment(1);
    tracing::info!("billing-worker correlated event");
    envelope.trace_id.clone()
}

/// Executes an idempotent scheduled billing batch run for `run_date` across all active subscriptions.
pub async fn run_billing_batch(
    pool: &PgPool,
    run_date: NaiveDate,
    trace_id: &TraceId,
    config: &BillingBatchConfig,
) -> Result<BillingBatchReport, anyhow::Error> {
    let started = Instant::now();
    let chunk_size = config.chunk_size.clamp(1, 5000) as i64;
    let run = BillingRepo::create_billing_run(pool, run_date, trace_id.as_str()).await?;

    let mut after_id: Option<Uuid> = None;
    let mut eligible_count: usize = 0;
    let mut created_count: usize = 0;
    let mut skipped_duplicate_count: usize = 0;

    let batch_result: Result<(), anyhow::Error> = async {
        loop {
            let chunk =
                BillingRepo::fetch_active_billable_chunk(pool, after_id, chunk_size).await?;
            if chunk.is_empty() {
                break;
            }
            after_id = chunk.last().map(|item| item.subscription_id);

            let mut drafts = Vec::with_capacity(chunk.len());
            for item in &chunk {
                let Some(period) = resolve_billing_period(
                    item.billing_model,
                    item.billing_cycle_type,
                    item.activation_date,
                    run_date,
                )?
                else {
                    continue;
                };

                let draft = calculate_invoice_draft(item, period, run_date, config.due_days)?;
                drafts.push(draft);
            }

            eligible_count += drafts.len();

            if !drafts.is_empty() {
                let summary = BillingRepo::insert_invoices_batch(
                    pool,
                    run.id,
                    &drafts,
                    trace_id.as_str(),
                    config.enqueue_outbox,
                )
                .await?;
                created_count += summary.inserted_count;
                skipped_duplicate_count += summary.skipped_duplicate_count;
            }
        }
        Ok(())
    }
    .await;

    if let Err(err) = batch_result {
        let _ = BillingRepo::complete_billing_run(
            pool,
            run.id,
            "failed",
            eligible_count as i32,
            created_count as i32,
            skipped_duplicate_count as i32,
        )
        .await;
        return Err(err);
    }

    BillingRepo::complete_billing_run(
        pool,
        run.id,
        "completed",
        eligible_count as i32,
        created_count as i32,
        skipped_duplicate_count as i32,
    )
    .await?;

    let elapsed = started.elapsed();
    metrics::counter!("telcore_billing_invoices_created_total").increment(created_count as u64);
    metrics::counter!("telcore_billing_invoices_skipped_total")
        .increment(skipped_duplicate_count as u64);
    metrics::histogram!("telcore_billing_batch_duration_seconds").record(elapsed.as_secs_f64());

    tracing::info!(
        trace_id = %trace_id,
        billing_run_id = %run.id,
        run_date = %run_date,
        eligible_count,
        created_count,
        skipped_duplicate_count,
        elapsed_ms = elapsed.as_millis() as u64,
        "billing batch completed"
    );

    Ok(BillingBatchReport {
        billing_run_id: run.id,
        run_date,
        eligible_count,
        created_count,
        skipped_duplicate_count,
        elapsed_ms: elapsed.as_millis(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use telcore_core::IdempotencyKey;

    #[test]
    fn billing_worker_correlates_event_trace_id() {
        let trace_id = TraceId::parse("trace-billing-001").expect("trace");
        let idem = IdempotencyKey::parse("billing-idem-001").expect("idem");
        let env = EventEnvelope::new("billing.cycle.triggered", trace_id.clone(), idem, "ok");

        let correlated = process_event_with_trace(&env);
        assert_eq!(correlated, trace_id);
    }
}
