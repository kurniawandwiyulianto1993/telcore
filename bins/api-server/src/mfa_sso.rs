use axum::{
    extract::{Extension, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use chrono::{Duration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use telcore_core::{
    generate_refresh_token, hash_refresh_token, requires_mandatory_2fa, AuthContext, OidcMatchType,
    OidcSigningAlg, TraceId,
};
use telcore_db::{
    audit::{AuditRepo, NewAuditLog},
    auth::AuthRepo,
    mfa_sso::{
        add_oidc_role_mapping, authenticate_oidc_user, confirm_totp_enrollment,
        create_oidc_provider, disable_totp_and_revoke_sessions, enroll_totp, list_oidc_providers,
        verify_user_totp_or_recovery, CreateOidcProviderInput, CreateOidcRoleMappingInput,
        MfaVerificationMethod,
    },
};
use uuid::Uuid;

use crate::{
    error_response, map_db_error, require_db, require_jwt, AppState, TokenResponse,
    REFRESH_TOKEN_TTL_DAYS,
};

#[derive(Debug, Deserialize)]
pub(crate) struct ConfirmTotpRequest {
    pub totp_code: String,
}

#[derive(Debug, Deserialize)]
pub(crate) struct VerifyMfaRequest {
    pub mfa_challenge_token: String,
    pub totp_code: Option<String>,
    pub recovery_code: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct DisableTotpRequest {
    pub totp_code: Option<String>,
    pub recovery_code: Option<String>,
    #[serde(default)]
    pub force: bool,
}

#[derive(Debug, Serialize)]
pub(crate) struct MfaChallengeResponse {
    pub mfa_required: bool,
    pub mfa_challenge_token: String,
    pub expires_in: i64,
}

#[derive(Debug, Deserialize)]
pub(crate) struct CreateOidcProviderRequest {
    pub provider_slug: String,
    pub display_name: String,
    pub issuer: String,
    pub client_id: String,
    pub hosted_domain: Option<String>,
    pub signing_alg: OidcSigningAlg,
    pub verification_key: String,
}

#[derive(Debug, Deserialize)]
pub(crate) struct CreateOidcMappingRequest {
    pub provider_slug: String,
    pub match_type: OidcMatchType,
    pub match_value: String,
    pub role_slug: String,
    pub branch_id: Option<Uuid>,
    #[serde(default)]
    pub all_branches: bool,
}

#[derive(Debug, Deserialize)]
pub(crate) struct OidcCallbackRequest {
    pub provider_slug: String,
    pub id_token: String,
}

#[utoipa::path(
    post,
    path = "/api/v1/auth/2fa/enroll",
    tag = "Auth",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "Enroll totp", body = serde_json::Value)
    )
)]
pub(crate) async fn enroll_totp_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    let email: String = match sqlx::query_scalar("SELECT email FROM users WHERE id = $1")
        .bind(auth.user_id)
        .fetch_optional(pool)
        .await
    {
        Ok(Some(e)) => e,
        Ok(None) => return error_response(StatusCode::NOT_FOUND, "user not found"),
        Err(err) => return map_db_error(err.into()),
    };

    match enroll_totp(pool, &state.master_key, auth.user_id, "Telcore", &email).await {
        Ok(enrollment) => {
            let _ = AuditRepo::append(
                pool,
                NewAuditLog {
                    actor_id: Some(auth.user_id),
                    actor_username: Some(auth.username.clone()),
                    branch_id: None,
                    action: "auth.2fa_enrolled".to_string(),
                    resource_type: "user_mfa_totp".to_string(),
                    resource_id: auth.user_id.to_string(),
                    ip_address: None,
                    request_id: trace_id.as_str().to_string(),
                    before_payload: None,
                    after_payload: Some(json!({
                        "recovery_codes_generated": enrollment.recovery_codes.len(),
                    })),
                },
            )
            .await;
            (StatusCode::CREATED, Json(enrollment)).into_response()
        }
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/auth/2fa/confirm",
    tag = "Auth",
    security(("BearerAuth" = [])),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Confirm totp", body = serde_json::Value)
    )
)]
pub(crate) async fn confirm_totp_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Json(payload): Json<ConfirmTotpRequest>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    let now = Utc::now();
    match confirm_totp_enrollment(
        pool,
        &state.master_key,
        auth.user_id,
        &payload.totp_code,
        now,
    )
    .await
    {
        Ok(true) => {
            let _ = AuditRepo::append(
                pool,
                NewAuditLog {
                    actor_id: Some(auth.user_id),
                    actor_username: Some(auth.username.clone()),
                    branch_id: None,
                    action: "auth.2fa_enabled".to_string(),
                    resource_type: "user_mfa_totp".to_string(),
                    resource_id: auth.user_id.to_string(),
                    ip_address: None,
                    request_id: trace_id.as_str().to_string(),
                    before_payload: None,
                    after_payload: Some(json!({ "totp_enabled": true })),
                },
            )
            .await;
            (StatusCode::OK, Json(json!({ "totp_enabled": true }))).into_response()
        }
        Ok(false) => error_response(StatusCode::UNAUTHORIZED, "invalid totp code"),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/auth/2fa/verify",
    tag = "Auth",
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Verify mfa", body = serde_json::Value)
    )
)]
pub(crate) async fn verify_mfa_handler(
    State(state): State<AppState>,
    Extension(trace_id): Extension<TraceId>,
    Json(payload): Json<VerifyMfaRequest>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let jwt = match require_jwt(&state) {
        Ok(j) => j,
        Err(resp) => return resp,
    };

    let user_id = match jwt.verify_mfa_challenge_token(&payload.mfa_challenge_token) {
        Ok(uid) => uid,
        Err(_) => {
            return error_response(
                StatusCode::UNAUTHORIZED,
                "invalid or expired mfa challenge token",
            )
        }
    };

    let now = Utc::now();
    let method = match verify_user_totp_or_recovery(
        pool,
        &state.master_key,
        user_id,
        payload.totp_code.as_deref(),
        payload.recovery_code.as_deref(),
        now,
    )
    .await
    {
        Ok(Some(m)) => m,
        Ok(None) => {
            let _ = AuditRepo::append(
                pool,
                NewAuditLog {
                    actor_id: Some(user_id),
                    actor_username: None,
                    branch_id: None,
                    action: "auth.2fa_verify_failed".to_string(),
                    resource_type: "user_mfa_totp".to_string(),
                    resource_id: user_id.to_string(),
                    ip_address: None,
                    request_id: trace_id.as_str().to_string(),
                    before_payload: None,
                    after_payload: Some(json!({ "reason": "invalid_code" })),
                },
            )
            .await;
            return error_response(StatusCode::UNAUTHORIZED, "invalid totp or recovery code");
        }
        Err(err) => return map_db_error(err),
    };

    let refresh_raw = generate_refresh_token();
    let refresh_hash = hash_refresh_token(&refresh_raw);
    let refresh_expires_at = now + Duration::days(REFRESH_TOKEN_TTL_DAYS);

    let session = match AuthRepo::create_session(
        pool,
        user_id,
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

    let auth_ctx = match AuthRepo::load_auth_context(pool, user_id, session.session_id).await {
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

    let method_label = match method {
        MfaVerificationMethod::Totp => "totp",
        MfaVerificationMethod::RecoveryCode => "recovery_code",
    };

    let _ = AuditRepo::append(
        pool,
        NewAuditLog {
            actor_id: Some(auth_ctx.user_id),
            actor_username: Some(auth_ctx.username.clone()),
            branch_id: None,
            action: "auth.2fa_verified".to_string(),
            resource_type: "auth_session".to_string(),
            resource_id: session.session_id.to_string(),
            ip_address: None,
            request_id: trace_id.as_str().to_string(),
            before_payload: None,
            after_payload: Some(json!({ "method": method_label })),
        },
    )
    .await;

    (
        StatusCode::OK,
        Json(TokenResponse {
            token_type: "Bearer".to_string(),
            access_token,
            refresh_token: refresh_raw.expose_secret().to_string(),
            expires_in: jwt.ttl_seconds(),
            mfa_enrollment_required: false,
        }),
    )
        .into_response()
}

#[utoipa::path(
    post,
    path = "/api/v1/auth/2fa/disable",
    tag = "Auth",
    security(("BearerAuth" = [])),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Disable totp", body = serde_json::Value)
    )
)]
pub(crate) async fn disable_totp_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Json(payload): Json<DisableTotpRequest>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    if requires_mandatory_2fa(&auth.roles) && !payload.force {
        return error_response(
            StatusCode::FORBIDDEN,
            "mandatory 2FA policy prohibits disabling 2FA for sensitive roles without explicit override",
        );
    }

    let now = Utc::now();
    match verify_user_totp_or_recovery(
        pool,
        &state.master_key,
        auth.user_id,
        payload.totp_code.as_deref(),
        payload.recovery_code.as_deref(),
        now,
    )
    .await
    {
        Ok(Some(_)) => {}
        Ok(None) => {
            return error_response(StatusCode::UNAUTHORIZED, "invalid totp or recovery code")
        }
        Err(err) => return map_db_error(err),
    }

    match disable_totp_and_revoke_sessions(pool, auth.user_id).await {
        Ok(revoked) => {
            let _ = AuditRepo::append(
                pool,
                NewAuditLog {
                    actor_id: Some(auth.user_id),
                    actor_username: Some(auth.username.clone()),
                    branch_id: None,
                    action: "auth.2fa_disabled".to_string(),
                    resource_type: "user_mfa_totp".to_string(),
                    resource_id: auth.user_id.to_string(),
                    ip_address: None,
                    request_id: trace_id.as_str().to_string(),
                    before_payload: None,
                    after_payload: Some(json!({
                        "totp_enabled": false,
                        "revoked_sessions": revoked,
                    })),
                },
            )
            .await;
            (
                StatusCode::OK,
                Json(json!({
                    "totp_enabled": false,
                    "revoked_sessions": revoked,
                })),
            )
                .into_response()
        }
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/auth/sso/providers",
    tag = "Auth",
    security(("BearerAuth" = [])),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Create oidc provider", body = serde_json::Value)
    )
)]
pub(crate) async fn create_oidc_provider_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Json(payload): Json<CreateOidcProviderRequest>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    match create_oidc_provider(
        pool,
        &state.master_key,
        CreateOidcProviderInput {
            provider_slug: payload.provider_slug,
            display_name: payload.display_name,
            issuer: payload.issuer,
            client_id: payload.client_id,
            hosted_domain: payload.hosted_domain,
            signing_alg: payload.signing_alg,
            verification_key: payload.verification_key,
        },
    )
    .await
    {
        Ok(provider) => {
            let _ = AuditRepo::append(
                pool,
                NewAuditLog {
                    actor_id: Some(auth.user_id),
                    actor_username: Some(auth.username.clone()),
                    branch_id: None,
                    action: "auth.sso_provider_created".to_string(),
                    resource_type: "oidc_provider".to_string(),
                    resource_id: provider.id.to_string(),
                    ip_address: None,
                    request_id: trace_id.as_str().to_string(),
                    before_payload: None,
                    after_payload: Some(json!({
                        "provider_slug": provider.provider_slug,
                        "issuer": provider.issuer,
                        "hosted_domain": provider.hosted_domain,
                    })),
                },
            )
            .await;
            (StatusCode::CREATED, Json(provider)).into_response()
        }
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/auth/sso/providers",
    tag = "Auth",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "List oidc providers", body = serde_json::Value)
    )
)]
pub(crate) async fn list_oidc_providers_handler(State(state): State<AppState>) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    match list_oidc_providers(pool).await {
        Ok(providers) => (StatusCode::OK, Json(providers)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/auth/sso/mappings",
    tag = "Auth",
    security(("BearerAuth" = [])),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Create oidc mapping", body = serde_json::Value)
    )
)]
pub(crate) async fn create_oidc_mapping_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Json(payload): Json<CreateOidcMappingRequest>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    match add_oidc_role_mapping(
        pool,
        CreateOidcRoleMappingInput {
            provider_slug: payload.provider_slug,
            match_type: payload.match_type,
            match_value: payload.match_value,
            role_slug: payload.role_slug,
            branch_id: payload.branch_id,
            all_branches: payload.all_branches,
        },
    )
    .await
    {
        Ok(mapping) => {
            let _ = AuditRepo::append(
                pool,
                NewAuditLog {
                    actor_id: Some(auth.user_id),
                    actor_username: Some(auth.username.clone()),
                    branch_id: mapping.branch_id,
                    action: "auth.sso_mapping_created".to_string(),
                    resource_type: "oidc_role_mapping".to_string(),
                    resource_id: mapping.id.to_string(),
                    ip_address: None,
                    request_id: trace_id.as_str().to_string(),
                    before_payload: None,
                    after_payload: Some(json!({
                        "match_type": mapping.match_type,
                        "match_value": mapping.match_value,
                        "role_slug": mapping.role_slug,
                        "branch_id": mapping.branch_id,
                        "all_branches": mapping.all_branches,
                    })),
                },
            )
            .await;
            (StatusCode::CREATED, Json(mapping)).into_response()
        }
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/auth/sso/oidc/callback",
    tag = "Auth",
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Oidc callback", body = serde_json::Value)
    )
)]
pub(crate) async fn oidc_callback_handler(
    State(state): State<AppState>,
    Extension(trace_id): Extension<TraceId>,
    Json(payload): Json<OidcCallbackRequest>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let jwt = match require_jwt(&state) {
        Ok(j) => j,
        Err(resp) => return resp,
    };

    let now = Utc::now();
    let outcome = match authenticate_oidc_user(
        pool,
        &state.master_key,
        &payload.provider_slug,
        &payload.id_token,
        now,
    )
    .await
    {
        Ok(o) => o,
        Err(err) => return map_db_error(err),
    };

    if outcome.totp_enabled {
        let challenge_token = match jwt.issue_mfa_challenge_token(outcome.user_id, now) {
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
                actor_id: Some(outcome.user_id),
                actor_username: Some(outcome.username.clone()),
                branch_id: outcome.branch_ids.first().copied(),
                action: "auth.sso_login_mfa_challenge".to_string(),
                resource_type: "oidc_identity".to_string(),
                resource_id: outcome.user_id.to_string(),
                ip_address: None,
                request_id: trace_id.as_str().to_string(),
                before_payload: None,
                after_payload: Some(json!({
                    "provider_slug": outcome.provider_slug,
                    "roles": outcome.role_slugs,
                    "branch_ids": outcome.branch_ids,
                })),
            },
        )
        .await;
        return (
            StatusCode::OK,
            Json(MfaChallengeResponse {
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
        outcome.user_id,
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

    let auth_ctx =
        match AuthRepo::load_auth_context(pool, outcome.user_id, session.session_id).await {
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

    let _ = AuditRepo::append(
        pool,
        NewAuditLog {
            actor_id: Some(auth_ctx.user_id),
            actor_username: Some(auth_ctx.username.clone()),
            branch_id: outcome.branch_ids.first().copied(),
            action: "auth.sso_login".to_string(),
            resource_type: "auth_session".to_string(),
            resource_id: session.session_id.to_string(),
            ip_address: None,
            request_id: trace_id.as_str().to_string(),
            before_payload: None,
            after_payload: Some(json!({
                "provider_slug": outcome.provider_slug,
                "roles": outcome.role_slugs,
                "branch_ids": outcome.branch_ids,
                "all_branches": outcome.all_branches,
                "mfa_enrollment_required": mfa_enrollment_required,
            })),
        },
    )
    .await;

    (
        StatusCode::OK,
        Json(TokenResponse {
            token_type: "Bearer".to_string(),
            access_token,
            refresh_token: refresh_raw.expose_secret().to_string(),
            expires_in: jwt.ttl_seconds(),
            mfa_enrollment_required,
        }),
    )
        .into_response()
}

pub(crate) fn public_router() -> axum::Router<AppState> {
    use axum::routing::post;
    axum::Router::new()
        .route("/api/v1/auth/2fa/verify", post(verify_mfa_handler))
        .route(
            "/api/v1/auth/sso/oidc/callback",
            post(oidc_callback_handler),
        )
}

pub(crate) fn protected_router(state: &AppState) -> axum::Router<AppState> {
    use crate::rbac::require_permission;
    use axum::routing::{get, post};
    axum::Router::new()
        .route("/api/v1/auth/2fa/enroll", post(enroll_totp_handler))
        .route("/api/v1/auth/2fa/confirm", post(confirm_totp_handler))
        .route("/api/v1/auth/2fa/disable", post(disable_totp_handler))
        .route(
            "/api/v1/auth/sso/providers",
            require_permission(get(list_oidc_providers_handler), state, "auth:sso_manage").merge(
                require_permission(post(create_oidc_provider_handler), state, "auth:sso_manage"),
            ),
        )
        .route(
            "/api/v1/auth/sso/mappings",
            require_permission(post(create_oidc_mapping_handler), state, "auth:sso_manage"),
        )
}
