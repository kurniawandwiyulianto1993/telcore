use telcore_core::TraceId;
use telcore_events::EventEnvelope;

#[derive(Debug, Clone)]
pub struct NetworkWorkerConfig {
    pub nats_url: String,
    pub stream_name: String,
    pub durable_name: String,
}

impl NetworkWorkerConfig {
    pub fn from_env() -> Result<Self, anyhow::Error> {
        let nats_url =
            std::env::var("NATS_URL").unwrap_or_else(|_| "nats://127.0.0.1:4222".to_string());
        let stream_name = std::env::var("NETWORK_NATS_STREAM")
            .unwrap_or_else(|_| "TELCORE_NETWORK".to_string());
        let durable_name = std::env::var("NETWORK_NATS_DURABLE")
            .unwrap_or_else(|_| "network_worker".to_string());

        Ok(Self {
            nats_url,
            stream_name,
            durable_name,
        })
    }
}

/// Processes a network provisioning event within a tracing span correlated to its `trace_id`.
pub fn process_event_with_trace<T>(envelope: &EventEnvelope<T>) -> TraceId {
    let span = tracing::info_span!(
        "network_worker_event",
        trace_id = %envelope.trace_id,
        event_id = %envelope.event_id,
        event_type = %envelope.event_type,
        idempotency_key = %envelope.idempotency_key,
    );
    let _guard = span.enter();
    metrics::counter!(
        "telcore_network_worker_events_total",
        "event_type" => envelope.event_type.clone()
    )
    .increment(1);
    tracing::info!("network-worker correlated event");
    envelope.trace_id.clone()
}

#[cfg(test)]
mod tests {
    use super::*;
    use telcore_core::IdempotencyKey;

    #[test]
    fn network_worker_correlates_event_trace_id() {
        let trace_id = TraceId::parse("trace-network-coa-001").expect("trace");
        let idem = IdempotencyKey::parse("coa-idem-001").expect("idem");
        let env = EventEnvelope::new("network.coa.disconnect", trace_id.clone(), idem, "ok");

        let correlated = process_event_with_trace(&env);
        assert_eq!(correlated, trace_id);
    }
}
