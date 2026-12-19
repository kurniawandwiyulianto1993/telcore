pub mod observability;

use async_nats::jetstream;
use chrono::{DateTime, Utc};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use telcore_core::{IdempotencyKey, TraceId};
use thiserror::Error;
use uuid::Uuid;

pub const NATS_TRACE_ID_HEADER: &str = "X-Trace-Id";
pub const NATS_MSG_ID_HEADER: &str = "Nats-Msg-Id";

#[derive(Debug, Error)]
pub enum EventError {
    #[error("nats connection error: {0}")]
    Connect(String),
    #[error("jetstream error: {0}")]
    JetStream(String),
    #[error("serialization error: {0}")]
    Serde(#[from] serde_json::Error),
    #[error("invalid trace header: {0}")]
    InvalidTraceHeader(String),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EventEnvelope<T> {
    pub event_id: Uuid,
    pub event_type: String,
    pub trace_id: TraceId,
    pub idempotency_key: IdempotencyKey,
    pub occurred_at: DateTime<Utc>,
    pub payload: T,
}

impl<T> EventEnvelope<T> {
    pub fn new(
        _event_type: impl Into<String>,
        _trace_id: TraceId,
        _idempotency_key: IdempotencyKey,
        _payload: T,
    ) -> Self {
        todo!("implement EventEnvelope::new")
    }
}

#[derive(Clone)]
pub struct JetStreamBus {
    _client: async_nats::Client,
    _jetstream: jetstream::Context,
}

impl JetStreamBus {
    pub async fn connect(_nats_url: &str) -> Result<Self, EventError> {
        todo!("implement JetStreamBus::connect")
    }

    pub async fn health_check(&self) -> Result<(), EventError> {
        todo!("implement JetStreamBus::health_check")
    }

    pub async fn ensure_stream(
        &self,
        _stream_name: &str,
        _subjects: Vec<String>,
    ) -> Result<(), EventError> {
        todo!("implement JetStreamBus::ensure_stream")
    }

    pub async fn publish<T: Serialize>(
        &self,
        _subject: &str,
        _envelope: &EventEnvelope<T>,
    ) -> Result<u64, EventError> {
        todo!("implement JetStreamBus::publish with Nats-Msg-Id and X-Trace-Id headers")
    }

    pub async fn fetch_next<T: DeserializeOwned>(
        &self,
        _stream_name: &str,
        _durable_name: &str,
        _filter_subject: &str,
    ) -> Result<Option<EventEnvelope<T>>, EventError> {
        todo!("implement JetStreamBus::fetch_next preserving trace_id")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
    struct TestPayload {
        message: String,
    }

    #[tokio::test]
    async fn jetstream_publish_and_consume_propagates_trace_id_and_deduplicates() {
        let nats_url =
            std::env::var("NATS_URL").unwrap_or_else(|_| "nats://127.0.0.1:4222".to_string());
        let bus = JetStreamBus::connect(&nats_url)
            .await
            .expect("should connect to live NATS JetStream");
        bus.health_check()
            .await
            .expect("NATS health check should succeed");

        let suffix = Uuid::new_v4().simple().to_string();
        let stream_name = format!("TELCORE_TEST_{suffix}");
        let subject = format!("telcore.test.{suffix}.ping");
        let durable = format!("consumer_{suffix}");

        bus.ensure_stream(&stream_name, vec![subject.clone()])
            .await
            .expect("should create JetStream stream");

        let trace_id = TraceId::parse("trace-http-to-worker-001").expect("trace id");
        let idem_key = IdempotencyKey::parse(&format!("idem-{suffix}")).expect("idem key");
        let envelope = EventEnvelope::new(
            "infra.ping",
            trace_id.clone(),
            idem_key,
            TestPayload {
                message: "hello-jetstream".to_string(),
            },
        );

        let seq1 = bus
            .publish(&subject, &envelope)
            .await
            .expect("first publish should succeed");
        let seq2 = bus
            .publish(&subject, &envelope)
            .await
            .expect("duplicate publish should be deduplicated by Nats-Msg-Id");
        assert_eq!(seq1, seq2);

        let received: EventEnvelope<TestPayload> = bus
            .fetch_next(&stream_name, &durable, &subject)
            .await
            .expect("fetch_next should succeed")
            .expect("expected one message");

        assert_eq!(received.trace_id, trace_id);
        assert_eq!(received.payload.message, "hello-jetstream");
    }
}
