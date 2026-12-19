pub mod observability;

use async_nats::header::HeaderMap;
use async_nats::jetstream::{self, consumer::pull, stream};
use chrono::{DateTime, Utc};
use futures::StreamExt;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::time::Duration;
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
        event_type: impl Into<String>,
        trace_id: TraceId,
        idempotency_key: IdempotencyKey,
        payload: T,
    ) -> Self {
        Self {
            event_id: Uuid::new_v4(),
            event_type: event_type.into(),
            trace_id,
            idempotency_key,
            occurred_at: Utc::now(),
            payload,
        }
    }
}

#[derive(Clone)]
pub struct JetStreamBus {
    client: async_nats::Client,
    jetstream: jetstream::Context,
}

impl JetStreamBus {
    pub async fn connect(nats_url: &str) -> Result<Self, EventError> {
        let client = async_nats::connect(nats_url)
            .await
            .map_err(|err| EventError::Connect(err.to_string()))?;
        let jetstream = jetstream::new(client.clone());
        Ok(Self { client, jetstream })
    }

    pub async fn health_check(&self) -> Result<(), EventError> {
        self.client
            .flush()
            .await
            .map_err(|err| EventError::Connect(err.to_string()))
    }

    pub async fn ensure_stream(
        &self,
        stream_name: &str,
        subjects: Vec<String>,
    ) -> Result<(), EventError> {
        self.jetstream
            .get_or_create_stream(stream::Config {
                name: stream_name.to_string(),
                subjects,
                duplicate_window: Duration::from_secs(120),
                ..Default::default()
            })
            .await
            .map_err(|err| EventError::JetStream(err.to_string()))?;
        Ok(())
    }

    pub async fn publish<T: Serialize>(
        &self,
        subject: &str,
        envelope: &EventEnvelope<T>,
    ) -> Result<u64, EventError> {
        let bytes = serde_json::to_vec(envelope)?;
        let mut headers = HeaderMap::new();
        headers.insert(NATS_TRACE_ID_HEADER, envelope.trace_id.as_str());
        headers.insert(NATS_MSG_ID_HEADER, envelope.idempotency_key.as_str());

        let ack = self
            .jetstream
            .publish_with_headers(subject.to_string(), headers, bytes.into())
            .await
            .map_err(|err| EventError::JetStream(err.to_string()))?
            .await
            .map_err(|err| EventError::JetStream(err.to_string()))?;
        Ok(ack.sequence)
    }

    pub async fn fetch_next<T: DeserializeOwned>(
        &self,
        stream_name: &str,
        durable_name: &str,
        filter_subject: &str,
    ) -> Result<Option<EventEnvelope<T>>, EventError> {
        let stream = self
            .jetstream
            .get_stream(stream_name)
            .await
            .map_err(|err| EventError::JetStream(err.to_string()))?;

        let consumer = stream
            .get_or_create_consumer(
                durable_name,
                pull::Config {
                    durable_name: Some(durable_name.to_string()),
                    filter_subject: filter_subject.to_string(),
                    ..Default::default()
                },
            )
            .await
            .map_err(|err| EventError::JetStream(err.to_string()))?;

        let mut batch = consumer
            .fetch()
            .max_messages(1)
            .expires(Duration::from_secs(2))
            .messages()
            .await
            .map_err(|err| EventError::JetStream(err.to_string()))?;

        let Some(next) = batch.next().await else {
            return Ok(None);
        };

        let message = next.map_err(|err| EventError::JetStream(err.to_string()))?;
        let mut envelope: EventEnvelope<T> = serde_json::from_slice(&message.payload)?;

        if let Some(header_val) = message
            .headers
            .as_ref()
            .and_then(|h| h.get(NATS_TRACE_ID_HEADER))
        {
            envelope.trace_id = TraceId::parse(header_val.as_str())
                .map_err(|err| EventError::InvalidTraceHeader(err.to_string()))?;
        }

        message
            .ack()
            .await
            .map_err(|err| EventError::JetStream(err.to_string()))?;

        Ok(Some(envelope))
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
