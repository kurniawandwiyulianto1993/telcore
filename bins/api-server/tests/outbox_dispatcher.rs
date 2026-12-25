use api_server::outbox_dispatcher::{OutboxDispatcher, OutboxPublisher};
use chrono::{Duration, Utc};
use serde_json::{json, Value};
use sqlx::PgPool;
use telcore_core::OutboxRetryPolicy;
use telcore_db::platform::outbox::{NewOutboxEvent, OutboxRepo};
use telcore_events::{EventEnvelope, JetStreamBus};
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
struct SlowPublisher {
    started: std::sync::Arc<tokio::sync::Notify>,
    release: std::sync::Arc<tokio::sync::Notify>,
    published: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

impl OutboxPublisher for SlowPublisher {
    async fn publish_event(
        &self,
        _subject: &str,
        _envelope: &EventEnvelope<Value>,
    ) -> Result<(), String> {
        self.started.notify_one();
        self.release.notified().await;
        self.published
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(())
    }
}

#[sqlx::test(migrations = "../../crates/db/migrations")]
async fn dispatcher_drains_inflight_batch_on_graceful_shutdown(pool: PgPool) {
    let event = OutboxRepo::enqueue(
        &pool,
        NewOutboxEvent {
            aggregate_type: "platform".to_string(),
            aggregate_id: Uuid::new_v4().to_string(),
            event_type: "platform.shutdown.test".to_string(),
            subject: "telcore.platform.shutdown.test".to_string(),
            payload: json!({ "ok": true }),
            trace_id: "trace-shutdown-test".to_string(),
            max_attempts: 3,
        },
    )
    .await
    .expect("enqueue outbox event");

    let started = std::sync::Arc::new(tokio::sync::Notify::new());
    let release = std::sync::Arc::new(tokio::sync::Notify::new());
    let published = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let publisher = SlowPublisher {
        started: started.clone(),
        release: release.clone(),
        published: published.clone(),
    };

    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
    let dispatcher = OutboxDispatcher::new(pool.clone(), OutboxRetryPolicy::default());
    let task = tokio::spawn(async move {
        dispatcher
            .run_until_shutdown(
                &publisher,
                std::time::Duration::from_millis(20),
                10,
                shutdown_rx,
            )
            .await;
    });

    // Wait until the in-flight publish has started
    tokio::time::timeout(std::time::Duration::from_secs(5), started.notified())
        .await
        .expect("publish should start");

    // Trigger graceful shutdown while publish is still in-flight
    shutdown_tx.send(true).expect("send shutdown signal");
    tokio::time::sleep(std::time::Duration::from_millis(30)).await;
    assert!(
        !task.is_finished(),
        "dispatcher must wait for in-flight publish to finish"
    );

    // Allow the in-flight publish to finish; dispatcher must exit cleanly
    release.notify_one();
    tokio::time::timeout(std::time::Duration::from_secs(5), task)
        .await
        .expect("dispatcher should exit promptly")
        .expect("dispatcher task should not panic");

    assert_eq!(published.load(std::sync::atomic::Ordering::SeqCst), 1);
    let row: (String,) = sqlx::query_as("SELECT status FROM outbox_events WHERE id = $1")
        .bind(event.id)
        .fetch_one(&pool)
        .await
        .expect("fetch outbox row");
    assert_eq!(row.0, "published");
}
