use serde::{Deserialize, Serialize};
use telcore_core::{IdempotencyKey, TraceId};
use telcore_events::{EventEnvelope, JetStreamBus};
use uuid::Uuid;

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
