use axum::{
    extract::{MatchedPath, Request, State},
    http::header,
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::MethodRouter,
};
use telcore_core::{AuthContext, AuthzError, TraceId};
use telcore_db::{
    platform::audit::{AuditRepo, NewAuditLog},
    platform::auth::AuthRepo,
};
use uuid::Uuid;

use crate::{error::ApiError, AppState};

#[derive(Clone)]
struct PermissionGuard {
    state: AppState,
    permission: &'static str,
}

fn extract_bearer_token(req: &Request) -> Option<&str> {
    let header_val = req.headers().get(header::AUTHORIZATION)?.to_str().ok()?;
    header_val
        .strip_prefix("Bearer ")
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn extract_target_branch_id(matched_path: &str, uri_path: &str) -> Option<Uuid> {
    if !matched_path.starts_with("/api/v1/branches/{id}") {
        return None;
    }
    let rest = uri_path.strip_prefix("/api/v1/branches/")?;
    let id_segment = rest.split('/').next()?;
    Uuid::parse_str(id_segment).ok()
}

/// Fail-closed authentication middleware applied to all protected sub-routers.
/// Verifies JWT signature, active session status, and injects `AuthContext`.
pub(crate) async fn authenticate_middleware(
    State(state): State<AppState>,
    mut req: Request,
    next: Next,
) -> Response {
    // Fail-closed: protected routes require an active JWT service.
    let Some(jwt) = state.jwt.as_ref() else {
        return ApiError::ServiceUnavailable("auth service not configured".to_string())
            .into_response();
    };

    let Some(pool) = state.db.as_ref() else {
        return ApiError::ServiceUnavailable("database not configured".to_string()).into_response();
    };

    let Some(token) = extract_bearer_token(&req) else {
        return ApiError::Unauthorized("missing bearer token".to_string()).into_response();
    };

    let claims = match jwt.verify_access_token(token) {
        Ok(c) => c,
        Err(_) => {
            return ApiError::Unauthorized("invalid or expired token".to_string()).into_response();
        }
    };

    match AuthRepo::is_session_active(pool, claims.sid).await {
        Ok(true) => {}
        Ok(false) => {
            return ApiError::Unauthorized("session has been revoked".to_string()).into_response();
        }
        Err(err) => return ApiError::from(err).into_response(),
    }

    req.extensions_mut().insert(claims.into_auth_context());
    next.run(req).await
}

async fn require_permission_middleware(
    State(guard): State<PermissionGuard>,
    req: Request,
    next: Next,
) -> Response {
    let Some(auth_ctx) = req.extensions().get::<AuthContext>().cloned() else {
        return ApiError::Unauthorized("missing authentication context".to_string())
            .into_response();
    };

    let Some(pool) = guard.state.db.as_ref() else {
        return ApiError::ServiceUnavailable("database not configured".to_string()).into_response();
    };

    let matched_path = req
        .extensions()
        .get::<MatchedPath>()
        .map(|mp| mp.as_str().to_string())
        .unwrap_or_else(|| req.uri().path().to_string());

    let target_branch = extract_target_branch_id(&matched_path, req.uri().path());

    if let Err(authz_err) = auth_ctx.authorize(guard.permission, target_branch) {
        let (action, msg) = match authz_err {
            AuthzError::MissingPermission(_) => {
                ("rbac.permission_denied", "insufficient permissions")
            }
            AuthzError::BranchScopeDenied(_) => {
                ("rbac.branch_scope_denied", "branch access denied")
            }
        };
        let trace_id = req
            .extensions()
            .get::<TraceId>()
            .map(|t| t.as_str().to_string())
            .unwrap_or_else(|| TraceId::default().as_str().to_string());
        let _ = AuditRepo::append(
            pool,
            NewAuditLog {
                actor_id: Some(auth_ctx.user_id),
                actor_username: Some(auth_ctx.username.clone()),
                branch_id: target_branch,
                action: action.to_string(),
                resource_type: "http_route".to_string(),
                resource_id: format!("{} {}", req.method(), matched_path),
                ip_address: None,
                request_id: trace_id,
                before_payload: None,
                after_payload: Some(serde_json::json!({
                    "required_permission": guard.permission,
                    "uri": req.uri().path(),
                })),
            },
        )
        .await;
        return ApiError::Forbidden(msg.to_string()).into_response();
    }

    next.run(req).await
}

/// Attaches a co-located fail-closed RBAC permission check to a `MethodRouter`.
pub(crate) fn require_permission(
    router: MethodRouter<AppState>,
    state: &AppState,
    permission: &'static str,
) -> MethodRouter<AppState> {
    router.route_layer(middleware::from_fn_with_state(
        PermissionGuard {
            state: state.clone(),
            permission,
        },
        require_permission_middleware,
    ))
}
