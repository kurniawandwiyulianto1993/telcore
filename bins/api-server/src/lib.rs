use axum::Router;
use metrics_exporter_prometheus::PrometheusHandle;
use sqlx::PgPool;
use telcore_events::JetStreamBus;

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
        todo!("implement ApiConfig::from_env")
    }
}

pub fn build_router(_state: AppState) -> Router {
    todo!("implement build_router with /healthz, /metrics, and x-trace-id correlation middleware")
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
