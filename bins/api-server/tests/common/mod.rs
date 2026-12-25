#![allow(dead_code)]

use api_server::{build_router, AppState};
use axum::body::Body;
use axum::Router;
use http::{Method, Request, StatusCode};
use http_body_util::BodyExt;
use metrics_exporter_prometheus::PrometheusHandle;
use sqlx::PgPool;
use std::sync::OnceLock;
use telcore_core::{hash_password, JwtService, SecretString};
use telcore_db::oss::radius::RadiusPools;
use telcore_db::platform::auth::{AuthRepo, CreateUserInput};
use tower::ServiceExt;
use uuid::Uuid;

pub fn test_metrics_handle() -> PrometheusHandle {
    static HANDLE: OnceLock<PrometheusHandle> = OnceLock::new();
    HANDLE
        .get_or_init(|| {
            telcore_events::observability::init_prometheus_recorder()
                .expect("prometheus recorder should initialize")
        })
        .clone()
}

pub fn test_jwt_service() -> JwtService {
    JwtService::new(
        SecretString::new("test-jwt-secret-key-for-telcore-api-server").expect("secret"),
        900,
    )
    .expect("jwt")
}

pub fn build_test_app(pool: Option<PgPool>, jwt: Option<JwtService>) -> Router {
    build_router(AppState::with_default_limiter(
        pool,
        None,
        test_metrics_handle(),
        jwt,
    ))
}

pub fn build_test_app_with_pool(pool: PgPool) -> Router {
    build_test_app(Some(pool), Some(test_jwt_service()))
}

pub fn build_test_app_with_radius(pool: PgPool, radius_db: RadiusPools) -> Router {
    build_router(
        AppState::with_default_limiter(
            Some(pool),
            None,
            test_metrics_handle(),
            Some(test_jwt_service()),
        )
        .with_radius_db(radius_db),
    )
}

#[allow(clippy::too_many_arguments)]
pub async fn seed_user_and_login(
    pool: &PgPool,
    app: &Router,
    username: &str,
    email: &str,
    full_name: &str,
    password: &str,
    role_slug: &str,
    branch_ids: Vec<Uuid>,
    all_branches: bool,
) -> (Uuid, String) {
    let password_hash =
        hash_password(&SecretString::new(password).expect("secret")).expect("hash password");
    let user = AuthRepo::create_user(
        pool,
        CreateUserInput {
            username: username.to_string(),
            email: email.to_string(),
            full_name: full_name.to_string(),
            password_hash,
            role_slugs: vec![role_slug.to_string()],
            branch_ids,
            all_branches,
        },
    )
    .await
    .expect("create seeded test user");

    let (status, body) = send_json_request(
        app,
        Method::POST,
        "/api/v1/auth/login",
        None,
        Some(serde_json::json!({
            "email": email,
            "password": password
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "login failed for {email}: {body}");
    let token = body["access_token"]
        .as_str()
        .expect("access_token in login response")
        .to_string();
    (user.id, token)
}

pub async fn send_json_request(
    app: &Router,
    method: Method,
    uri: &str,
    bearer: Option<&str>,
    body: Option<serde_json::Value>,
) -> (StatusCode, serde_json::Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(token) = bearer {
        builder = builder.header("authorization", format!("Bearer {token}"));
    }
    let req = if let Some(payload) = body {
        builder
            .header("content-type", "application/json")
            .body(Body::from(payload.to_string()))
            .expect("build json request")
    } else {
        builder.body(Body::empty()).expect("build empty request")
    };
    let resp = app.clone().oneshot(req).await.expect("oneshot response");
    let status = resp.status();
    let bytes = resp
        .into_body()
        .collect()
        .await
        .expect("collect response body")
        .to_bytes();
    let parsed = if bytes.is_empty() {
        serde_json::Value::Null
    } else {
        serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| serde_json::Value::String(String::from_utf8_lossy(&bytes).into()))
    };
    (status, parsed)
}

pub async fn send_raw_request(app: &Router, req: Request<Body>) -> (StatusCode, Vec<u8>) {
    let resp = app.clone().oneshot(req).await.expect("oneshot response");
    let status = resp.status();
    let bytes = resp
        .into_body()
        .collect()
        .await
        .expect("collect response body")
        .to_bytes()
        .to_vec();
    (status, bytes)
}

pub async fn create_isolated_radius_pool() -> RadiusPools {
    let radius_url = std::env::var("RADIUS_DATABASE_URL")
        .or_else(|_| std::env::var("DATABASE_URL"))
        .expect("RADIUS_DATABASE_URL or DATABASE_URL must be set");
    let pool = PgPool::connect(&radius_url)
        .await
        .expect("connect isolated radius pool");
    RadiusPools::from_single_pool(pool)
}
