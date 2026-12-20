use axum::{
    extract::{Request, State},
    http::{header, HeaderName, HeaderValue, Method, StatusCode},
    middleware::Next,
    response::Response,
};
use chrono::{DateTime, Duration, Utc};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration as StdDuration;
use telcore_core::hash_public_api_key;
use tower_http::cors::{AllowOrigin, CorsLayer};

use crate::{error_response, AppState};

pub const DEFAULT_MAX_BODY_BYTES: usize = 2 * 1024 * 1024; // 2 MiB
pub const DEFAULT_REQUEST_TIMEOUT_SECS: u64 = 30;
pub const DEFAULT_PUBLIC_RATE_LIMIT_MAX_REQUESTS: usize = 120;
pub const DEFAULT_PUBLIC_RATE_LIMIT_WINDOW_SECS: i64 = 60;

#[derive(Debug, Clone)]
pub struct HttpSecurityConfig {
    pub is_production: bool,
    pub cors_allowed_origins: Vec<String>,
    pub max_body_bytes: usize,
    pub request_timeout_secs: u64,
    pub public_rate_limit_max_requests: usize,
    pub public_rate_limit_window_secs: i64,
}

impl Default for HttpSecurityConfig {
    fn default() -> Self {
        Self {
            is_production: false,
            cors_allowed_origins: Vec::new(),
            max_body_bytes: DEFAULT_MAX_BODY_BYTES,
            request_timeout_secs: DEFAULT_REQUEST_TIMEOUT_SECS,
            public_rate_limit_max_requests: DEFAULT_PUBLIC_RATE_LIMIT_MAX_REQUESTS,
            public_rate_limit_window_secs: DEFAULT_PUBLIC_RATE_LIMIT_WINDOW_SECS,
        }
    }
}

#[derive(Debug)]
struct RateBucket {
    window_start: DateTime<Utc>,
    count: usize,
}

#[derive(Debug)]
pub struct PublicRateLimiter {
    max_requests: usize,
    window: Duration,
    buckets: HashMap<String, RateBucket>,
}

impl PublicRateLimiter {
    pub fn new(max_requests: usize, window: Duration) -> Self {
        Self {
            max_requests,
            window,
            buckets: HashMap::new(),
        }
    }

    pub fn check(&mut self, key: &str, now: DateTime<Utc>) -> Result<(), i64> {
        let entry = self
            .buckets
            .entry(key.to_string())
            .or_insert_with(|| RateBucket {
                window_start: now,
                count: 0,
            });

        if now - entry.window_start >= self.window {
            entry.window_start = now;
            entry.count = 0;
        }

        if entry.count >= self.max_requests {
            let elapsed = (now - entry.window_start).num_seconds().max(0);
            let retry_after = (self.window.num_seconds() - elapsed).max(1);
            return Err(retry_after);
        }

        entry.count += 1;
        Ok(())
    }
}

pub type SharedPublicRateLimiter = Arc<Mutex<PublicRateLimiter>>;

pub fn build_cors_layer(allowed_origins: &[String]) -> CorsLayer {
    let parsed_origins: Vec<HeaderValue> = allowed_origins
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .filter_map(|s| HeaderValue::from_str(s).ok())
        .collect();

    let allow_origin = if parsed_origins.is_empty() {
        AllowOrigin::list(Vec::<HeaderValue>::new())
    } else {
        AllowOrigin::list(parsed_origins)
    };

    CorsLayer::new()
        .allow_origin(allow_origin)
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::PATCH,
            Method::DELETE,
            Method::OPTIONS,
        ])
        .allow_headers([
            header::AUTHORIZATION,
            header::CONTENT_TYPE,
            HeaderName::from_static("x-api-key"),
            HeaderName::from_static("x-trace-id"),
            HeaderName::from_static("x-telcore-signature"),
            HeaderName::from_static("x-telcore-timestamp"),
        ])
        .max_age(StdDuration::from_secs(3600))
}

pub async fn security_headers_middleware(
    State(state): State<AppState>,
    req: Request,
    next: Next,
) -> Response {
    let mut resp = next.run(req).await;
    let headers = resp.headers_mut();
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("strict-origin-when-cross-origin"),
    );
    if state.security.is_production {
        headers.insert(
            header::STRICT_TRANSPORT_SECURITY,
            HeaderValue::from_static("max-age=31536000; includeSubDomains"),
        );
    }
    resp
}

pub async fn request_timeout_middleware(
    State(state): State<AppState>,
    req: Request,
    next: Next,
) -> Response {
    let timeout = StdDuration::from_secs(state.security.request_timeout_secs.max(1));
    match tokio::time::timeout(timeout, next.run(req)).await {
        Ok(resp) => resp,
        Err(_) => error_response(StatusCode::GATEWAY_TIMEOUT, "request timeout"),
    }
}

fn is_rate_limited_public_path(path: &str) -> bool {
    path.starts_with("/api/public/v1/")
        || path.starts_with("/api/v1/portal/")
        || path == "/api/v1/webhooks/payments"
}

fn extract_rate_limit_key(req: &Request) -> String {
    if let Some(raw_key) = req
        .headers()
        .get("x-api-key")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return format!("api_key:{}", hash_public_api_key(raw_key));
    }

    if let Some(xff) = req
        .headers()
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(',').next())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return format!("ip:{xff}");
    }

    if let Some(real_ip) = req
        .headers()
        .get("x-real-ip")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return format!("ip:{real_ip}");
    }

    "ip:unknown".to_string()
}

pub async fn public_rate_limit_middleware(
    State(state): State<AppState>,
    req: Request,
    next: Next,
) -> Response {
    let path = req.uri().path();
    if !is_rate_limited_public_path(path) {
        return next.run(req).await;
    }

    let key = extract_rate_limit_key(&req);
    let now = Utc::now();
    let check_result = {
        let mut limiter = state
            .public_rate_limiter
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        limiter.check(&key, now)
    };

    if let Err(retry_after) = check_result {
        let mut resp = error_response(StatusCode::TOO_MANY_REQUESTS, "rate limit exceeded");
        if let Ok(val) = HeaderValue::from_str(&retry_after.to_string()) {
            resp.headers_mut().insert(header::RETRY_AFTER, val);
        }
        return resp;
    }

    next.run(req).await
}

pub fn parse_cors_allowed_origins(raw: Option<String>) -> Vec<String> {
    raw.unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}
