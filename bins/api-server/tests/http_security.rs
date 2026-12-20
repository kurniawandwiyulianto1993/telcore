use api_server::{build_router, ApiConfig, AppState, HttpSecurityConfig};
use axum::{
    body::Body,
    http::{header, Method, Request, StatusCode},
};
use metrics_exporter_prometheus::PrometheusBuilder;
use tower::ServiceExt;

fn test_state(security: HttpSecurityConfig) -> AppState {
    let metrics = PrometheusBuilder::new().build_recorder().handle();
    AppState::with_default_limiter(None, None, metrics, None).with_security(security)
}

#[tokio::test]
async fn security_headers_are_attached_and_hsts_only_in_production() {
    let dev_app = build_router(test_state(HttpSecurityConfig {
        is_production: false,
        ..Default::default()
    }));
    let dev_resp = dev_app
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/public/v1/openapi.json")
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(dev_resp.status(), StatusCode::OK);
    assert_eq!(
        dev_resp
            .headers()
            .get(header::X_CONTENT_TYPE_OPTIONS)
            .and_then(|v| v.to_str().ok()),
        Some("nosniff")
    );
    assert_eq!(
        dev_resp
            .headers()
            .get(header::X_FRAME_OPTIONS)
            .and_then(|v| v.to_str().ok()),
        Some("DENY")
    );
    assert_eq!(
        dev_resp
            .headers()
            .get(header::REFERRER_POLICY)
            .and_then(|v| v.to_str().ok()),
        Some("strict-origin-when-cross-origin")
    );
    assert!(
        dev_resp
            .headers()
            .get(header::STRICT_TRANSPORT_SECURITY)
            .is_none(),
        "HSTS must not be set outside production"
    );

    let prod_app = build_router(test_state(HttpSecurityConfig {
        is_production: true,
        ..Default::default()
    }));
    let prod_resp = prod_app
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/public/v1/openapi.json")
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(
        prod_resp
            .headers()
            .get(header::STRICT_TRANSPORT_SECURITY)
            .and_then(|v| v.to_str().ok()),
        Some("max-age=31536000; includeSubDomains")
    );
}

#[tokio::test]
async fn cors_preflight_allows_configured_origin_and_rejects_unlisted_origin() {
    let state = test_state(HttpSecurityConfig {
        cors_allowed_origins: vec![
            "https://portal.telcore.id".to_string(),
            "https://ops.telcore.id".to_string(),
        ],
        ..Default::default()
    });

    let allowed_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method(Method::OPTIONS)
                .uri("/api/v1/auth/login")
                .header(header::ORIGIN, "https://portal.telcore.id")
                .header(header::ACCESS_CONTROL_REQUEST_METHOD, "POST")
                .header(header::ACCESS_CONTROL_REQUEST_HEADERS, "content-type")
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(
        allowed_resp
            .headers()
            .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
            .and_then(|v| v.to_str().ok()),
        Some("https://portal.telcore.id")
    );

    let denied_resp = build_router(state)
        .oneshot(
            Request::builder()
                .method(Method::OPTIONS)
                .uri("/api/v1/auth/login")
                .header(header::ORIGIN, "https://evil.example.com")
                .header(header::ACCESS_CONTROL_REQUEST_METHOD, "POST")
                .header(header::ACCESS_CONTROL_REQUEST_HEADERS, "content-type")
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert!(
        denied_resp
            .headers()
            .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
            .is_none(),
        "unlisted origin must not receive Access-Control-Allow-Origin"
    );
}

#[tokio::test]
async fn payload_exceeding_body_limit_returns_413_payload_too_large() {
    let app = build_router(test_state(HttpSecurityConfig {
        max_body_bytes: 64,
        ..Default::default()
    }));

    let oversized = serde_json::json!({
        "identifier": "admin@telcore.id",
        "password": "x".repeat(256)
    })
    .to_string();

    let resp = app
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/auth/login")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(oversized))
                .expect("req"),
        )
        .await
        .expect("resp");

    assert_eq!(resp.status(), StatusCode::PAYLOAD_TOO_LARGE);
}

#[tokio::test]
async fn burst_requests_to_public_endpoints_return_429_and_isolate_api_keys() {
    let state = test_state(HttpSecurityConfig {
        public_rate_limit_max_requests: 2,
        public_rate_limit_window_secs: 60,
        ..Default::default()
    });

    for _ in 0..2 {
        let resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method(Method::GET)
                    .uri("/api/public/v1/openapi.json")
                    .header("x-forwarded-for", "203.0.113.10")
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(resp.status(), StatusCode::OK);
    }

    let throttled = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/public/v1/openapi.json")
                .header("x-forwarded-for", "203.0.113.10")
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(throttled.status(), StatusCode::TOO_MANY_REQUESTS);
    assert!(throttled.headers().get(header::RETRY_AFTER).is_some());

    // Different API key / IP must have its own bucket
    let other_resp = build_router(state)
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/public/v1/openapi.json")
                .header("x-api-key", "tk_live_other_tenant")
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(other_resp.status(), StatusCode::OK);
}

#[test]
fn api_config_parses_cors_allowed_origins_and_security_limits() {
    let cfg = ApiConfig::from_lookup(|key| match key {
        "CORS_ALLOWED_ORIGINS" => {
            Some(" https://portal.telcore.id , https://ops.telcore.id , ".to_string())
        }
        "HTTP_MAX_BODY_BYTES" => Some("1048576".to_string()),
        "HTTP_REQUEST_TIMEOUT_SECS" => Some("15".to_string()),
        _ => None,
    })
    .expect("valid security config");

    assert_eq!(
        cfg.security.cors_allowed_origins,
        vec![
            "https://portal.telcore.id".to_string(),
            "https://ops.telcore.id".to_string(),
        ]
    );
    assert_eq!(cfg.security.max_body_bytes, 1_048_576);
    assert_eq!(cfg.security.request_timeout_secs, 15);
}
