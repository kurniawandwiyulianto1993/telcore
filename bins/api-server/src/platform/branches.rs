use axum::{
    extract::{Path, Query},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{delete, get, patch, post},
    Extension, Json, Router,
};
use serde::Deserialize;
use telcore_core::{AuthContext, BranchCode, TraceId};
use telcore_db::{
    platform::audit::{AuditRepo, NewAuditLog},
    platform::branches::{BranchRepo, CreateBranchInput, UpdateBranchInput},
    platform::outbox::{NewOutboxEvent, OutboxRepo},
    DbError,
};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{rbac::require_permission, ApiError, AppState, Db};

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
        (status = 201, description = "Branch created", body = telcore_db::platform::branches::BranchRecord),
        (status = 400, description = "Invalid branch payload", body = crate::ErrorBody),
        (status = 401, description = "Unauthorized", body = crate::ErrorBody)
    )
)]
pub(crate) async fn create_branch_handler(
    Db(pool): Db,
    Extension(auth_ctx): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Json(payload): Json<CreateBranchRequest>,
) -> Result<Response, ApiError> {
    let code = match BranchCode::parse(&payload.code) {
        Ok(c) => c,
        Err(err) => return Err(ApiError::BadRequest(err.to_string())),
    };

    let mut tx = match pool.begin().await {
        Ok(tx) => tx,
        Err(err) => return Err(DbError::Sqlx(err).into()),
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
        Err(err) => return Err(err.into()),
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
        return Err(err.into());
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
            return Err(err.into());
        }
    }

    if let Err(err) = tx.commit().await {
        return Err(DbError::Sqlx(err).into());
    }

    Ok((StatusCode::CREATED, Json(branch)).into_response())
}

#[utoipa::path(
    get,
    path = "/api/v1/branches",
    tag = "Branches",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "List of branches visible to caller", body = Vec<telcore_db::platform::branches::BranchRecord>),
        (status = 401, description = "Unauthorized", body = crate::ErrorBody)
    )
)]
pub(crate) async fn list_branches_handler(
    Db(pool): Db,
    auth_ctx: Option<Extension<AuthContext>>,
    Query(query): Query<ListBranchesQuery>,
) -> Result<Response, ApiError> {
    match BranchRepo::list(&pool, query.active).await {
        Ok(mut branches) => {
            if let Some(Extension(ctx)) = auth_ctx {
                if !ctx.all_branches {
                    branches.retain(|b| ctx.can_access_branch(b.id));
                }
            }
            Ok((StatusCode::OK, Json(branches)).into_response())
        }
        Err(err) => Err(err.into()),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/branches/{id}",
    tag = "Branches",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "Branch UUID")),
    responses(
        (status = 200, description = "Get branch detail", body = telcore_db::platform::branches::BranchRecord)
    )
)]
pub(crate) async fn get_branch_handler(
    Db(pool): Db,
    Path(id): Path<Uuid>,
) -> Result<Response, ApiError> {
    match BranchRepo::get_by_id(&pool, id).await {
        Ok(Some(branch)) => Ok((StatusCode::OK, Json(branch)).into_response()),
        Ok(None) => Err(ApiError::NotFound(("branch not found").to_string())),
        Err(err) => Err(err.into()),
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
    Db(pool): Db,
    Path(id): Path<Uuid>,
    Json(payload): Json<UpdateBranchRequest>,
) -> Result<Response, ApiError> {
    let code = match payload.code {
        Some(raw) => match BranchCode::parse(&raw) {
            Ok(c) => Some(c),
            Err(err) => return Err(ApiError::BadRequest(err.to_string())),
        },
        None => None,
    };

    match BranchRepo::update(
        &pool,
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
        Ok(Some(branch)) => Ok((StatusCode::OK, Json(branch)).into_response()),
        Ok(None) => Err(ApiError::NotFound(("branch not found").to_string())),
        Err(err) => Err(err.into()),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/branches/{id}/activate",
    tag = "Branches",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "Branch UUID")),
    responses(
        (status = 200, description = "Activate branch", body = telcore_db::platform::branches::BranchRecord)
    )
)]
pub(crate) async fn activate_branch_handler(
    Db(pool): Db,
    Path(id): Path<Uuid>,
) -> Result<Response, ApiError> {
    set_branch_active_handler(pool, id, true).await
}

#[utoipa::path(
    post,
    path = "/api/v1/branches/{id}/deactivate",
    tag = "Branches",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "Branch UUID")),
    responses(
        (status = 200, description = "Deactivate branch", body = telcore_db::platform::branches::BranchRecord)
    )
)]
pub(crate) async fn deactivate_branch_handler(
    Db(pool): Db,
    Path(id): Path<Uuid>,
) -> Result<Response, ApiError> {
    set_branch_active_handler(pool, id, false).await
}

async fn set_branch_active_handler(
    pool: sqlx::PgPool,
    id: Uuid,
    is_active: bool,
) -> Result<Response, ApiError> {
    match BranchRepo::set_active(&pool, id, is_active).await {
        Ok(Some(branch)) => Ok((StatusCode::OK, Json(branch)).into_response()),
        Ok(None) => Err(ApiError::NotFound(("branch not found").to_string())),
        Err(err) => Err(err.into()),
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
    Db(pool): Db,
    Path(id): Path<Uuid>,
) -> Result<Response, ApiError> {
    match BranchRepo::delete(&pool, id).await {
        Ok(true) => Ok(StatusCode::NO_CONTENT.into_response()),
        Ok(false) => Err(ApiError::NotFound(("branch not found").to_string())),
        Err(err) => Err(err.into()),
    }
}
