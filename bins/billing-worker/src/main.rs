use billing_worker::{process_event_with_trace, BillingWorkerConfig};
use telcore_db::{create_pool, health_check, DbConfig};
use telcore_events::{observability::init_json_tracing, JetStreamBus};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let _ = dotenvy::dotenv();
    init_json_tracing("billing-worker");

    let config = BillingWorkerConfig::from_env()?;
    let db = create_pool(&DbConfig {
        database_url: config.database_url.clone(),
        max_connections: 5,
    })
    .await?;
    health_check(&db).await?;

    let bus = JetStreamBus::connect(&config.nats_url).await?;
    bus.ensure_stream(&config.stream_name, vec!["telcore.billing.>".to_string()])
        .await?;

    tracing::info!(
        stream = %config.stream_name,
        durable = %config.durable_name,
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
                        let _ = process_event_with_trace(&envelope);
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
