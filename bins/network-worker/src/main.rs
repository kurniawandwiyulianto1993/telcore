use network_worker::{process_event_with_trace, NetworkWorkerConfig};
use telcore_events::{observability::init_json_tracing, JetStreamBus};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let _ = dotenvy::dotenv();
    init_json_tracing("network-worker");

    let config = NetworkWorkerConfig::from_env()?;
    let bus = JetStreamBus::connect(&config.nats_url).await?;
    bus.ensure_stream(&config.stream_name, vec!["telcore.network.>".to_string()])
        .await?;

    tracing::info!(
        stream = %config.stream_name,
        durable = %config.durable_name,
        "network-worker started on isolated management VLAN runtime"
    );

    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {
                tracing::info!("network-worker shutting down");
                break;
            }
            next = bus.fetch_next::<serde_json::Value>(
                &config.stream_name,
                &config.durable_name,
                "telcore.network.>",
            ) => {
                match next {
                    Ok(Some(envelope)) => {
                        let _ = process_event_with_trace(&envelope);
                    }
                    Ok(None) => {}
                    Err(err) => {
                        tracing::error!(error = %err, "network-worker failed fetching event");
                        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                    }
                }
            }
        }
    }

    Ok(())
}
