use axum::{
    extract::{Path, Query},
    http::StatusCode,
    response::IntoResponse,
    Json,
};
use serde::Deserialize;
use telcore_db::oss::provisioning::{
    enqueue_provisioning_job, list_nas_coa_configs, list_provisioning_jobs,
    manual_retry_provisioning_job, upsert_nas_coa_config, EnqueueProvisioningJobInput,
    UpsertNasCoaConfigInput,
};
use uuid::Uuid;

use crate::{ApiError, AppState, Db};

#[derive(Debug, Deserialize)]
pub(crate) struct ProvisioningJobsQuery {
    pub status: Option<String>,
}

#[utoipa::path(
    get,
    path = "/api/v1/network/nas-coa-configs",
    tag = "Network & IPAM",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "List nas coa configs", body = serde_json::Value)
    )
)]
pub(crate) async fn list_nas_coa_configs_handler(
    Db(pool): Db,
) -> Result<impl IntoResponse, ApiError> {
    let items = list_nas_coa_configs(&pool).await?;
    Ok((StatusCode::OK, Json(items)))
}

#[utoipa::path(
    post,
    path = "/api/v1/network/nas-coa-configs",
    tag = "Network & IPAM",
    security(("BearerAuth" = [])),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Upsert nas coa config", body = serde_json::Value)
    )
)]
pub(crate) async fn upsert_nas_coa_config_handler(
    Db(pool): Db,
    Json(body): Json<UpsertNasCoaConfigInput>,
) -> Result<impl IntoResponse, ApiError> {
    let item = upsert_nas_coa_config(&pool, body).await?;
    Ok((StatusCode::CREATED, Json(item)))
}

#[utoipa::path(
    get,
    path = "/api/v1/network/provisioning-jobs",
    tag = "Network & IPAM",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "List RADIUS/NAS provisioning jobs", body = Vec<crate::openapi_schemas::ProvisioningJobSchema>)
    )
)]
pub(crate) async fn list_provisioning_jobs_handler(
    Db(pool): Db,
    Query(query): Query<ProvisioningJobsQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let items = list_provisioning_jobs(&pool, query.status.as_deref()).await?;
    Ok((StatusCode::OK, Json(items)))
}

#[utoipa::path(
    post,
    path = "/api/v1/network/provisioning-jobs",
    tag = "Network & IPAM",
    security(("BearerAuth" = [])),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Enqueue provisioning job", body = serde_json::Value)
    )
)]
pub(crate) async fn enqueue_provisioning_job_handler(
    Db(pool): Db,
    Json(body): Json<EnqueueProvisioningJobInput>,
) -> Result<impl IntoResponse, ApiError> {
    let item = enqueue_provisioning_job(&pool, body).await?;
    Ok((StatusCode::CREATED, Json(item)))
}

#[utoipa::path(
    post,
    path = "/api/v1/network/provisioning-jobs/{id}/retry",
    tag = "Network & IPAM",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "Provisioning job UUID")),
    responses(
        (status = 200, description = "Retry failed provisioning job", body = serde_json::Value)
    )
)]
pub(crate) async fn manual_retry_provisioning_job_handler(
    Db(pool): Db,
    Path(id): Path<Uuid>,
) -> Result<impl IntoResponse, ApiError> {
    let item = manual_retry_provisioning_job(&pool, id).await?;
    Ok((StatusCode::OK, Json(item)))
}

pub(crate) fn router(state: &AppState) -> axum::Router<AppState> {
    use crate::rbac::require_permission;
    use axum::routing::{get, post};
    axum::Router::new()
        .route(
            "/api/v1/network/nas-coa-configs",
            require_permission(get(list_nas_coa_configs_handler), state, "network:read").merge(
                require_permission(
                    post(upsert_nas_coa_config_handler),
                    state,
                    "network:coa_execute",
                ),
            ),
        )
        .route(
            "/api/v1/network/provisioning-jobs",
            require_permission(get(list_provisioning_jobs_handler), state, "network:read").merge(
                require_permission(
                    post(enqueue_provisioning_job_handler),
                    state,
                    "network:coa_execute",
                ),
            ),
        )
        .route(
            "/api/v1/network/provisioning-jobs/{id}/retry",
            require_permission(
                post(manual_retry_provisioning_job_handler),
                state,
                "network:coa_execute",
            ),
        )
}
