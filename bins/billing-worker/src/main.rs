use billing_worker::{
    process_event_with_trace, run_billing_batch, BillingBatchConfig, BillingWorkerConfig,
};
use chrono::{NaiveDate, Utc};
use telcore_db::{create_pool, health_check, DbConfig};
use telcore_events::{observability::init_json_tracing, JetStreamBus};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let _ = dotenvy::dotenv();
    init_json_tracing("billing-worker");

    let config = BillingWorkerConfig::from_env()?;
    let db = create_pool(&DbConfig {
        database_url: config.database_url.clone(),
        max_connections: 10,
    })
    .await?;
    health_check(&db).await?;

    let bus = JetStreamBus::connect(&config.nats_url).await?;
    bus.ensure_stream(&config.stream_name, vec!["telcore.billing.>".to_string()])
        .await?;

    let batch_config = BillingBatchConfig {
        chunk_size: config.chunk_size,
        due_days: config.due_days,
        enqueue_outbox: true,
    };

    tracing::info!(
        stream = %config.stream_name,
        durable = %config.durable_name,
        chunk_size = config.chunk_size,
        due_days = config.due_days,
        "billing-worker started"
    );

    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {
                tracing::info!("billing-worker shutting down");
                break;
            }
            next = bus.fetch_next::<serde_json::Value>(
                &config.stream_name,
                &config.durable_name,
                "telcore.billing.>",
            ) => {
                match next {
                    Ok(Some(envelope)) => {
                        let trace_id = process_event_with_trace(&envelope);
                        if envelope.event_type == "billing.cycle.triggered" {
                            let run_date = envelope
                                .payload
                                .get("run_date")
                                .and_then(|v| v.as_str())
                                .and_then(|s| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok())
                                .unwrap_or_else(|| Utc::now().date_naive());

                            if let Err(err) = run_billing_batch(&db, run_date, &trace_id, &batch_config).await {
                                tracing::error!(
                                    trace_id = %trace_id,
                                    run_date = %run_date,
                                    error = %err,
                                    "billing-worker failed batch run"
                                );
                            }
                        }
                    }
                    Ok(None) => {}
                    Err(err) => {
                        tracing::error!(error = %err, "billing-worker failed fetching event");
                        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                    }
                }
            }
        }
    }

    Ok(())
}
