use axum::{
    extract::{Extension, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::json;
use telcore_core::{AuthContext, TraceId};
use telcore_db::{
    audit::{AuditRepo, NewAuditLog},
    ops_advanced::{
        create_carrier_service, create_kb_article, get_csat_nps_analytics, recommend_auto_dispatch,
        submit_csat_nps_survey, suggest_kb_for_ticket, sync_offline_work_order_submission,
        upsert_technician_profile, CreateCarrierServiceInput, CreateKbArticleInput,
        OfflineWoSyncItemInput, SubmitCsatNpsInput, UpsertTechnicianProfileInput,
    },
};
use uuid::Uuid;

use crate::{map_db_error, require_db, AppState};

#[derive(Debug, Deserialize)]
pub(crate) struct CreateCarrierServicePayload {
    pub subscription_id: Uuid,
    pub service_type: String,
    pub asn: Option<u32>,
    pub bgp_peer_ip: Option<String>,
    pub vlan_id: Option<i32>,
    pub svlan_id: Option<i32>,
    pub bandwidth_mbps: i32,
    pub circuit_id: String,
    pub dc_facility: Option<String>,
    pub patch_panel_ref: Option<String>,
    pub loa_reference: Option<String>,
}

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
pub(crate) struct CreateKbArticlePayload {
    pub slug: String,
    pub title: String,
    pub category: String,
    pub body_markdown: String,
    #[serde(default)]
    pub tags: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct SuggestKbQuery {
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub q: String,
    pub limit: Option<usize>,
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

#[derive(Debug, Deserialize)]
pub(crate) struct SubmitCsatNpsPayload {
    pub ticket_id: Uuid,
    pub technician_id: Option<Uuid>,
    pub customer_id: Uuid,
    pub channel: String,
    pub csat_score: i32,
    pub nps_score: i32,
    #[serde(default)]
    pub feedback: String,
}

#[derive(Debug, Deserialize)]
pub(crate) struct CsatAnalyticsQuery {
    pub technician_id: Option<Uuid>,
}

#[utoipa::path(
    post,
    path = "/api/v1/ops/carrier-services",
    tag = "Operations",
    security(("BearerAuth" = [])),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Create carrier service", body = serde_json::Value)
    )
)]
pub(crate) async fn create_carrier_service_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Json(payload): Json<CreateCarrierServicePayload>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match create_carrier_service(
        pool,
        CreateCarrierServiceInput {
            subscription_id: payload.subscription_id,
            service_type: payload.service_type,
            asn: payload.asn,
            bgp_peer_ip: payload.bgp_peer_ip,
            vlan_id: payload.vlan_id,
            svlan_id: payload.svlan_id,
            bandwidth_mbps: payload.bandwidth_mbps,
            circuit_id: payload.circuit_id,
            dc_facility: payload.dc_facility,
            patch_panel_ref: payload.patch_panel_ref,
            loa_reference: payload.loa_reference,
        },
    )
    .await
    {
        Ok(rec) => {
            let _ = AuditRepo::append(
                pool,
                NewAuditLog {
                    actor_id: Some(auth.user_id),
                    actor_username: Some(auth.username),
                    branch_id: None,
                    action: "ops.carrier_service_created".into(),
                    resource_type: "carrier_service".into(),
                    resource_id: rec.id.to_string(),
                    ip_address: None,
                    request_id: trace_id.as_str().to_string(),
                    before_payload: None,
                    after_payload: Some(json!({
                        "circuit_id": rec.circuit_id,
                        "service_type": rec.service_type,
                        "asn": rec.asn,
                    })),
                },
            )
            .await;
            (StatusCode::CREATED, Json(rec)).into_response()
        }
        Err(err) => map_db_error(err),
    }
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
    State(state): State<AppState>,
    Json(payload): Json<UpsertTechnicianProfilePayload>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match upsert_technician_profile(
        pool,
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
        Ok(()) => (
            StatusCode::OK,
            Json(json!({ "user_id": payload.user_id, "updated": true })),
        )
            .into_response(),
        Err(err) => map_db_error(err),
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
    State(state): State<AppState>,
    Query(query): Query<AutoDispatchQuery>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match recommend_auto_dispatch(pool, query.lat, query.lon, &query.skill).await {
        Ok(recs) => (StatusCode::OK, Json(recs)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/ops/kb/articles",
    tag = "Operations",
    security(("BearerAuth" = [])),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Create kb article", body = serde_json::Value)
    )
)]
pub(crate) async fn create_kb_article_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Json(payload): Json<CreateKbArticlePayload>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match create_kb_article(
        pool,
        CreateKbArticleInput {
            slug: payload.slug,
            title: payload.title,
            category: payload.category,
            body_markdown: payload.body_markdown,
            tags: payload.tags,
            created_by: Some(auth.user_id),
        },
    )
    .await
    {
        Ok(rec) => (StatusCode::CREATED, Json(rec)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/ops/kb/suggest",
    tag = "Operations",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "Suggest kb", body = serde_json::Value)
    )
)]
pub(crate) async fn suggest_kb_handler(
    State(state): State<AppState>,
    Query(query): Query<SuggestKbQuery>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match suggest_kb_for_ticket(pool, &query.category, &query.q, query.limit.unwrap_or(5)).await {
        Ok(items) => (StatusCode::OK, Json(items)).into_response(),
        Err(err) => map_db_error(err),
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
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Json(payload): Json<OfflineSyncBatchPayload>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let mut outcomes = Vec::with_capacity(payload.items.len());
    for item in payload.items {
        match sync_offline_work_order_submission(
            pool,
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
            Err(err) => return map_db_error(err),
        }
    }
    (StatusCode::OK, Json(json!({ "synced": outcomes }))).into_response()
}

#[utoipa::path(
    post,
    path = "/api/v1/ops/csat-nps",
    tag = "Operations",
    security(("BearerAuth" = [])),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Submit csat nps", body = serde_json::Value)
    )
)]
pub(crate) async fn submit_csat_nps_handler(
    State(state): State<AppState>,
    Json(payload): Json<SubmitCsatNpsPayload>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match submit_csat_nps_survey(
        pool,
        SubmitCsatNpsInput {
            ticket_id: payload.ticket_id,
            technician_id: payload.technician_id,
            customer_id: payload.customer_id,
            channel: payload.channel,
            csat_score: payload.csat_score,
            nps_score: payload.nps_score,
            feedback: payload.feedback,
        },
    )
    .await
    {
        Ok(rec) => (StatusCode::CREATED, Json(rec)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/ops/csat-nps/analytics",
    tag = "Operations",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "Csat nps analytics", body = serde_json::Value)
    )
)]
pub(crate) async fn csat_nps_analytics_handler(
    State(state): State<AppState>,
    Query(query): Query<CsatAnalyticsQuery>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match get_csat_nps_analytics(pool, query.technician_id).await {
        Ok(analytics) => (StatusCode::OK, Json(analytics)).into_response(),
        Err(err) => map_db_error(err),
    }
}

pub(crate) fn router(state: &AppState) -> axum::Router<AppState> {
    use crate::rbac::require_permission;
    use axum::routing::{get, post};
    axum::Router::new()
        .route(
            "/api/v1/ops/carrier-services",
            require_permission(post(create_carrier_service_handler), state, "ops:write"),
        )
        .route(
            "/api/v1/ops/technicians/profile",
            require_permission(post(upsert_technician_profile_handler), state, "ops:write"),
        )
        .route(
            "/api/v1/ops/auto-dispatch",
            require_permission(get(recommend_auto_dispatch_handler), state, "ops:read"),
        )
        .route(
            "/api/v1/ops/kb/articles",
            require_permission(post(create_kb_article_handler), state, "ops:write"),
        )
        .route(
            "/api/v1/ops/kb/suggest",
            require_permission(get(suggest_kb_handler), state, "ops:read"),
        )
        .route(
            "/api/v1/ops/offline-sync",
            require_permission(post(offline_wo_sync_handler), state, "ops:write"),
        )
        .route(
            "/api/v1/ops/csat-nps",
            require_permission(post(submit_csat_nps_handler), state, "ops:write"),
        )
        .route(
            "/api/v1/ops/csat-nps/analytics",
            require_permission(get(csat_nps_analytics_handler), state, "ops:read"),
        )
}
