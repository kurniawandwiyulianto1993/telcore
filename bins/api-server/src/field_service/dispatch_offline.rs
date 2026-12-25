use axum::{
    extract::{Extension, Query},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::json;
use telcore_core::AuthContext;
use telcore_db::field_service::dispatch_offline::{
    recommend_auto_dispatch, sync_offline_work_order_submission, upsert_technician_profile,
    OfflineWoSyncItemInput, UpsertTechnicianProfileInput,
};
use uuid::Uuid;

use crate::{ApiError, AppState, Db};

#[derive(Debug, Deserialize)]
pub(crate) struct UpsertTechnicianProfilePayload {
    pub user_id: Uuid,
    pub latitude: f64,
    pub longitude: f64,
    pub skills: Vec<String>,
    #[serde(default = "default_true")]
    pub is_available: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Deserialize)]
pub(crate) struct AutoDispatchQuery {
    pub lat: f64,
    pub lon: f64,
    #[serde(default)]
    pub skill: String,
}

#[derive(Debug, Deserialize)]

pub(crate) struct OfflineSyncBatchPayload {
    pub items: Vec<OfflineSyncItemPayload>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct OfflineSyncItemPayload {
    pub client_sync_id: String,
    pub work_order_id: Uuid,
    pub notes: String,
    #[serde(default)]
    pub photos: Vec<serde_json::Value>,
}

#[utoipa::path(
    post,
    path = "/api/v1/ops/technicians/profile",
    tag = "Operations",
    security(("BearerAuth" = [])),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Upsert technician profile", body = serde_json::Value)
    )
)]
pub(crate) async fn upsert_technician_profile_handler(
    Db(pool): Db,
    Json(payload): Json<UpsertTechnicianProfilePayload>,
) -> Result<Response, ApiError> {
    match upsert_technician_profile(
        &pool,
        UpsertTechnicianProfileInput {
            user_id: payload.user_id,
            latitude: payload.latitude,
            longitude: payload.longitude,
            skills: payload.skills,
            is_available: payload.is_available,
        },
    )
    .await
    {
        Ok(()) => Ok((
            StatusCode::OK,
            Json(json!({ "user_id": payload.user_id, "updated": true })),
        )
            .into_response()),
        Err(err) => Err(err.into()),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/ops/auto-dispatch",
    tag = "Operations",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "Recommend auto dispatch", body = serde_json::Value)
    )
)]
pub(crate) async fn recommend_auto_dispatch_handler(
    Db(pool): Db,
    Query(query): Query<AutoDispatchQuery>,
) -> Result<Response, ApiError> {
    match recommend_auto_dispatch(&pool, query.lat, query.lon, &query.skill).await {
        Ok(recs) => Ok((StatusCode::OK, Json(recs)).into_response()),
        Err(err) => Err(err.into()),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/ops/offline-sync",
    tag = "Operations",
    security(("BearerAuth" = [])),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Offline wo sync", body = serde_json::Value)
    )
)]
pub(crate) async fn offline_wo_sync_handler(
    Db(pool): Db,
    Extension(auth): Extension<AuthContext>,
    Json(payload): Json<OfflineSyncBatchPayload>,
) -> Result<Response, ApiError> {
    let mut outcomes = Vec::with_capacity(payload.items.len());
    for item in payload.items {
        match sync_offline_work_order_submission(
            &pool,
            OfflineWoSyncItemInput {
                client_sync_id: item.client_sync_id,
                work_order_id: item.work_order_id,
                technician_id: Some(auth.user_id),
                notes: item.notes,
                photos: item.photos,
            },
        )
        .await
        {
            Ok(out) => outcomes.push(out),
            Err(err) => return Err(err.into()),
        }
    }
    Ok((StatusCode::OK, Json(json!({ "synced": outcomes }))).into_response())
}

pub(crate) fn router(state: &AppState) -> axum::Router<AppState> {
    use crate::rbac::require_permission;
    use axum::routing::{get, post};
    axum::Router::new()
        .route(
            "/api/v1/ops/technicians/profile",
            require_permission(post(upsert_technician_profile_handler), state, "ops:write"),
        )
        .route(
            "/api/v1/ops/auto-dispatch",
            require_permission(get(recommend_auto_dispatch_handler), state, "ops:read"),
        )
        .route(
            "/api/v1/ops/offline-sync",
            require_permission(post(offline_wo_sync_handler), state, "ops:write"),
        )
}
