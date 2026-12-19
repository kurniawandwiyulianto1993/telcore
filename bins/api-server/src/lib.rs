use axum::{
    extract::{MatchedPath, Path, Query, Request, State},
    http::{header, HeaderName, HeaderValue, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use metrics_exporter_prometheus::PrometheusHandle;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use std::time::Instant;
use telcore_core::{BranchCode, TraceId, TRACE_ID_HEADER};
use telcore_db::{
    branches::{BranchRepo, CreateBranchInput, UpdateBranchInput},
    DbError,
};
use telcore_events::JetStreamBus;
use tracing::Instrument;
use uuid::Uuid;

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

#[derive(Debug, Serialize)]
struct ErrorBody {
    error: String,
}

#[derive(Debug, Deserialize)]
pub struct CreateBranchRequest {
    pub code: String,
    pub name: String,
    pub region: Option<String>,
    pub address: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct UpdateBranchRequest {
    pub code: Option<String>,
    pub name: Option<String>,
    pub region: Option<Option<String>>,
    pub address: Option<Option<String>>,
    pub is_active: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub struct ListBranchesQuery {
    pub active: Option<bool>,
}

pub fn build_router(state: AppState) -> Router {
    Router::new()
        .route("/healthz", get(healthz_handler))
        .route("/metrics", get(metrics_handler))
        .route(
            "/api/v1/branches",
            post(create_branch_handler).get(list_branches_handler),
        )
        .route(
            "/api/v1/branches/{id}",
            get(get_branch_handler)
                .patch(update_branch_handler)
                .delete(delete_branch_handler),
        )
        .route(
            "/api/v1/branches/{id}/activate",
            post(activate_branch_handler),
        )
        .route(
            "/api/v1/branches/{id}/deactivate",
            post(deactivate_branch_handler),
        )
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

fn error_response(status: StatusCode, message: impl Into<String>) -> Response {
    (
        status,
        Json(ErrorBody {
            error: message.into(),
        }),
    )
        .into_response()
}

fn map_db_error(err: DbError) -> Response {
    match err {
        DbError::Conflict(msg) => error_response(StatusCode::CONFLICT, msg),
        DbError::Validation(msg) => error_response(StatusCode::BAD_REQUEST, msg),
        other => {
            tracing::error!(error = %other, "database error in api-server");
            error_response(StatusCode::INTERNAL_SERVER_ERROR, "internal server error")
        }
    }
}

fn require_db(state: &AppState) -> Result<&PgPool, Response> {
    state
        .db
        .as_ref()
        .ok_or_else(|| error_response(StatusCode::SERVICE_UNAVAILABLE, "database not configured"))
}

async fn create_branch_handler(
    State(state): State<AppState>,
    Json(payload): Json<CreateBranchRequest>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    let code = match BranchCode::parse(&payload.code) {
        Ok(c) => c,
        Err(err) => return error_response(StatusCode::BAD_REQUEST, err.to_string()),
    };

    match BranchRepo::create(
        pool,
        CreateBranchInput {
            code,
            name: payload.name,
            region: payload.region,
            address: payload.address,
        },
    )
    .await
    {
        Ok(branch) => (StatusCode::CREATED, Json(branch)).into_response(),
        Err(err) => map_db_error(err),
    }
}

async fn list_branches_handler(
    State(state): State<AppState>,
    Query(query): Query<ListBranchesQuery>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    match BranchRepo::list(pool, query.active).await {
        Ok(branches) => (StatusCode::OK, Json(branches)).into_response(),
        Err(err) => map_db_error(err),
    }
}

async fn get_branch_handler(State(state): State<AppState>, Path(id): Path<Uuid>) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    match BranchRepo::get_by_id(pool, id).await {
        Ok(Some(branch)) => (StatusCode::OK, Json(branch)).into_response(),
        Ok(None) => error_response(StatusCode::NOT_FOUND, "branch not found"),
        Err(err) => map_db_error(err),
    }
}

async fn update_branch_handler(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    Json(payload): Json<UpdateBranchRequest>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    let code = match payload.code {
        Some(raw) => match BranchCode::parse(&raw) {
            Ok(c) => Some(c),
            Err(err) => return error_response(StatusCode::BAD_REQUEST, err.to_string()),
        },
        None => None,
    };

    match BranchRepo::update(
        pool,
        id,
        UpdateBranchInput {
            code,
            name: payload.name,
            region: payload.region,
            address: payload.address,
            is_active: payload.is_active,
        },
    )
    .await
    {
        Ok(Some(branch)) => (StatusCode::OK, Json(branch)).into_response(),
        Ok(None) => error_response(StatusCode::NOT_FOUND, "branch not found"),
        Err(err) => map_db_error(err),
    }
}

async fn activate_branch_handler(State(state): State<AppState>, Path(id): Path<Uuid>) -> Response {
    set_branch_active_handler(state, id, true).await
}

async fn deactivate_branch_handler(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Response {
    set_branch_active_handler(state, id, false).await
}

async fn set_branch_active_handler(state: AppState, id: Uuid, is_active: bool) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    match BranchRepo::set_active(pool, id, is_active).await {
        Ok(Some(branch)) => (StatusCode::OK, Json(branch)).into_response(),
        Ok(None) => error_response(StatusCode::NOT_FOUND, "branch not found"),
        Err(err) => map_db_error(err),
    }
}

async fn delete_branch_handler(State(state): State<AppState>, Path(id): Path<Uuid>) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    match BranchRepo::delete(pool, id).await {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => error_response(StatusCode::NOT_FOUND, "branch not found"),
        Err(err) => map_db_error(err),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use http::{Request, StatusCode};
    use http_body_util::BodyExt;
    use std::path::Path as FsPath;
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

    #[sqlx::test(migrations = "../../crates/db/migrations")]
    async fn branches_crud_http_api_and_matched_path_metrics(pool: PgPool) {
        let state = AppState {
            db: Some(pool),
            events: None,
            metrics: test_metrics_handle(),
        };

        // 1. Create branch
        let create_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/branches")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        r#"{"code":"mdn-01","name":"Cabang Medan","region":"Sumut"}"#,
                    ))
                    .expect("request"),
            )
            .await
            .expect("create response");
        assert_eq!(create_resp.status(), StatusCode::CREATED);
        let created_bytes = create_resp
            .into_body()
            .collect()
            .await
            .expect("body")
            .to_bytes();
        let created: serde_json::Value = serde_json::from_slice(&created_bytes).expect("json");
        assert_eq!(created["code"], "MDN-01");
        assert_eq!(created["is_active"], true);
        let branch_id = created["id"].as_str().expect("id string").to_string();

        // 2. Duplicate code -> 409 Conflict
        let dup_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/branches")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"code":"MDN-01","name":"Cabang Duplikat"}"#))
                    .expect("request"),
            )
            .await
            .expect("dup response");
        assert_eq!(dup_resp.status(), StatusCode::CONFLICT);

        // 3. Get by ID
        let get_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/branches/{branch_id}"))
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("get response");
        assert_eq!(get_resp.status(), StatusCode::OK);

        // 4. Deactivate
        let deact_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/branches/{branch_id}/deactivate"))
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("deactivate response");
        assert_eq!(deact_resp.status(), StatusCode::OK);
        let deact_bytes = deact_resp
            .into_body()
            .collect()
            .await
            .expect("body")
            .to_bytes();
        let deact_json: serde_json::Value = serde_json::from_slice(&deact_bytes).expect("json");
        assert_eq!(deact_json["is_active"], false);

        // 5. Verify MatchedPath prevents high-cardinality UUID labels in /metrics
        let metrics_resp = build_router(state)
            .oneshot(
                Request::builder()
                    .uri("/metrics")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("metrics response");
        let metrics_bytes = metrics_resp
            .into_body()
            .collect()
            .await
            .expect("body")
            .to_bytes();
        let metrics_text = String::from_utf8(metrics_bytes.to_vec()).expect("utf8");
        assert!(
            metrics_text.contains(r#"path="/api/v1/branches/{id}""#),
            "expected MatchedPath template in metrics, got:\n{metrics_text}"
        );
        assert!(
            !metrics_text.contains(&branch_id),
            "raw UUID must not appear in Prometheus path label"
        );
    }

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
}
