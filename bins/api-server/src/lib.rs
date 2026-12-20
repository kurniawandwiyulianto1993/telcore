mod accounting;
mod accounting_hr;
mod analytics;
mod auth;
mod b2b_billing;
mod billing;
mod branches;
mod catalog;
mod crm_pipeline;
mod customer_portal;
mod customers;
mod dunning;
mod field_service;
mod inventory;
mod inventory_advanced;
mod mfa_sso;
mod monitoring_outage;
mod network;
mod olt;
pub mod openapi;
mod ops_advanced;
pub mod outbox_dispatcher;
mod payments;
mod platform_enterprise;
mod procurement;
mod provisioning;
mod radius;
mod rbac;
mod ticketing;

pub use auth::{AuthProfileResponse, LoginRequest, RefreshRequest, TokenResponse};

use axum::{
    extract::{MatchedPath, Request, State},
    http::{header, HeaderName, HeaderValue, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use chrono::Duration;
use metrics_exporter_prometheus::PrometheusHandle;
use serde::Serialize;
use sqlx::PgPool;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use telcore_core::{
    JwtService, LoginRateLimiter, MasterKey, SecretString, TraceId, TRACE_ID_HEADER,
};
use telcore_db::{radius::RadiusPools, DbError};
use telcore_events::JetStreamBus;
use tracing::Instrument;
use utoipa::ToSchema;

pub(crate) const REFRESH_TOKEN_TTL_DAYS: i64 = 7;

#[derive(Clone)]
pub struct AppState {
    pub db: Option<PgPool>,
    pub events: Option<JetStreamBus>,
    pub metrics: PrometheusHandle,
    pub jwt: Option<JwtService>,
    pub rate_limiter: Arc<Mutex<LoginRateLimiter>>,
    pub payment_webhook_secret: Option<SecretString>,
    pub radius_db: Option<RadiusPools>,
    pub master_key: MasterKey,
}

impl AppState {
    pub fn with_default_limiter(
        db: Option<PgPool>,
        events: Option<JetStreamBus>,
        metrics: PrometheusHandle,
        jwt: Option<JwtService>,
    ) -> Self {
        Self {
            db,
            events,
            metrics,
            jwt,
            rate_limiter: Arc::new(Mutex::new(LoginRateLimiter::new(5, Duration::minutes(15)))),
            payment_webhook_secret: None,
            radius_db: None,
            master_key: MasterKey::from_bytes([0x42; 32]),
        }
    }

    pub fn with_payment_webhook_secret(mut self, secret: SecretString) -> Self {
        self.payment_webhook_secret = Some(secret);
        self
    }

    pub fn with_radius_db(mut self, radius_db: RadiusPools) -> Self {
        self.radius_db = Some(radius_db);
        self
    }

    pub fn with_master_key(mut self, master_key: MasterKey) -> Self {
        self.master_key = master_key;
        self
    }
}

#[derive(Debug, Clone)]
pub struct ApiConfig {
    pub bind_addr: String,
    pub database_url: String,
    pub nats_url: String,
    pub jwt_secret: SecretString,
    pub jwt_ttl_seconds: i64,
    pub payment_webhook_secret: Option<SecretString>,
}

impl ApiConfig {
    pub fn from_lookup<F>(lookup: F) -> Result<Self, anyhow::Error>
    where
        F: Fn(&str) -> Option<String>,
    {
        let env_mode = lookup("TELCORE_ENV")
            .unwrap_or_else(|| "development".to_string())
            .trim()
            .to_ascii_lowercase();
        let is_production = matches!(env_mode.as_str(), "production" | "prod");

        let bind_addr = lookup("API_BIND_ADDR").unwrap_or_else(|| "0.0.0.0:8080".to_string());
        let database_url = lookup("DATABASE_URL")
            .unwrap_or_else(|| "postgres://telcore:telcore@127.0.0.1:5432/telcore".to_string());
        let nats_url = lookup("NATS_URL").unwrap_or_else(|| "nats://127.0.0.1:4222".to_string());

        let raw_jwt_secret = match lookup("JWT_SECRET").filter(|s| !s.trim().is_empty()) {
            Some(secret) => secret,
            None if is_production => {
                anyhow::bail!("JWT_SECRET must be set when TELCORE_ENV is production");
            }
            None => "telcore-dev-jwt-secret-change-in-production".to_string(),
        };
        let jwt_secret = SecretString::new(raw_jwt_secret)?;
        let jwt_ttl_seconds = lookup("JWT_TTL_SECONDS")
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(900);
        let payment_webhook_secret =
            match lookup("PAYMENT_WEBHOOK_SECRET").filter(|s| !s.trim().is_empty()) {
                Some(secret) => Some(SecretString::new(secret)?),
                None if is_production => None,
                None => Some(SecretString::new(
                    "telcore-dev-webhook-secret-change-in-production".to_string(),
                )?),
            };
        Ok(Self {
            bind_addr,
            database_url,
            nats_url,
            jwt_secret,
            jwt_ttl_seconds,
            payment_webhook_secret,
        })
    }

    pub fn from_env() -> Result<Self, anyhow::Error> {
        Self::from_lookup(|key| std::env::var(key).ok())
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct HealthResponse {
    status: &'static str,
    service: &'static str,
    checks: HealthChecks,
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct HealthChecks {
    postgres: &'static str,
    nats: &'static str,
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct ErrorBody {
    error: String,
}

pub fn build_router(state: AppState) -> Router {
    let protected_routes = Router::new()
        .merge(auth::protected_router(&state))
        .merge(mfa_sso::protected_router(&state))
        .merge(branches::router(&state))
        .merge(customers::router(&state))
        .merge(catalog::router(&state))
        .merge(payments::protected_router(&state))
        .merge(billing::router(&state))
        .merge(accounting::router(&state))
        .merge(accounting_hr::router(&state))
        .merge(network::router(&state))
        .merge(radius::router(&state))
        .merge(provisioning::router(&state))
        .merge(dunning::router(&state))
        .merge(crm_pipeline::router(&state))
        .merge(inventory::router(&state))
        .merge(procurement::router(&state))
        .merge(inventory_advanced::router(&state))
        .merge(platform_enterprise::protected_router(&state))
        .merge(b2b_billing::router(&state))
        .merge(ops_advanced::router(&state))
        .merge(ticketing::router(&state))
        .merge(field_service::router(&state))
        .merge(analytics::router(&state))
        .merge(olt::router(&state))
        .merge(monitoring_outage::protected_router(&state))
        .merge(customer_portal::router(&state))
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            rbac::authenticate_middleware,
        ));

    Router::new()
        .route("/healthz", get(healthz_handler))
        .route("/metrics", get(metrics_handler))
        .merge(auth::public_router())
        .merge(mfa_sso::public_router())
        .merge(payments::public_router())
        .merge(monitoring_outage::public_router())
        .merge(platform_enterprise::public_router())
        .merge(protected_routes)
        .layer(middleware::from_fn(trace_and_metrics_middleware))
        .with_state(state)
}

async fn trace_and_metrics_middleware(mut req: Request, next: Next) -> Response {
    let start = Instant::now();
    let method = req.method().as_str().to_string();
    let path = req
        .extensions()
        .get::<MatchedPath>()
        .map(|mp| mp.as_str().to_string())
        .unwrap_or_else(|| req.uri().path().to_string());

    let trace_id = req
        .headers()
        .get(TRACE_ID_HEADER)
        .and_then(|v| v.to_str().ok())
        .and_then(|raw| TraceId::parse(raw).ok())
        .unwrap_or_default();

    req.extensions_mut().insert(trace_id.clone());

    let span = tracing::info_span!(
        "http_request",
        trace_id = %trace_id,
        method = %method,
        path = %path,
    );

    let mut response = next.run(req).instrument(span).await;
    let status = response.status().as_u16().to_string();
    let elapsed_secs = start.elapsed().as_secs_f64();

    metrics::counter!(
        "telcore_http_requests_total",
        "method" => method.clone(),
        "path" => path.clone(),
        "status" => status
    )
    .increment(1);
    metrics::histogram!(
        "telcore_http_request_duration_seconds",
        "method" => method,
        "path" => path
    )
    .record(elapsed_secs);

    if let Ok(header_value) = HeaderValue::from_str(trace_id.as_str()) {
        response
            .headers_mut()
            .insert(HeaderName::from_static(TRACE_ID_HEADER), header_value);
    }

    response
}

#[utoipa::path(
    get,
    path = "/healthz",
    tag = "System",
    responses(
        (status = 200, description = "Service healthy", body = HealthResponse),
        (status = 503, description = "Service degraded", body = HealthResponse)
    )
)]
pub(crate) async fn healthz_handler(State(state): State<AppState>) -> impl IntoResponse {
    let pg_ok = match &state.db {
        Some(pool) => telcore_db::health_check(pool).await.is_ok(),
        None => true,
    };
    let nats_ok = match &state.events {
        Some(bus) => bus.health_check().await.is_ok(),
        None => true,
    };

    let all_ok = pg_ok && nats_ok;
    let status_code = if all_ok {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };

    let body = HealthResponse {
        status: if all_ok { "ok" } else { "degraded" },
        service: "api-server",
        checks: HealthChecks {
            postgres: match (&state.db, pg_ok) {
                (None, _) => "not_configured",
                (Some(_), true) => "ok",
                (Some(_), false) => "error",
            },
            nats: match (&state.events, nats_ok) {
                (None, _) => "not_configured",
                (Some(_), true) => "ok",
                (Some(_), false) => "error",
            },
        },
    };

    (status_code, Json(body))
}

async fn metrics_handler(State(state): State<AppState>) -> impl IntoResponse {
    let rendered = state.metrics.render();
    (
        StatusCode::OK,
        [(
            header::CONTENT_TYPE,
            "text/plain; version=0.0.4; charset=utf-8",
        )],
        rendered,
    )
}

pub(crate) fn require_jwt(state: &AppState) -> Result<&JwtService, Response> {
    state.jwt.as_ref().ok_or_else(|| {
        error_response(
            StatusCode::SERVICE_UNAVAILABLE,
            "auth service not configured",
        )
    })
}

pub(crate) fn error_response(status: StatusCode, message: impl Into<String>) -> Response {
    (
        status,
        Json(ErrorBody {
            error: message.into(),
        }),
    )
        .into_response()
}

pub(crate) fn map_db_error(err: DbError) -> Response {
    match err {
        DbError::Conflict(msg) => error_response(StatusCode::CONFLICT, msg),
        DbError::Validation(msg) => error_response(StatusCode::BAD_REQUEST, msg),
        other => {
            tracing::error!(error = %other, "database error in api-server");
            error_response(StatusCode::INTERNAL_SERVER_ERROR, "internal server error")
        }
    }
}

pub(crate) fn require_db(state: &AppState) -> Result<&PgPool, Response> {
    state
        .db
        .as_ref()
        .ok_or_else(|| error_response(StatusCode::SERVICE_UNAVAILABLE, "database not configured"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path as FsPath;

    #[test]
    fn infra_deploy_and_ci_files_exist() {
        let repo_root = FsPath::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(|p| p.parent())
            .expect("workspace root");

        let required_files = [
            "docker-compose.yml",
            ".env.example",
            ".github/workflows/ci.yml",
            "deploy/systemd/telcore-api-server.service",
            "deploy/systemd/telcore-billing-worker.service",
            "deploy/systemd/telcore-network-worker.service",
        ];

        for rel in required_files {
            assert!(
                repo_root.join(rel).is_file(),
                "expected required infra file to exist: {rel}"
            );
        }
    }

    #[test]
    fn api_config_fails_fast_in_production_without_jwt_secret() {
        let res = ApiConfig::from_lookup(|key| match key {
            "TELCORE_ENV" => Some("production".to_string()),
            _ => None,
        });
        assert!(
            res.is_err(),
            "production mode must fail fast when JWT_SECRET is missing"
        );

        let ok = ApiConfig::from_lookup(|key| match key {
            "TELCORE_ENV" => Some("production".to_string()),
            "JWT_SECRET" => Some("prod-super-secret-signing-key-2026".to_string()),
            _ => None,
        });
        assert!(ok.is_ok(), "production mode with JWT_SECRET must succeed");
    }
}
