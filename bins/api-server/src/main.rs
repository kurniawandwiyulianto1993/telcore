use api_server::{build_router, outbox_dispatcher::OutboxDispatcher, ApiConfig, AppState};
use std::time::Duration;
use telcore_core::{JwtService, OutboxRetryPolicy};
use telcore_db::{
    create_pool,
    oss::radius::{run_radius_migrations, RadiusDbConfig, RadiusPools},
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
        max_connections: config.db_max_connections,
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

    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
    let dispatcher = OutboxDispatcher::new(db.clone(), OutboxRetryPolicy::default());
    let dispatcher_bus = events.clone();
    let cleanup_pool = db.clone();
    let mut cleanup_shutdown_rx = shutdown_rx.clone();
    let cleanup_handle = tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(300));
        loop {
            tokio::select! {
                _ = interval.tick() => {
                    if let Err(err) = telcore_db::platform::auth::AuthRepo::purge_expired_login_rate_limits(
                        &cleanup_pool,
                        chrono::Utc::now(),
                    ).await {
                        tracing::warn!(error = %err, "failed to purge expired login rate limits");
                    }
                }
                _ = cleanup_shutdown_rx.changed() => {
                    break;
                }
            }
        }
    });

    let dispatcher_handle = tokio::spawn(async move {
        dispatcher
            .run_until_shutdown(&dispatcher_bus, Duration::from_secs(2), 50, shutdown_rx)
            .await;
    });

    let jwt = JwtService::new(config.jwt_secret.clone(), config.jwt_ttl_seconds)?;

    let mut app_state = AppState::with_default_limiter(Some(db), Some(events), metrics, Some(jwt))
        .with_master_key(config.master_key.clone())
        .with_security(config.security.clone());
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

    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(async move {
        shutdown_signal().await;
        let _ = shutdown_tx.send(true);
    })
    .await?;

    if let Err(err) = cleanup_handle.await {
        tracing::error!(error = %err, "login rate limit cleanup task join error during shutdown");
    }
    if let Err(err) = dispatcher_handle.await {
        tracing::error!(error = %err, "outbox dispatcher task join error during shutdown");
    }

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
