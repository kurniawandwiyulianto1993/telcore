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
        todo!("implement BillingWorkerConfig::from_env")
    }
}

/// Processes a billing event within a tracing span correlated to its `trace_id`.
pub fn process_event_with_trace<T>(_envelope: &EventEnvelope<T>) -> TraceId {
    todo!("implement process_event_with_trace")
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
