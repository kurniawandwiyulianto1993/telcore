use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use telcore_db::provisioning::{
    enqueue_provisioning_job, list_nas_coa_configs, list_provisioning_jobs,
    manual_retry_provisioning_job, upsert_nas_coa_config, EnqueueProvisioningJobInput,
    UpsertNasCoaConfigInput,
};
use uuid::Uuid;

use crate::{map_db_error, require_db, AppState};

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
pub(crate) async fn list_nas_coa_configs_handler(State(state): State<AppState>) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match list_nas_coa_configs(pool).await {
        Ok(items) => (StatusCode::OK, Json(items)).into_response(),
        Err(err) => map_db_error(err),
    }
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
    State(state): State<AppState>,
    Json(body): Json<UpsertNasCoaConfigInput>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match upsert_nas_coa_config(pool, body).await {
        Ok(item) => (StatusCode::CREATED, Json(item)).into_response(),
        Err(err) => map_db_error(err),
    }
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
    State(state): State<AppState>,
    Query(query): Query<ProvisioningJobsQuery>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match list_provisioning_jobs(pool, query.status.as_deref()).await {
        Ok(items) => (StatusCode::OK, Json(items)).into_response(),
        Err(err) => map_db_error(err),
    }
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
    State(state): State<AppState>,
    Json(body): Json<EnqueueProvisioningJobInput>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match enqueue_provisioning_job(pool, body).await {
        Ok(item) => (StatusCode::CREATED, Json(item)).into_response(),
        Err(err) => map_db_error(err),
    }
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
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match manual_retry_provisioning_job(pool, id).await {
        Ok(item) => (StatusCode::OK, Json(item)).into_response(),
        Err(err) => map_db_error(err),
    }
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
