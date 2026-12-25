use axum::{
    extract::{Extension, Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use chrono::Utc;
use rust_decimal::Decimal;
use serde::Deserialize;
use serde_json::json;
use telcore_core::{AuthContext, TraceId};
use telcore_db::{
    audit::{AuditRepo, NewAuditLog},
    olt::{
        discover_unconfigured_onts, execute_olt_auto_provision, get_subscription_diagnostics,
        list_olt_provisioning_logs, list_unconfigured_onts, record_ont_optical_telemetry,
        record_service_traffic_sample, ExecuteOltProvisionInput,
    },
};
use uuid::Uuid;

use crate::{error_response, map_db_error, require_db, AppState};

#[derive(utoipa::ToSchema, Debug, Deserialize)]
pub(crate) struct DiscoverUnconfiguredOntsRequest {
    pub olt_device_id: Uuid,
    pub raw_olt_output: String,
}

#[derive(Debug, Deserialize)]
pub(crate) struct ListUnconfiguredOntsQuery {
    pub olt_device_id: Option<Uuid>,
    pub only_discovered: Option<bool>,
}

#[derive(utoipa::ToSchema, Debug, Deserialize)]
pub(crate) struct AutoProvisionOntRequest {
    pub olt_device_id: Uuid,
    pub subscription_id: Uuid,
    pub work_order_id: Option<Uuid>,
    pub pon_slot: i16,
    pub pon_port: i16,
    pub onu_id: u16,
    pub onu_serial: String,
    pub vlan_id: u16,
    pub tcont_id: u16,
    pub gem_port_id: u16,
    pub line_profile: String,
    pub service_profile: String,
    pub description: String,
    pub initial_optical_raw: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct ListProvisioningLogsQuery {
    pub subscription_id: Option<Uuid>,
    pub work_order_id: Option<Uuid>,
}

#[derive(utoipa::ToSchema, Debug, Deserialize)]
pub(crate) struct RecordOpticalTelemetryRequest {
    pub olt_device_id: Uuid,
    pub onu_serial: String,
    pub raw_output: String,
}

#[derive(utoipa::ToSchema, Debug, Deserialize)]
pub(crate) struct RecordTrafficSampleRequest {
    pub rx_mbps: Decimal,
    pub tx_mbps: Decimal,
}

#[utoipa::path(
    post,
    path = "/api/v1/olt/unconfigured-onts/discover",
    tag = "OLT & Diagnostics",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "Discover unconfigured ONTs", body = serde_json::Value)
    )
)]
pub(crate) async fn discover_unconfigured_onts_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Json(payload): Json<DiscoverUnconfiguredOntsRequest>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    match discover_unconfigured_onts(
        pool,
        payload.olt_device_id,
        &payload.raw_olt_output,
        Utc::now(),
    )
    .await
    {
        Ok(list) => {
            let _ = AuditRepo::append(
                pool,
                NewAuditLog {
                    actor_id: Some(auth.user_id),
                    actor_username: Some(auth.username.clone()),
                    branch_id: None,
                    action: "olt.unconfigured_discovered".to_string(),
                    resource_type: "network_device".to_string(),
                    resource_id: payload.olt_device_id.to_string(),
                    ip_address: None,
                    request_id: trace_id.as_str().to_string(),
                    before_payload: None,
                    after_payload: Some(json!({ "discovered_count": list.len() })),
                },
            )
            .await;
            (StatusCode::OK, Json(list)).into_response()
        }
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/olt/unconfigured-onts",
    tag = "OLT & Diagnostics",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "List unconfigured ONTs", body = serde_json::Value)
    )
)]
pub(crate) async fn list_unconfigured_onts_handler(
    State(state): State<AppState>,
    Query(params): Query<ListUnconfiguredOntsQuery>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    match list_unconfigured_onts(
        pool,
        params.olt_device_id,
        params.only_discovered.unwrap_or(true),
    )
    .await
    {
        Ok(list) => (StatusCode::OK, Json(list)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/olt/auto-provision",
    tag = "OLT & Diagnostics",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "Auto-provision ONT on OLT", body = serde_json::Value)
    )
)]
pub(crate) async fn auto_provision_ont_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Json(payload): Json<AutoProvisionOntRequest>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    match execute_olt_auto_provision(
        pool,
        ExecuteOltProvisionInput {
            olt_device_id: payload.olt_device_id,
            subscription_id: payload.subscription_id,
            work_order_id: payload.work_order_id,
            pon_slot: payload.pon_slot,
            pon_port: payload.pon_port,
            onu_id: payload.onu_id,
            onu_serial: payload.onu_serial,
            vlan_id: payload.vlan_id,
            tcont_id: payload.tcont_id,
            gem_port_id: payload.gem_port_id,
            line_profile: payload.line_profile,
            service_profile: payload.service_profile,
            description: payload.description,
            executed_by: Some(auth.user_id),
            initial_optical_raw: payload.initial_optical_raw,
        },
        Utc::now(),
    )
    .await
    {
        Ok(log) => {
            let _ = AuditRepo::append(
                pool,
                NewAuditLog {
                    actor_id: Some(auth.user_id),
                    actor_username: Some(auth.username.clone()),
                    branch_id: None,
                    action: "olt.ont_auto_provisioned".to_string(),
                    resource_type: "olt_provisioning_log".to_string(),
                    resource_id: log.id.to_string(),
                    ip_address: None,
                    request_id: trace_id.as_str().to_string(),
                    before_payload: None,
                    after_payload: Some(json!({
                        "olt_device_id": log.olt_device_id,
                        "subscription_id": log.subscription_id,
                        "work_order_id": log.work_order_id,
                        "vendor": log.vendor,
                        "onu_serial": log.onu_serial,
                        "vlan_id": log.vlan_id,
                        "status": log.status,
                    })),
                },
            )
            .await;
            (StatusCode::CREATED, Json(log)).into_response()
        }
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/olt/provisioning-logs",
    tag = "OLT & Diagnostics",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "List OLT provisioning logs", body = serde_json::Value)
    )
)]
pub(crate) async fn list_olt_provisioning_logs_handler(
    State(state): State<AppState>,
    Query(params): Query<ListProvisioningLogsQuery>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    match list_olt_provisioning_logs(pool, params.subscription_id, params.work_order_id).await {
        Ok(logs) => (StatusCode::OK, Json(logs)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/subscriptions/{id}/diagnostics/optical",
    tag = "OLT & Diagnostics",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "Record optical RX/TX telemetry", body = serde_json::Value)
    )
)]
pub(crate) async fn record_optical_telemetry_handler(
    State(state): State<AppState>,
    Path(subscription_id): Path<Uuid>,
    Json(payload): Json<RecordOpticalTelemetryRequest>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    match record_ont_optical_telemetry(
        pool,
        subscription_id,
        payload.olt_device_id,
        &payload.onu_serial,
        &payload.raw_output,
        Utc::now(),
    )
    .await
    {
        Ok(snap) => (StatusCode::CREATED, Json(snap)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/subscriptions/{id}/diagnostics/traffic",
    tag = "OLT & Diagnostics",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "Record subscriber traffic sample", body = serde_json::Value)
    )
)]
pub(crate) async fn record_traffic_sample_handler(
    State(state): State<AppState>,
    Path(subscription_id): Path<Uuid>,
    Json(payload): Json<RecordTrafficSampleRequest>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    match record_service_traffic_sample(
        pool,
        subscription_id,
        payload.rx_mbps,
        payload.tx_mbps,
        Utc::now(),
    )
    .await
    {
        Ok(sample) => (StatusCode::CREATED, Json(sample)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/subscriptions/{id}/diagnostics",
    tag = "OLT & Diagnostics",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "Subscription UUID")),
    responses(
        (status = 200, description = "Get subscription optical & session diagnostics", body = telcore_db::olt::SubscriptionDiagnosticsReport)
    )
)]
pub(crate) async fn get_subscription_diagnostics_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Path(subscription_id): Path<Uuid>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let radius_read = state.radius_db.as_ref().map(|r| &r.read);

    match get_subscription_diagnostics(pool, radius_read, subscription_id).await {
        Ok(report) => {
            if !auth.all_branches && !auth.branch_ids.contains(&report.branch_id) {
                return error_response(StatusCode::FORBIDDEN, "branch access denied");
            }
            (StatusCode::OK, Json(report)).into_response()
        }
        Err(err) => map_db_error(err),
    }
}

pub(crate) fn router(state: &AppState) -> axum::Router<AppState> {
    use crate::rbac::require_permission;
    use axum::routing::{get, post};
    axum::Router::new()
        .route(
            "/api/v1/olt/unconfigured-onts/discover",
            require_permission(
                post(discover_unconfigured_onts_handler),
                state,
                "olt:provision",
            ),
        )
        .route(
            "/api/v1/olt/unconfigured-onts",
            require_permission(
                get(list_unconfigured_onts_handler),
                state,
                "diagnostics:read",
            ),
        )
        .route(
            "/api/v1/olt/auto-provision",
            require_permission(post(auto_provision_ont_handler), state, "olt:provision"),
        )
        .route(
            "/api/v1/olt/provisioning-logs",
            require_permission(
                get(list_olt_provisioning_logs_handler),
                state,
                "diagnostics:read",
            ),
        )
        .route(
            "/api/v1/subscriptions/{id}/diagnostics",
            require_permission(
                get(get_subscription_diagnostics_handler),
                state,
                "diagnostics:read",
            ),
        )
        .route(
            "/api/v1/subscriptions/{id}/diagnostics/optical",
            require_permission(
                post(record_optical_telemetry_handler),
                state,
                "olt:provision",
            ),
        )
        .route(
            "/api/v1/subscriptions/{id}/diagnostics/traffic",
            require_permission(post(record_traffic_sample_handler), state, "olt:provision"),
        )
}
