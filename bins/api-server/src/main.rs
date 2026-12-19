use api_server::{build_router, outbox_dispatcher::OutboxDispatcher, ApiConfig, AppState};
use chrono::Utc;
use std::time::Duration;
use telcore_core::{JwtService, OutboxRetryPolicy};
use telcore_db::{
    create_pool,
    radius::{run_radius_migrations, RadiusDbConfig, RadiusPools},
    run_migrations, DbConfig,
};
use telcore_events::{
    observability::{init_json_tracing, init_prometheus_recorder},
    JetStreamBus,
};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let _ = dotenvy::dotenv();
    init_json_tracing("api-server");

    let config = ApiConfig::from_env()?;
    let metrics = init_prometheus_recorder().map_err(anyhow::Error::msg)?;

    let db_config = DbConfig {
        database_url: config.database_url.clone(),
        max_connections: 10,
    };
    let db = create_pool(&db_config).await?;
    run_migrations(&db).await?;

    let events = JetStreamBus::connect(&config.nats_url).await?;
    events
        .ensure_stream("TELCORE_PLATFORM", vec!["telcore.platform.>".to_string()])
        .await?;
    events
        .ensure_stream("TELCORE_CRM", vec!["telcore.crm.>".to_string()])
        .await?;
    events
        .ensure_stream("TELCORE_BILLING", vec!["telcore.billing.>".to_string()])
        .await?;

    let dispatcher = OutboxDispatcher::new(db.clone(), OutboxRetryPolicy::default());
    let dispatcher_bus = events.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(2));
        loop {
            interval.tick().await;
            if let Err(err) = dispatcher
                .dispatch_once(&dispatcher_bus, Utc::now(), 50)
                .await
            {
                tracing::error!(error = %err, "outbox dispatcher polling error");
            }
        }
    });

    let jwt = JwtService::new(config.jwt_secret.clone(), config.jwt_ttl_seconds)?;

    let mut app_state = AppState::with_default_limiter(Some(db), Some(events), metrics, Some(jwt));
    if let Some(secret) = config.payment_webhook_secret.clone() {
        app_state = app_state.with_payment_webhook_secret(secret);
    }
    if let Ok(radius_cfg) = RadiusDbConfig::from_env() {
        let radius_pools = RadiusPools::connect(&radius_cfg).await?;
        run_radius_migrations(&radius_pools.write).await?;
        app_state = app_state.with_radius_db(radius_pools);
    }
    let app = build_router(app_state);

    let listener = tokio::net::TcpListener::bind(&config.bind_addr).await?;
    tracing::info!(bind_addr = %config.bind_addr, "api-server listening");

    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;

    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sig.recv().await;
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
    tracing::info!("api-server received shutdown signal");
}
