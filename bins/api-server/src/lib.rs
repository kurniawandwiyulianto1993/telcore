use axum::{
    extract::{Request, State},
    http::{header, HeaderName, HeaderValue, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use metrics_exporter_prometheus::PrometheusHandle;
use serde::Serialize;
use sqlx::PgPool;
use std::time::Instant;
use telcore_core::{TraceId, TRACE_ID_HEADER};
use telcore_events::JetStreamBus;
use tracing::Instrument;

#[derive(Clone)]
pub struct AppState {
    pub db: Option<PgPool>,
    pub events: Option<JetStreamBus>,
    pub metrics: PrometheusHandle,
}

#[derive(Debug, Clone)]
pub struct ApiConfig {
    pub bind_addr: String,
    pub database_url: String,
    pub nats_url: String,
}

impl ApiConfig {
    pub fn from_env() -> Result<Self, anyhow::Error> {
        let bind_addr =
            std::env::var("API_BIND_ADDR").unwrap_or_else(|_| "0.0.0.0:8080".to_string());
        let database_url = std::env::var("DATABASE_URL")
            .unwrap_or_else(|_| "postgres://telcore:telcore@127.0.0.1:5432/telcore".to_string());
        let nats_url =
            std::env::var("NATS_URL").unwrap_or_else(|_| "nats://127.0.0.1:4222".to_string());
        Ok(Self {
            bind_addr,
            database_url,
            nats_url,
        })
    }
}

#[derive(Debug, Serialize)]
struct HealthResponse {
    status: &'static str,
    service: &'static str,
    checks: HealthChecks,
}

#[derive(Debug, Serialize)]
struct HealthChecks {
    postgres: &'static str,
    nats: &'static str,
}

pub fn build_router(state: AppState) -> Router {
    Router::new()
        .route("/healthz", get(healthz_handler))
        .route("/metrics", get(metrics_handler))
        .layer(middleware::from_fn(trace_and_metrics_middleware))
        .with_state(state)
}

async fn trace_and_metrics_middleware(mut req: Request, next: Next) -> Response {
    let start = Instant::now();
    let method = req.method().as_str().to_string();
    let path = req.uri().path().to_string();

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

async fn healthz_handler(State(state): State<AppState>) -> impl IntoResponse {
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

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use http::{Request, StatusCode};
    use http_body_util::BodyExt;
    use std::path::Path;
    use std::sync::OnceLock;
    use telcore_core::TRACE_ID_HEADER;
    use tower::ServiceExt;

    fn test_metrics_handle() -> PrometheusHandle {
        static HANDLE: OnceLock<PrometheusHandle> = OnceLock::new();
        HANDLE
            .get_or_init(|| {
                telcore_events::observability::init_prometheus_recorder()
                    .expect("prometheus recorder should initialize")
            })
            .clone()
    }

    #[tokio::test]
    async fn healthz_returns_ok_and_preserves_incoming_trace_id() {
        let app = build_router(AppState {
            db: None,
            events: None,
            metrics: test_metrics_handle(),
        });

        let req = Request::builder()
            .uri("/healthz")
            .header(TRACE_ID_HEADER, "trace-api-healthz-001")
            .body(Body::empty())
            .expect("request");

        let resp = app.oneshot(req).await.expect("response");
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(
            resp.headers()
                .get(TRACE_ID_HEADER)
                .and_then(|v| v.to_str().ok()),
            Some("trace-api-healthz-001")
        );

        let body = resp
            .into_body()
            .collect()
            .await
            .expect("collect body")
            .to_bytes();
        let json: serde_json::Value = serde_json::from_slice(&body).expect("json");
        assert_eq!(json["status"], "ok");
        assert_eq!(json["service"], "api-server");
    }

    #[tokio::test]
    async fn healthz_generates_trace_id_when_header_is_absent() {
        let app = build_router(AppState {
            db: None,
            events: None,
            metrics: test_metrics_handle(),
        });

        let req = Request::builder()
            .uri("/healthz")
            .body(Body::empty())
            .expect("request");

        let resp = app.oneshot(req).await.expect("response");
        assert_eq!(resp.status(), StatusCode::OK);
        let trace_header = resp
            .headers()
            .get(TRACE_ID_HEADER)
            .and_then(|v| v.to_str().ok())
            .expect("x-trace-id header should be generated");
        assert!(!trace_header.is_empty());
    }

    #[tokio::test]
    async fn metrics_endpoint_exposes_prometheus_format_after_requests() {
        let state = AppState {
            db: None,
            events: None,
            metrics: test_metrics_handle(),
        };

        let _ = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .uri("/healthz")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("healthz response");

        let resp = build_router(state)
            .oneshot(
                Request::builder()
                    .uri("/metrics")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("metrics response");

        assert_eq!(resp.status(), StatusCode::OK);
        let body = resp
            .into_body()
            .collect()
            .await
            .expect("collect body")
            .to_bytes();
        let text = String::from_utf8(body.to_vec()).expect("utf8");
        assert!(
            text.contains("telcore_http_requests_total"),
            "expected telcore_http_requests_total in /metrics output, got:\n{text}"
        );
    }

    #[test]
    fn infra_deploy_and_ci_files_exist() {
        let repo_root = Path::new(env!("CARGO_MANIFEST_DIR"))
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
}
