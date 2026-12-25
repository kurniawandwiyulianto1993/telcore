use axum::{
    body::Bytes,
    extract::{ConnectInfo, Path, Query, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Extension, Json, Router,
};
use chrono::{Duration, Utc};
use serde::{Deserialize, Serialize};
use std::net::SocketAddr;
use telcore_core::{
    generate_refresh_token, hash_refresh_token, requires_mandatory_2fa, verify_password,
    AuthContext, SecretString, TraceId, LOGIN_IP_MAX_FAILURES, LOGIN_PAIR_MAX_FAILURES,
    LOGIN_RATE_LIMIT_WINDOW_SECS,
};
use telcore_db::{
    audit::{AuditLogFilter, AuditRepo, NewAuditLog},
    auth::{AuthRepo, RefreshRotationOutcome},
    outbox::OutboxRepo,
};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    error_response, map_db_error, mfa_sso, rbac::require_permission, require_db, require_jwt,
    AppState, REFRESH_TOKEN_TTL_DAYS,
};

pub(crate) fn public_router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/auth/login", post(login_handler))
        .route("/api/v1/auth/refresh", post(refresh_handler))
}

pub(crate) fn protected_router(state: &AppState) -> Router<AppState> {
    Router::new()
        .route("/api/v1/auth/me", get(me_handler))
        .route("/api/v1/auth/logout", post(logout_handler))
        .route(
            "/api/v1/auth/users/{id}/force-logout",
            require_permission(post(force_logout_handler), state, "session:revoke"),
        )
        .route(
            "/api/v1/audit-logs",
            require_permission(get(list_audit_logs_handler), state, "audit:read"),
        )
        .route(
            "/api/v1/admin/outbox/dlq",
            require_permission(get(list_outbox_dlq_handler), state, "outbox:read"),
        )
        .route(
            "/api/v1/admin/outbox/dlq/{id}/requeue",
            require_permission(post(requeue_outbox_dlq_handler), state, "outbox:requeue"),
        )
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct LoginRequest {
    pub identifier: String,
    pub password: String,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct TokenResponse {
    pub token_type: String,
    pub access_token: String,
    pub refresh_token: String,
    pub expires_in: i64,
    #[serde(default)]
    pub mfa_enrollment_required: bool,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct RefreshRequest {
    pub refresh_token: String,
}

pub const REFRESH_TOKEN_COOKIE_NAME: &str = "telcore_refresh_token";

fn build_refresh_cookie(value: &str, max_age_secs: i64, is_production: bool) -> String {
    let secure = if is_production { "; Secure" } else { "" };
    format!(
        "{REFRESH_TOKEN_COOKIE_NAME}={value}; HttpOnly; SameSite=Strict; Path=/api/v1/auth; Max-Age={max_age_secs}{secure}"
    )
}

fn build_clear_refresh_cookie(is_production: bool) -> String {
    build_refresh_cookie("", 0, is_production)
}

fn attach_set_cookie(resp: &mut Response, cookie: String) {
    if let Ok(val) = HeaderValue::from_str(&cookie) {
        resp.headers_mut().append(header::SET_COOKIE, val);
    }
}

fn extract_refresh_cookie(headers: &HeaderMap) -> Option<String> {
    for raw in headers.get_all(header::COOKIE).iter() {
        let Ok(cookie_header) = raw.to_str() else {
            continue;
        };
        for pair in cookie_header.split(';') {
            let trimmed = pair.trim();
            if let Some(val) = trimmed.strip_prefix(&format!("{REFRESH_TOKEN_COOKIE_NAME}=")) {
                if !val.is_empty() {
                    return Some(val.to_string());
                }
            }
        }
    }
    None
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct ForceLogoutResponse {
    revoked_sessions: u64,
}

async fn record_failed_login(
    pool: &sqlx::PgPool,
    identifier: &str,
    client_ip: &str,
    pair_key: &str,
    ip_key: &str,
    now: chrono::DateTime<Utc>,
    trace_id: &TraceId,
) {
    if let Ok(pair_status) = AuthRepo::record_login_failure(
        pool,
        pair_key,
        "pair",
        LOGIN_PAIR_MAX_FAILURES,
        LOGIN_RATE_LIMIT_WINDOW_SECS,
        now,
    )
    .await
    {
        if let Some(locked_until) = pair_status.locked_until {
            let _ = AuditRepo::append(
                pool,
                NewAuditLog {
                    actor_id: None,
                    actor_username: Some(identifier.to_string()),
                    branch_id: None,
                    action: "auth.login_lockout".to_string(),
                    resource_type: "login_rate_limit".to_string(),
                    resource_id: "pair".to_string(),
                    ip_address: Some(client_ip.to_string()),
                    request_id: trace_id.as_str().to_string(),
                    before_payload: None,
                    after_payload: Some(serde_json::json!({
                        "scope": "pair",
                        "identifier": identifier,
                        "failure_count": pair_status.failure_count,
                        "locked_until": locked_until,
                    })),
                },
            )
            .await;
        }
    }

    if let Ok(ip_status) = AuthRepo::record_login_failure(
        pool,
        ip_key,
        "ip",
        LOGIN_IP_MAX_FAILURES,
        LOGIN_RATE_LIMIT_WINDOW_SECS,
        now,
    )
    .await
    {
        if let Some(locked_until) = ip_status.locked_until {
            let _ = AuditRepo::append(
                pool,
                NewAuditLog {
                    actor_id: None,
                    actor_username: None,
                    branch_id: None,
                    action: "auth.login_lockout".to_string(),
                    resource_type: "login_rate_limit".to_string(),
                    resource_id: "ip".to_string(),
                    ip_address: Some(client_ip.to_string()),
                    request_id: trace_id.as_str().to_string(),
                    before_payload: None,
                    after_payload: Some(serde_json::json!({
                        "scope": "ip",
                        "failure_count": ip_status.failure_count,
                        "locked_until": locked_until,
                    })),
                },
            )
            .await;
        }
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/auth/login",
    tag = "Auth",
    request_body = LoginRequest,
    responses(
        (status = 200, description = "Authenticated token pair", body = TokenResponse),
        (status = 401, description = "Invalid credentials", body = crate::ErrorBody),
        (status = 429, description = "Rate limit exceeded", body = crate::ErrorBody)
    )
)]
pub(crate) async fn login_handler(
    State(state): State<AppState>,
    Extension(trace_id): Extension<TraceId>,
    headers: HeaderMap,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    Json(payload): Json<LoginRequest>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let jwt = match require_jwt(&state) {
        Ok(j) => j,
        Err(resp) => return resp,
    };

    let normalized_identifier = payload.identifier.trim().to_ascii_lowercase();
    let client_ip = crate::security::extract_client_ip_from_parts(
        peer.map(|Extension(ci)| ci.0.ip()),
        &headers,
        &state.security,
    )
    .map(|ip| ip.to_string())
    .unwrap_or_else(|| "unknown".to_string());
    let pair_key = format!("pair:{normalized_identifier}@{client_ip}");
    let ip_key = format!("ip:{client_ip}");
    let now = Utc::now();

    for key in [&pair_key, &ip_key] {
        match AuthRepo::check_login_rate_limit(pool, key, now).await {
            Ok(Some(retry_after_seconds)) => {
                let mut resp = error_response(
                    StatusCode::TOO_MANY_REQUESTS,
                    "too many failed login attempts; try again later",
                );
                if let Ok(val) = HeaderValue::from_str(&retry_after_seconds.to_string()) {
                    resp.headers_mut().insert(header::RETRY_AFTER, val);
                }
                return resp;
            }
            Ok(None) => {}
            Err(err) => return map_db_error(err),
        }
    }

    let password_secret = match SecretString::new(payload.password) {
        Ok(s) => s,
        Err(_) => {
            record_failed_login(
                pool,
                &normalized_identifier,
                &client_ip,
                &pair_key,
                &ip_key,
                now,
                &trace_id,
            )
            .await;
            return error_response(StatusCode::UNAUTHORIZED, "invalid credentials");
        }
    };

    let user = match AuthRepo::find_by_identifier(pool, &payload.identifier).await {
        Ok(Some(u)) if u.is_active => u,
        Ok(_) => {
            record_failed_login(
                pool,
                &normalized_identifier,
                &client_ip,
                &pair_key,
                &ip_key,
                now,
                &trace_id,
            )
            .await;
            return error_response(StatusCode::UNAUTHORIZED, "invalid credentials");
        }
        Err(err) => return map_db_error(err),
    };

    let verified = verify_password(&password_secret, &user.password_hash).unwrap_or(false);
    if !verified {
        record_failed_login(
            pool,
            &normalized_identifier,
            &client_ip,
            &pair_key,
            &ip_key,
            now,
            &trace_id,
        )
        .await;
        return error_response(StatusCode::UNAUTHORIZED, "invalid credentials");
    }

    // Only clear the (identifier, IP) pair bucket on success so a valid login
    // cannot reset an attacker's per-IP spray counter.
    let _ = AuthRepo::clear_login_rate_limit(pool, &pair_key).await;

    let totp_enabled = match telcore_db::mfa_sso::is_totp_enabled(pool, user.id).await {
        Ok(v) => v,
        Err(err) => return map_db_error(err),
    };
    if totp_enabled {
        let challenge_token = match jwt.issue_mfa_challenge_token(user.id, now) {
            Ok(t) => t,
            Err(_) => {
                return error_response(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "failed to issue mfa challenge token",
                )
            }
        };
        let _ = AuditRepo::append(
            pool,
            NewAuditLog {
                actor_id: Some(user.id),
                actor_username: Some(user.username.clone()),
                branch_id: None,
                action: "auth.login_mfa_challenge".to_string(),
                resource_type: "user_mfa_totp".to_string(),
                resource_id: user.id.to_string(),
                ip_address: None,
                request_id: trace_id.as_str().to_string(),
                before_payload: None,
                after_payload: Some(serde_json::json!({ "mfa_required": true })),
            },
        )
        .await;
        return (
            StatusCode::OK,
            Json(mfa_sso::MfaChallengeResponse {
                mfa_required: true,
                mfa_challenge_token: challenge_token,
                expires_in: 300,
            }),
        )
            .into_response();
    }

    let refresh_raw = generate_refresh_token();
    let refresh_hash = hash_refresh_token(&refresh_raw);
    let refresh_expires_at = now + Duration::days(REFRESH_TOKEN_TTL_DAYS);

    let session = match AuthRepo::create_session(
        pool,
        user.id,
        &refresh_hash,
        refresh_expires_at,
        None,
        None,
    )
    .await
    {
        Ok(s) => s,
        Err(err) => return map_db_error(err),
    };

    let auth_ctx = match AuthRepo::load_auth_context(pool, user.id, session.session_id).await {
        Ok(Some(ctx)) => ctx,
        Ok(None) => return error_response(StatusCode::UNAUTHORIZED, "account inactive"),
        Err(err) => return map_db_error(err),
    };

    let access_token = match jwt.issue_access_token(&auth_ctx, now) {
        Ok(t) => t,
        Err(_) => {
            return error_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                "failed to issue access token",
            )
        }
    };

    let mfa_enrollment_required = requires_mandatory_2fa(&auth_ctx.roles);
    let mut resp = (
        StatusCode::OK,
        Json(TokenResponse {
            token_type: "Bearer".to_string(),
            access_token,
            refresh_token: refresh_raw.expose_secret().to_string(),
            expires_in: jwt.ttl_seconds(),
            mfa_enrollment_required,
        }),
    )
        .into_response();
    attach_set_cookie(
        &mut resp,
        build_refresh_cookie(
            refresh_raw.expose_secret(),
            REFRESH_TOKEN_TTL_DAYS * 86_400,
            state.security.is_production,
        ),
    );
    resp
}

#[utoipa::path(
    post,
    path = "/api/v1/auth/refresh",
    tag = "Auth",
    request_body = RefreshRequest,
    responses(
        (status = 200, description = "Rotated token pair", body = TokenResponse),
        (status = 401, description = "Invalid or reused refresh token", body = crate::ErrorBody)
    )
)]
pub(crate) async fn refresh_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let jwt = match require_jwt(&state) {
        Ok(j) => j,
        Err(resp) => return resp,
    };

    let raw_refresh = match extract_refresh_cookie(&headers) {
        Some(cookie_token) => cookie_token,
        None => {
            if body.is_empty() {
                return error_response(StatusCode::UNAUTHORIZED, "missing refresh token");
            }
            match serde_json::from_slice::<RefreshRequest>(&body) {
                Ok(payload) => payload.refresh_token,
                Err(_) => return error_response(StatusCode::UNAUTHORIZED, "invalid refresh token"),
            }
        }
    };

    let old_secret = match SecretString::new(raw_refresh) {
        Ok(s) => s,
        Err(_) => return error_response(StatusCode::UNAUTHORIZED, "invalid refresh token"),
    };

    let now = Utc::now();
    let old_hash = hash_refresh_token(&old_secret);
    let new_raw = generate_refresh_token();
    let new_hash = hash_refresh_token(&new_raw);
    let new_expires_at = now + Duration::days(REFRESH_TOKEN_TTL_DAYS);

    match AuthRepo::rotate_refresh_token(pool, &old_hash, &new_hash, new_expires_at).await {
        Ok(RefreshRotationOutcome::Rotated {
            session_id,
            user_id,
            ..
        }) => {
            let auth_ctx = match AuthRepo::load_auth_context(pool, user_id, session_id).await {
                Ok(Some(ctx)) => ctx,
                Ok(None) => return error_response(StatusCode::UNAUTHORIZED, "account inactive"),
                Err(err) => return map_db_error(err),
            };
            let access_token = match jwt.issue_access_token(&auth_ctx, now) {
                Ok(t) => t,
                Err(_) => {
                    return error_response(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "failed to issue access token",
                    )
                }
            };
            let mut resp = (
                StatusCode::OK,
                Json(TokenResponse {
                    token_type: "Bearer".to_string(),
                    access_token,
                    refresh_token: new_raw.expose_secret().to_string(),
                    expires_in: jwt.ttl_seconds(),
                    mfa_enrollment_required: false,
                }),
            )
                .into_response();
            attach_set_cookie(
                &mut resp,
                build_refresh_cookie(
                    new_raw.expose_secret(),
                    REFRESH_TOKEN_TTL_DAYS * 86_400,
                    state.security.is_production,
                ),
            );
            resp
        }
        Ok(RefreshRotationOutcome::TokenReuseDetected { family_id, user_id }) => {
            tracing::warn!(
                %family_id,
                %user_id,
                "refresh token reuse detected; revoked entire session chain"
            );
            let mut resp = error_response(
                StatusCode::UNAUTHORIZED,
                "refresh token reuse detected; session revoked",
            );
            attach_set_cookie(
                &mut resp,
                build_clear_refresh_cookie(state.security.is_production),
            );
            resp
        }
        Ok(RefreshRotationOutcome::InvalidOrExpired) => {
            let mut resp =
                error_response(StatusCode::UNAUTHORIZED, "invalid or expired refresh token");
            attach_set_cookie(
                &mut resp,
                build_clear_refresh_cookie(state.security.is_production),
            );
            resp
        }
        Err(err) => map_db_error(err),
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct AuthProfileResponse {
    pub user_id: Uuid,
    pub username: String,
    pub roles: Vec<String>,
    pub permissions: Vec<String>,
    pub branch_ids: Vec<Uuid>,
    pub all_branches: bool,
}

#[utoipa::path(
    get,
    path = "/api/v1/auth/me",
    tag = "Auth",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "Authenticated user profile with RBAC permissions and branch scope", body = AuthProfileResponse),
        (status = 401, description = "Unauthorized", body = crate::ErrorBody)
    )
)]
pub(crate) async fn me_handler(Extension(auth): Extension<AuthContext>) -> impl IntoResponse {
    let profile = AuthProfileResponse {
        user_id: auth.user_id,
        username: auth.username,
        roles: auth.roles,
        permissions: auth.permissions.into_iter().collect(),
        branch_ids: auth.branch_ids,
        all_branches: auth.all_branches,
    };
    (StatusCode::OK, Json(profile))
}

#[utoipa::path(
    post,
    path = "/api/v1/auth/logout",
    tag = "Auth",
    security(("BearerAuth" = [])),
    responses(
        (status = 204, description = "Session revoked"),
        (status = 401, description = "Unauthorized", body = crate::ErrorBody)
    )
)]
pub(crate) async fn logout_handler(
    State(state): State<AppState>,
    Extension(auth_ctx): Extension<AuthContext>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    match AuthRepo::revoke_session(pool, auth_ctx.session_id, "user_logout").await {
        Ok(_) => {
            let mut resp = StatusCode::NO_CONTENT.into_response();
            attach_set_cookie(
                &mut resp,
                build_clear_refresh_cookie(state.security.is_production),
            );
            resp
        }
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/auth/users/{id}/force-logout",
    tag = "Auth",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "id")),
    responses(
        (status = 200, description = "Force logout", body = serde_json::Value)
    )
)]
pub(crate) async fn force_logout_handler(
    State(state): State<AppState>,
    Extension(auth_ctx): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Path(user_id): Path<Uuid>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    match AuthRepo::force_logout_user(pool, user_id, "admin_force_logout").await {
        Ok(revoked_sessions) => {
            let _ = AuditRepo::append(
                pool,
                NewAuditLog {
                    actor_id: Some(auth_ctx.user_id),
                    actor_username: Some(auth_ctx.username),
                    branch_id: None,
                    action: "auth.force_logout".to_string(),
                    resource_type: "user_session".to_string(),
                    resource_id: user_id.to_string(),
                    ip_address: None,
                    request_id: trace_id.as_str().to_string(),
                    before_payload: None,
                    after_payload: Some(serde_json::json!({
                        "target_user_id": user_id,
                        "revoked_sessions": revoked_sessions,
                    })),
                },
            )
            .await;

            (
                StatusCode::OK,
                Json(ForceLogoutResponse { revoked_sessions }),
            )
                .into_response()
        }
        Err(err) => map_db_error(err),
    }
}

#[derive(Debug, Deserialize)]
pub struct AuditLogQuery {
    pub request_id: Option<String>,
    pub resource_type: Option<String>,
    pub limit: Option<i64>,
}

#[utoipa::path(
    get,
    path = "/api/v1/audit-logs",
    tag = "Auth",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "List security & compliance audit logs", body = Vec<telcore_db::audit::AuditLogRecord>)
    )
)]
pub(crate) async fn list_audit_logs_handler(
    State(state): State<AppState>,
    Extension(auth_ctx): Extension<AuthContext>,
    Query(query): Query<AuditLogQuery>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    match AuditRepo::list(
        pool,
        AuditLogFilter {
            request_id: query.request_id,
            resource_type: query.resource_type,
            branch_id: None,
            limit: query.limit.unwrap_or(50),
        },
    )
    .await
    {
        Ok(mut rows) => {
            if !auth_ctx.all_branches {
                rows.retain(|row| {
                    row.branch_id
                        .map(|bid| auth_ctx.can_access_branch(bid))
                        .unwrap_or(false)
                });
            }
            (StatusCode::OK, Json(rows)).into_response()
        }
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/admin/outbox/dlq",
    tag = "Auth",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "List dead-letter outbox events", body = Vec<telcore_db::outbox::OutboxEventRecord>)
    )
)]
pub(crate) async fn list_outbox_dlq_handler(State(state): State<AppState>) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    match OutboxRepo::list_dlq(pool, 100).await {
        Ok(rows) => (StatusCode::OK, Json(rows)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/admin/outbox/dlq/{id}/requeue",
    tag = "Auth",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "Outbox event UUID")),
    responses(
        (status = 200, description = "Requeue dead-letter outbox event", body = serde_json::Value)
    )
)]
pub(crate) async fn requeue_outbox_dlq_handler(
    State(state): State<AppState>,
    Extension(auth_ctx): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Path(id): Path<Uuid>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    match OutboxRepo::requeue_dlq(pool, id).await {
        Ok(Some(event)) => {
            let _ = AuditRepo::append(
                pool,
                NewAuditLog {
                    actor_id: Some(auth_ctx.user_id),
                    actor_username: Some(auth_ctx.username),
                    branch_id: None,
                    action: "outbox.dlq_requeued".to_string(),
                    resource_type: "outbox_event".to_string(),
                    resource_id: event.id.to_string(),
                    ip_address: None,
                    request_id: trace_id.as_str().to_string(),
                    before_payload: Some(serde_json::json!({"status": "dlq"})),
                    after_payload: Some(serde_json::json!({"status": event.status})),
                },
            )
            .await;

            (StatusCode::OK, Json(event)).into_response()
        }
        Ok(None) => error_response(StatusCode::NOT_FOUND, "dlq event not found"),
        Err(err) => map_db_error(err),
    }
}
