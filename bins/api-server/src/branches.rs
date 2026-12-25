use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{delete, get, patch, post},
    Extension, Json, Router,
};
use serde::Deserialize;
use telcore_core::{AuthContext, BranchCode, TraceId};
use telcore_db::{
    audit::{AuditRepo, NewAuditLog},
    branches::{BranchRepo, CreateBranchInput, UpdateBranchInput},
    outbox::{NewOutboxEvent, OutboxRepo},
    DbError,
};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{error_response, map_db_error, rbac::require_permission, require_db, AppState};

pub(crate) fn router(state: &AppState) -> Router<AppState> {
    Router::new()
        .route(
            "/api/v1/branches",
            require_permission(post(create_branch_handler), state, "branch:write").merge(
                require_permission(get(list_branches_handler), state, "branch:read"),
            ),
        )
        .route(
            "/api/v1/branches/{id}",
            require_permission(get(get_branch_handler), state, "branch:read")
                .merge(require_permission(
                    patch(update_branch_handler),
                    state,
                    "branch:write",
                ))
                .merge(require_permission(
                    delete(delete_branch_handler),
                    state,
                    "branch:write",
                )),
        )
        .route(
            "/api/v1/branches/{id}/activate",
            require_permission(post(activate_branch_handler), state, "branch:write"),
        )
        .route(
            "/api/v1/branches/{id}/deactivate",
            require_permission(post(deactivate_branch_handler), state, "branch:write"),
        )
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateBranchRequest {
    pub code: String,
    pub name: String,
    pub region: Option<String>,
    pub address: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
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

#[utoipa::path(
    post,
    path = "/api/v1/branches",
    tag = "Branches",
    security(("BearerAuth" = [])),
    request_body = CreateBranchRequest,
    responses(
        (status = 201, description = "Branch created", body = telcore_db::branches::BranchRecord),
        (status = 400, description = "Invalid branch payload", body = crate::ErrorBody),
        (status = 401, description = "Unauthorized", body = crate::ErrorBody)
    )
)]
pub(crate) async fn create_branch_handler(
    State(state): State<AppState>,
    Extension(auth_ctx): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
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

    let mut tx = match pool.begin().await {
        Ok(tx) => tx,
        Err(err) => return map_db_error(DbError::Sqlx(err)),
    };

    let branch = match BranchRepo::create_in_tx(
        &mut tx,
        CreateBranchInput {
            code,
            name: payload.name,
            region: payload.region,
            address: payload.address,
        },
    )
    .await
    {
        Ok(b) => b,
        Err(err) => return map_db_error(err),
    };

    let after_json = serde_json::to_value(&branch).ok();
    if let Err(err) = AuditRepo::append_in_tx(
        &mut tx,
        NewAuditLog {
            actor_id: Some(auth_ctx.user_id),
            actor_username: Some(auth_ctx.username),
            branch_id: Some(branch.id),
            action: "branch.created".to_string(),
            resource_type: "branch".to_string(),
            resource_id: branch.id.to_string(),
            ip_address: None,
            request_id: trace_id.as_str().to_string(),
            before_payload: None,
            after_payload: after_json.clone(),
        },
    )
    .await
    {
        return map_db_error(err);
    }

    if let Some(payload_json) = after_json {
        if let Err(err) = OutboxRepo::enqueue_in_tx(
            &mut tx,
            NewOutboxEvent {
                aggregate_type: "branch".to_string(),
                aggregate_id: branch.id.to_string(),
                event_type: "branch.created".to_string(),
                subject: "telcore.platform.branch.created".to_string(),
                trace_id: trace_id.as_str().to_string(),
                payload: payload_json,
                max_attempts: 5,
            },
        )
        .await
        {
            return map_db_error(err);
        }
    }

    if let Err(err) = tx.commit().await {
        return map_db_error(DbError::Sqlx(err));
    }

    (StatusCode::CREATED, Json(branch)).into_response()
}

#[utoipa::path(
    get,
    path = "/api/v1/branches",
    tag = "Branches",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "List of branches visible to caller", body = Vec<telcore_db::branches::BranchRecord>),
        (status = 401, description = "Unauthorized", body = crate::ErrorBody)
    )
)]
pub(crate) async fn list_branches_handler(
    State(state): State<AppState>,
    auth_ctx: Option<Extension<AuthContext>>,
    Query(query): Query<ListBranchesQuery>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    match BranchRepo::list(pool, query.active).await {
        Ok(mut branches) => {
            if let Some(Extension(ctx)) = auth_ctx {
                if !ctx.all_branches {
                    branches.retain(|b| ctx.can_access_branch(b.id));
                }
            }
            (StatusCode::OK, Json(branches)).into_response()
        }
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/branches/{id}",
    tag = "Branches",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "Branch UUID")),
    responses(
        (status = 200, description = "Get branch detail", body = telcore_db::branches::BranchRecord)
    )
)]
pub(crate) async fn get_branch_handler(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Response {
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

#[utoipa::path(
    patch,
    path = "/api/v1/branches/{id}",
    tag = "Branches",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "id")),
    responses(
        (status = 200, description = "Update branch", body = serde_json::Value)
    )
)]
pub(crate) async fn update_branch_handler(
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

#[utoipa::path(
    post,
    path = "/api/v1/branches/{id}/activate",
    tag = "Branches",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "Branch UUID")),
    responses(
        (status = 200, description = "Activate branch", body = telcore_db::branches::BranchRecord)
    )
)]
pub(crate) async fn activate_branch_handler(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Response {
    set_branch_active_handler(state, id, true).await
}

#[utoipa::path(
    post,
    path = "/api/v1/branches/{id}/deactivate",
    tag = "Branches",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "Branch UUID")),
    responses(
        (status = 200, description = "Deactivate branch", body = telcore_db::branches::BranchRecord)
    )
)]
pub(crate) async fn deactivate_branch_handler(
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

#[utoipa::path(
    delete,
    path = "/api/v1/branches/{id}",
    tag = "Branches",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "id")),
    responses(
        (status = 200, description = "Delete branch", body = serde_json::Value)
    )
)]
pub(crate) async fn delete_branch_handler(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Response {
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
