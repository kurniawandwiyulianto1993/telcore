use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use telcore_core::AccessMethod;
use telcore_db::radius::{
    get_username_quota_usage, list_active_radacct_sessions, list_subscription_radius_accounts,
    sync_subscription_to_radius, upsert_subscription_radius_account, UpsertRadiusAccountInput,
};
use uuid::Uuid;

use crate::{error_response, map_db_error, require_db, AppState};

#[derive(Debug, Deserialize)]
pub(crate) struct CreateRadiusAccountRequest {
    pub subscription_id: Uuid,
    pub username: String,
    pub access_method: AccessMethod,
    pub password_secret_id: Option<Uuid>,
    pub password_plaintext: Option<String>,
    pub isolation_group: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct SyncRadiusRequest {
    pub password_plaintext: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct SessionsQuery {
    pub username: Option<String>,
}

#[utoipa::path(
    get,
    path = "/api/v1/radius/accounts",
    tag = "RADIUS",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "List radius accounts", body = serde_json::Value)
    )
)]
pub(crate) async fn list_radius_accounts_handler(State(state): State<AppState>) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match list_subscription_radius_accounts(pool).await {
        Ok(items) => (StatusCode::OK, Json(items)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/radius/accounts",
    tag = "RADIUS",
    security(("BearerAuth" = [])),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Upsert radius account", body = serde_json::Value)
    )
)]
pub(crate) async fn upsert_radius_account_handler(
    State(state): State<AppState>,
    Json(body): Json<CreateRadiusAccountRequest>,
) -> Response {
    let erp_pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let account = match upsert_subscription_radius_account(
        erp_pool,
        UpsertRadiusAccountInput {
            subscription_id: body.subscription_id,
            username: body.username,
            access_method: body.access_method,
            password_secret_id: body.password_secret_id,
            isolation_group: body.isolation_group,
        },
    )
    .await
    {
        Ok(acc) => acc,
        Err(err) => return map_db_error(err),
    };

    if let Some(ref radius_pools) = state.radius_db {
        if let Err(err) = sync_subscription_to_radius(
            erp_pool,
            &radius_pools.write,
            account.subscription_id,
            body.password_plaintext.as_deref(),
        )
        .await
        {
            return map_db_error(err);
        }
    }

    (StatusCode::CREATED, Json(account)).into_response()
}

#[utoipa::path(
    post,
    path = "/api/v1/radius/accounts/{subscription_id}/sync",
    tag = "RADIUS",
    security(("BearerAuth" = [])),
    params(("subscription_id" = String, Path, description = "subscription id")),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Sync radius account", body = serde_json::Value)
    )
)]
pub(crate) async fn sync_radius_account_handler(
    State(state): State<AppState>,
    Path(subscription_id): Path<Uuid>,
    Json(body): Json<SyncRadiusRequest>,
) -> Response {
    let erp_pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let Some(ref radius_pools) = state.radius_db else {
        return error_response(
            StatusCode::SERVICE_UNAVAILABLE,
            "isolated RADIUS database not configured",
        );
    };

    match sync_subscription_to_radius(
        erp_pool,
        &radius_pools.write,
        subscription_id,
        body.password_plaintext.as_deref(),
    )
    .await
    {
        Ok(plan) => (StatusCode::OK, Json(plan)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/radius/sessions",
    tag = "RADIUS",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "List radius sessions", body = serde_json::Value)
    )
)]
pub(crate) async fn list_radius_sessions_handler(
    State(state): State<AppState>,
    Query(query): Query<SessionsQuery>,
) -> Response {
    let Some(ref radius_pools) = state.radius_db else {
        return error_response(
            StatusCode::SERVICE_UNAVAILABLE,
            "isolated RADIUS database not configured",
        );
    };
    match list_active_radacct_sessions(&radius_pools.read, query.username.as_deref()).await {
        Ok(items) => (StatusCode::OK, Json(items)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/radius/usage/{username}",
    tag = "RADIUS",
    security(("BearerAuth" = [])),
    params(("username" = String, Path, description = "username")),
    responses(
        (status = 200, description = "Get radius usage", body = serde_json::Value)
    )
)]
pub(crate) async fn get_radius_usage_handler(
    State(state): State<AppState>,
    Path(username): Path<String>,
) -> Response {
    let Some(ref radius_pools) = state.radius_db else {
        return error_response(
            StatusCode::SERVICE_UNAVAILABLE,
            "isolated RADIUS database not configured",
        );
    };
    match get_username_quota_usage(&radius_pools.read, &username).await {
        Ok(summary) => (StatusCode::OK, Json(summary)).into_response(),
        Err(err) => map_db_error(err),
    }
}

pub(crate) fn router(state: &AppState) -> axum::Router<AppState> {
    use crate::rbac::require_permission;
    use axum::routing::{get, post};
    axum::Router::new()
        .route(
            "/api/v1/radius/accounts",
            require_permission(get(list_radius_accounts_handler), state, "radius:read").merge(
                require_permission(post(upsert_radius_account_handler), state, "radius:write"),
            ),
        )
        .route(
            "/api/v1/radius/accounts/{subscription_id}/sync",
            require_permission(post(sync_radius_account_handler), state, "radius:write"),
        )
        .route(
            "/api/v1/radius/sessions",
            require_permission(get(list_radius_sessions_handler), state, "radius:read"),
        )
        .route(
            "/api/v1/radius/usage/{username}",
            require_permission(get(get_radius_usage_handler), state, "radius:read"),
        )
}
