use telcore_core::TraceId;
use telcore_events::EventEnvelope;

#[derive(Debug, Clone)]
pub struct BillingWorkerConfig {
    pub database_url: String,
    pub nats_url: String,
    pub stream_name: String,
    pub durable_name: String,
}

impl BillingWorkerConfig {
    pub fn from_env() -> Result<Self, anyhow::Error> {
        let database_url = std::env::var("DATABASE_URL")
            .unwrap_or_else(|_| "postgres://telcore:telcore@127.0.0.1:5432/telcore".to_string());
        let nats_url =
            std::env::var("NATS_URL").unwrap_or_else(|_| "nats://127.0.0.1:4222".to_string());
        let stream_name = std::env::var("BILLING_NATS_STREAM")
            .unwrap_or_else(|_| "TELCORE_BILLING".to_string());
        let durable_name = std::env::var("BILLING_NATS_DURABLE")
            .unwrap_or_else(|_| "billing_worker".to_string());

        Ok(Self {
            database_url,
            nats_url,
            stream_name,
            durable_name,
        })
    }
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
