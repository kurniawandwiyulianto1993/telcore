use axum::{
    extract::{ConnectInfo, Request, State},
    http::{header, HeaderName, HeaderValue, Method, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
};
use chrono::{DateTime, Duration, Utc};
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration as StdDuration;
use tower_http::cors::{AllowOrigin, CorsLayer};

use crate::{error::ApiError, AppState, ErrorBody};

pub const DEFAULT_MAX_BODY_BYTES: usize = 2 * 1024 * 1024; // 2 MiB
pub const DEFAULT_REQUEST_TIMEOUT_SECS: u64 = 30;
pub const DEFAULT_PUBLIC_RATE_LIMIT_MAX_REQUESTS: usize = 120;
pub const DEFAULT_PUBLIC_RATE_LIMIT_WINDOW_SECS: i64 = 60;
pub const DEFAULT_PUBLIC_RATE_LIMIT_MAX_BUCKETS: usize = 10_000;
pub const DEFAULT_TRUSTED_PROXY_COUNT: usize = 0;

/// IPv4 or IPv6 CIDR network used for matching trusted reverse proxies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IpCidr {
    addr: IpAddr,
    prefix_len: u8,
}

impl IpCidr {
    pub fn parse(raw: &str) -> Result<Self, String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err("empty CIDR entry".to_string());
        }

        if let Some((ip_part, prefix_part)) = trimmed.split_once('/') {
            let addr: IpAddr = ip_part
                .trim()
                .parse()
                .map_err(|_| format!("invalid IP address in CIDR: {trimmed}"))?;
            let max_prefix = match addr {
                IpAddr::V4(_) => 32,
                IpAddr::V6(_) => 128,
            };
            let prefix_len: u8 = prefix_part
                .trim()
                .parse()
                .map_err(|_| format!("invalid prefix length in CIDR: {trimmed}"))?;
            if prefix_len > max_prefix {
                return Err(format!(
                    "prefix length {prefix_len} out of range for {trimmed}"
                ));
            }
            Ok(Self { addr, prefix_len })
        } else {
            let addr: IpAddr = trimmed
                .parse()
                .map_err(|_| format!("invalid IP address: {trimmed}"))?;
            let prefix_len = match addr {
                IpAddr::V4(_) => 32,
                IpAddr::V6(_) => 128,
            };
            Ok(Self { addr, prefix_len })
        }
    }

    pub fn contains(&self, ip: IpAddr) -> bool {
        match (self.addr, ip) {
            (IpAddr::V4(net), IpAddr::V4(candidate)) => {
                if self.prefix_len == 0 {
                    return true;
                }
                let mask = u32::MAX << (32 - self.prefix_len);
                (u32::from(net) & mask) == (u32::from(candidate) & mask)
            }
            (IpAddr::V6(net), IpAddr::V6(candidate)) => {
                if self.prefix_len == 0 {
                    return true;
                }
                let mask = u128::MAX << (128 - self.prefix_len);
                (u128::from(net) & mask) == (u128::from(candidate) & mask)
            }
            _ => false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct HttpSecurityConfig {
    pub is_production: bool,
    pub cors_allowed_origins: Vec<String>,
    pub max_body_bytes: usize,
    pub request_timeout_secs: u64,
    pub public_rate_limit_max_requests: usize,
    pub public_rate_limit_window_secs: i64,
    pub public_rate_limit_max_buckets: usize,
    pub trusted_proxies: Vec<IpCidr>,
    pub trusted_proxy_count: usize,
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
            public_rate_limit_max_buckets: DEFAULT_PUBLIC_RATE_LIMIT_MAX_BUCKETS,
            trusted_proxies: Vec::new(),
            trusted_proxy_count: DEFAULT_TRUSTED_PROXY_COUNT,
        }
    }
}

impl HttpSecurityConfig {
    pub fn is_trusted_proxy(&self, ip: IpAddr) -> bool {
        self.trusted_proxies.iter().any(|cidr| cidr.contains(ip))
    }

    pub fn should_warn_empty_trusted_proxies(&self) -> bool {
        self.is_production && self.trusted_proxies.is_empty()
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
    max_buckets: usize,
    buckets: HashMap<String, RateBucket>,
}

impl PublicRateLimiter {
    pub fn new(max_requests: usize, window: Duration) -> Self {
        Self::with_max_buckets(max_requests, window, DEFAULT_PUBLIC_RATE_LIMIT_MAX_BUCKETS)
    }

    pub fn with_max_buckets(max_requests: usize, window: Duration, max_buckets: usize) -> Self {
        Self {
            max_requests,
            window,
            max_buckets: max_buckets.max(1),
            buckets: HashMap::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.buckets.len()
    }

    pub fn is_empty(&self) -> bool {
        self.buckets.is_empty()
    }

    pub fn evict_expired(&mut self, now: DateTime<Utc>) -> usize {
        let before = self.buckets.len();
        let window = self.window;
        self.buckets
            .retain(|_, bucket| now - bucket.window_start < window);
        before.saturating_sub(self.buckets.len())
    }

    pub fn check(&mut self, key: &str, now: DateTime<Utc>) -> Result<(), i64> {
        if let Some(entry) = self.buckets.get_mut(key) {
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
            return Ok(());
        }

        if self.buckets.len() >= self.max_buckets {
            self.evict_expired(now);
        }

        while self.buckets.len() >= self.max_buckets {
            let oldest_key = self
                .buckets
                .iter()
                .min_by_key(|(_, bucket)| bucket.window_start)
                .map(|(k, _)| k.clone());
            if let Some(k) = oldest_key {
                self.buckets.remove(&k);
            } else {
                break;
            }
        }

        self.buckets.insert(
            key.to_string(),
            RateBucket {
                window_start: now,
                count: 1,
            },
        );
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
        Err(_) => (
            StatusCode::GATEWAY_TIMEOUT,
            axum::Json(ErrorBody {
                error: "request timeout".to_string(),
            }),
        )
            .into_response(),
    }
}

fn is_rate_limited_public_path(path: &str) -> bool {
    path.starts_with("/api/public/v1/")
        || path.starts_with("/api/v1/portal/")
        || path == "/api/v1/webhooks/payments"
}

fn extract_forwarded_for_ips(headers: &axum::http::HeaderMap) -> Vec<IpAddr> {
    let mut ips = Vec::new();
    for val in headers.get_all("x-forwarded-for") {
        if let Ok(raw) = val.to_str() {
            for part in raw.split(',') {
                if let Ok(ip) = part.trim().parse::<IpAddr>() {
                    ips.push(ip);
                }
            }
        }
    }
    ips
}

pub fn extract_client_ip_from_parts(
    peer_ip: Option<IpAddr>,
    headers: &axum::http::HeaderMap,
    security: &HttpSecurityConfig,
) -> Option<IpAddr> {
    let peer = peer_ip?;

    if !security.is_trusted_proxy(peer) {
        return Some(peer);
    }

    let xff_ips = extract_forwarded_for_ips(headers);
    if !xff_ips.is_empty() {
        if security.trusted_proxy_count > 0 {
            let skip_from_right = security.trusted_proxy_count.saturating_sub(1);
            if xff_ips.len() > skip_from_right {
                return Some(xff_ips[xff_ips.len() - 1 - skip_from_right]);
            }
            return xff_ips.first().copied();
        }

        // No explicit hop count: walk from right and pick first non-trusted IP.
        for ip in xff_ips.iter().rev() {
            if !security.is_trusted_proxy(*ip) {
                return Some(*ip);
            }
        }
        return xff_ips.first().copied();
    }

    if let Some(real_ip) = headers
        .get("x-real-ip")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<IpAddr>().ok())
    {
        return Some(real_ip);
    }

    Some(peer)
}

pub fn extract_client_ip(req: &Request, security: &HttpSecurityConfig) -> Option<IpAddr> {
    let peer_ip = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ci| ci.0.ip());
    extract_client_ip_from_parts(peer_ip, req.headers(), security)
}

fn extract_rate_limit_key(req: &Request, security: &HttpSecurityConfig) -> String {
    // Unvalidated x-api-key headers are intentionally ignored here so arbitrary
    // keys cannot allocate new buckets or bypass IP-based rate limiting.
    match extract_client_ip(req, security) {
        Some(ip) => format!("ip:{ip}"),
        None => "ip:unknown".to_string(),
    }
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

    let key = extract_rate_limit_key(&req, &state.security);
    let now = Utc::now();
    let check_result = {
        let mut limiter = state
            .public_rate_limiter
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        limiter.check(&key, now)
    };

    if let Err(retry_after) = check_result {
        let mut resp = ApiError::TooManyRequests("rate limit exceeded".to_string()).into_response();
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

pub fn parse_trusted_proxies(raw: Option<String>) -> Result<Vec<IpCidr>, String> {
    let mut proxies = Vec::new();
    for entry in raw.unwrap_or_default().split(',') {
        let trimmed = entry.trim();
        if trimmed.is_empty() {
            continue;
        }
        proxies.push(IpCidr::parse(trimmed)?);
    }
    Ok(proxies)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;

    #[test]
    fn ip_cidr_parses_and_matches_ipv4_and_ipv6() {
        let v4 = IpCidr::parse("10.0.0.0/8").expect("valid v4 cidr");
        assert!(v4.contains("10.42.1.5".parse().expect("ip")));
        assert!(!v4.contains("192.168.1.1".parse().expect("ip")));
        assert!(!v4.contains("::1".parse().expect("ip")));

        let single = IpCidr::parse("127.0.0.1").expect("valid single ip");
        assert!(single.contains("127.0.0.1".parse().expect("ip")));
        assert!(!single.contains("127.0.0.2".parse().expect("ip")));

        let v6 = IpCidr::parse("fd00::/8").expect("valid v6 cidr");
        assert!(v6.contains("fd12::1".parse().expect("ip")));
        assert!(!v6.contains("2001:db8::1".parse().expect("ip")));

        assert!(IpCidr::parse("999.0.0.1/24").is_err());
        assert!(IpCidr::parse("10.0.0.0/33").is_err());
        assert!(IpCidr::parse("fd00::/129").is_err());
    }

    #[test]
    fn extract_client_ip_ignores_xff_from_untrusted_peer() {
        let security = HttpSecurityConfig {
            trusted_proxies: vec![IpCidr::parse("10.0.0.0/8").expect("cidr")],
            trusted_proxy_count: 1,
            ..Default::default()
        };

        let mut req = Request::builder()
            .uri("/api/public/v1/openapi.json")
            .header("x-forwarded-for", "198.51.100.99")
            .header("x-real-ip", "198.51.100.88")
            .body(Body::empty())
            .expect("req");
        req.extensions_mut().insert(ConnectInfo(
            "203.0.113.7:54321".parse::<SocketAddr>().expect("sa"),
        ));

        assert_eq!(
            extract_client_ip(&req, &security),
            Some("203.0.113.7".parse().expect("ip"))
        );
    }

    #[test]
    fn extract_client_ip_reads_xff_from_right_for_trusted_proxy() {
        let security = HttpSecurityConfig {
            trusted_proxies: vec![IpCidr::parse("10.0.0.0/8").expect("cidr")],
            trusted_proxy_count: 1,
            ..Default::default()
        };

        let mut req = Request::builder()
            .uri("/api/public/v1/openapi.json")
            .header("x-forwarded-for", "198.51.100.1, 203.0.113.42")
            .body(Body::empty())
            .expect("req");
        req.extensions_mut().insert(ConnectInfo(
            "10.0.0.5:12345".parse::<SocketAddr>().expect("sa"),
        ));

        assert_eq!(
            extract_client_ip(&req, &security),
            Some("203.0.113.42".parse().expect("ip"))
        );

        let multi_hop_security = HttpSecurityConfig {
            trusted_proxies: vec![IpCidr::parse("10.0.0.0/8").expect("cidr")],
            trusted_proxy_count: 2,
            ..Default::default()
        };
        let mut req2 = Request::builder()
            .uri("/api/public/v1/openapi.json")
            .header("x-forwarded-for", "198.51.100.1, 203.0.113.42, 10.0.0.2")
            .body(Body::empty())
            .expect("req");
        req2.extensions_mut().insert(ConnectInfo(
            "10.0.0.5:12345".parse::<SocketAddr>().expect("sa"),
        ));

        assert_eq!(
            extract_client_ip(&req2, &multi_hop_security),
            Some("203.0.113.42".parse().expect("ip"))
        );
    }

    #[test]
    fn extract_client_ip_walks_right_skipping_trusted_proxies_when_count_zero() {
        let security = HttpSecurityConfig {
            trusted_proxies: vec![IpCidr::parse("10.0.0.0/8").expect("cidr")],
            trusted_proxy_count: 0,
            ..Default::default()
        };

        let mut req = Request::builder()
            .uri("/api/public/v1/openapi.json")
            .header("x-forwarded-for", "198.51.100.1, 203.0.113.55, 10.0.0.9")
            .body(Body::empty())
            .expect("req");
        req.extensions_mut().insert(ConnectInfo(
            "10.0.0.5:12345".parse::<SocketAddr>().expect("sa"),
        ));

        assert_eq!(
            extract_client_ip(&req, &security),
            Some("203.0.113.55".parse().expect("ip"))
        );
    }

    #[test]
    fn rate_limiter_evicts_expired_buckets_and_enforces_max_buckets() {
        let mut limiter = PublicRateLimiter::with_max_buckets(2, Duration::seconds(60), 3);
        let t0 = Utc::now();

        assert!(limiter.check("ip:1", t0).is_ok());
        assert!(limiter.check("ip:2", t0 + Duration::seconds(10)).is_ok());
        assert!(limiter.check("ip:3", t0 + Duration::seconds(50)).is_ok());
        assert_eq!(limiter.len(), 3);

        // At t0 + 65s, ip:1 is expired; inserting ip:4 evicts ip:1 and stays at 3.
        assert!(limiter.check("ip:4", t0 + Duration::seconds(65)).is_ok());
        assert_eq!(limiter.len(), 3);
        assert_eq!(limiter.evict_expired(t0 + Duration::seconds(75)), 1);
        assert_eq!(limiter.len(), 2);

        // Even with many active non-expired keys, bucket count never exceeds max_buckets.
        let t_now = t0 + Duration::seconds(80);
        for i in 0..20 {
            assert!(limiter.check(&format!("ip:flood-{i}"), t_now).is_ok());
            assert!(limiter.len() <= 3);
        }
        assert_eq!(limiter.len(), 3);
    }
}
