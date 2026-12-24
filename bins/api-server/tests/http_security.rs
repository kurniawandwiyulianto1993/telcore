use api_server::{build_router, ApiConfig, AppState, HttpSecurityConfig, IpCidr};
use axum::{
    body::Body,
    extract::ConnectInfo,
    http::{header, Method, Request, StatusCode},
};
use metrics_exporter_prometheus::PrometheusBuilder;
use std::net::SocketAddr;
use tower::ServiceExt;

fn test_state(security: HttpSecurityConfig) -> AppState {
    let metrics = PrometheusBuilder::new().build_recorder().handle();
    AppState::with_default_limiter(None, None, metrics, None).with_security(security)
}

fn req_with_peer(method: Method, uri: &str, peer: &str, headers: &[(&str, &str)]) -> Request<Body> {
    let mut builder = Request::builder().method(method).uri(uri);
    for (k, v) in headers {
        builder = builder.header(*k, *v);
    }
    let mut req = builder.body(Body::empty()).expect("req");
    req.extensions_mut()
        .insert(ConnectInfo(peer.parse::<SocketAddr>().expect("peer addr")));
    req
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
async fn untrusted_peer_cannot_bypass_rate_limit_with_spoofed_xff() {
    let state = test_state(HttpSecurityConfig {
        public_rate_limit_max_requests: 2,
        public_rate_limit_window_secs: 60,
        ..Default::default()
    });

    for spoofed in ["198.51.100.1", "198.51.100.2"] {
        let resp = build_router(state.clone())
            .oneshot(req_with_peer(
                Method::GET,
                "/api/public/v1/openapi.json",
                "203.0.113.10:40001",
                &[("x-forwarded-for", spoofed)],
            ))
            .await
            .expect("resp");
        assert_eq!(resp.status(), StatusCode::OK);
    }

    let throttled = build_router(state)
        .oneshot(req_with_peer(
            Method::GET,
            "/api/public/v1/openapi.json",
            "203.0.113.10:40002",
            &[("x-forwarded-for", "198.51.100.3")],
        ))
        .await
        .expect("resp");
    assert_eq!(throttled.status(), StatusCode::TOO_MANY_REQUESTS);
    assert!(throttled.headers().get(header::RETRY_AFTER).is_some());
}

#[tokio::test]
async fn trusted_proxy_extracts_real_client_ip_from_right_side_of_xff() {
    let state = test_state(HttpSecurityConfig {
        public_rate_limit_max_requests: 2,
        public_rate_limit_window_secs: 60,
        trusted_proxies: vec![IpCidr::parse("10.0.0.0/8").expect("cidr")],
        trusted_proxy_count: 1,
        ..Default::default()
    });

    // Real client A spoofs leftmost XFF values but still hits its own limit.
    for spoofed in ["192.0.2.1", "192.0.2.2"] {
        let xff = format!("{spoofed}, 203.0.113.20");
        let resp = build_router(state.clone())
            .oneshot(req_with_peer(
                Method::GET,
                "/api/public/v1/openapi.json",
                "10.0.0.10:50000",
                &[("x-forwarded-for", &xff)],
            ))
            .await
            .expect("resp");
        assert_eq!(resp.status(), StatusCode::OK);
    }

    let throttled_a = build_router(state.clone())
        .oneshot(req_with_peer(
            Method::GET,
            "/api/public/v1/openapi.json",
            "10.0.0.10:50000",
            &[("x-forwarded-for", "192.0.2.3, 203.0.113.20")],
        ))
        .await
        .expect("resp");
    assert_eq!(throttled_a.status(), StatusCode::TOO_MANY_REQUESTS);

    // Distinct real client B behind the same trusted proxy has its own bucket.
    let allowed_b = build_router(state)
        .oneshot(req_with_peer(
            Method::GET,
            "/api/public/v1/openapi.json",
            "10.0.0.10:50000",
            &[("x-forwarded-for", "203.0.113.21")],
        ))
        .await
        .expect("resp");
    assert_eq!(allowed_b.status(), StatusCode::OK);
}

#[tokio::test]
async fn random_api_keys_do_not_bypass_rate_limit_or_create_new_buckets() {
    let state = test_state(HttpSecurityConfig {
        public_rate_limit_max_requests: 2,
        public_rate_limit_window_secs: 60,
        ..Default::default()
    });

    for key in ["tk_random_1", "tk_random_2"] {
        let resp = build_router(state.clone())
            .oneshot(req_with_peer(
                Method::GET,
                "/api/public/v1/openapi.json",
                "203.0.113.30:41000",
                &[("x-api-key", key)],
            ))
            .await
            .expect("resp");
        assert_eq!(resp.status(), StatusCode::OK);
    }

    let throttled = build_router(state.clone())
        .oneshot(req_with_peer(
            Method::GET,
            "/api/public/v1/openapi.json",
            "203.0.113.30:41000",
            &[("x-api-key", "tk_random_3")],
        ))
        .await
        .expect("resp");
    assert_eq!(throttled.status(), StatusCode::TOO_MANY_REQUESTS);

    let bucket_count = state
        .public_rate_limiter
        .lock()
        .expect("limiter lock")
        .len();
    assert_eq!(
        bucket_count, 1,
        "random x-api-key headers must not allocate separate buckets"
    );
}

#[test]
fn api_config_parses_cors_allowed_origins_and_security_limits() {
    let cfg = ApiConfig::from_lookup(|key| match key {
        "CORS_ALLOWED_ORIGINS" => {
            Some(" https://portal.telcore.id , https://ops.telcore.id , ".to_string())
        }
        "HTTP_MAX_BODY_BYTES" => Some("1048576".to_string()),
        "HTTP_REQUEST_TIMEOUT_SECS" => Some("15".to_string()),
        "TRUSTED_PROXIES" => Some(" 10.0.0.0/8 , 127.0.0.1 ".to_string()),
        "TRUSTED_PROXY_COUNT" => Some("2".to_string()),
        "PUBLIC_RATE_LIMIT_MAX_BUCKETS" => Some("5000".to_string()),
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
    assert_eq!(cfg.security.trusted_proxies.len(), 2);
    assert!(cfg
        .security
        .is_trusted_proxy("10.1.2.3".parse().expect("ip")));
    assert!(cfg
        .security
        .is_trusted_proxy("127.0.0.1".parse().expect("ip")));
    assert!(!cfg
        .security
        .is_trusted_proxy("203.0.113.1".parse().expect("ip")));
    assert_eq!(cfg.security.trusted_proxy_count, 2);
    assert_eq!(cfg.security.public_rate_limit_max_buckets, 5000);
}

#[test]
fn production_config_without_trusted_proxies_is_valid_and_flags_warning() {
    let cfg = ApiConfig::from_lookup(|key| match key {
        "TELCORE_ENV" => Some("production".to_string()),
        "MASTER_KEY" => {
            Some("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".to_string())
        }
        "JWT_SECRET" => Some("super-long-production-jwt-secret-key-at-least-32-bytes".to_string()),
        _ => None,
    })
    .expect("production config without TRUSTED_PROXIES must remain valid");
    assert!(cfg.security.is_production);
    assert!(cfg.security.trusted_proxies.is_empty());
    assert!(cfg.security.should_warn_empty_trusted_proxies());

    let configured_cfg = ApiConfig::from_lookup(|key| match key {
        "TELCORE_ENV" => Some("production".to_string()),
        "MASTER_KEY" => {
            Some("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".to_string())
        }
        "JWT_SECRET" => Some("super-long-production-jwt-secret-key-at-least-32-bytes".to_string()),
        "TRUSTED_PROXIES" => Some("172.28.0.0/24".to_string()),
        "TRUSTED_PROXY_COUNT" => Some("1".to_string()),
        _ => None,
    })
    .expect("production config with TRUSTED_PROXIES");
    assert!(!configured_cfg.security.should_warn_empty_trusted_proxies());

    let dev_cfg = ApiConfig::from_lookup(|_| None).expect("dev config");
    assert!(!dev_cfg.security.should_warn_empty_trusted_proxies());
}

#[tokio::test]
async fn compose_subnet_proxy_isolates_rate_limit_buckets_by_forwarded_ip() {
    let state = test_state(HttpSecurityConfig {
        public_rate_limit_max_requests: 2,
        public_rate_limit_window_secs: 60,
        trusted_proxies: vec![IpCidr::parse("172.28.0.0/24").expect("compose subnet cidr")],
        trusted_proxy_count: 1,
        ..Default::default()
    });

    // Exhaust client A's bucket through the compose network Nginx peer.
    for _ in 0..2 {
        let resp = build_router(state.clone())
            .oneshot(req_with_peer(
                Method::GET,
                "/api/public/v1/openapi.json",
                "172.28.0.10:50001",
                &[("x-forwarded-for", "198.51.100.10")],
            ))
            .await
            .expect("resp");
        assert_eq!(resp.status(), StatusCode::OK);
    }

    let throttled_a = build_router(state.clone())
        .oneshot(req_with_peer(
            Method::GET,
            "/api/public/v1/openapi.json",
            "172.28.0.10:50002",
            &[("x-forwarded-for", "198.51.100.10")],
        ))
        .await
        .expect("resp");
    assert_eq!(throttled_a.status(), StatusCode::TOO_MANY_REQUESTS);

    // Client B arriving via the same compose proxy peer gets its own bucket.
    let allowed_b = build_router(state)
        .oneshot(req_with_peer(
            Method::GET,
            "/api/public/v1/openapi.json",
            "172.28.0.10:50003",
            &[("x-forwarded-for", "198.51.100.11")],
        ))
        .await
        .expect("resp");
    assert_eq!(allowed_b.status(), StatusCode::OK);
}
