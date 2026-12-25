use axum::{
    extract::Extension,
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::json;
use telcore_core::{AuthContext, TraceId};
use telcore_db::{
    oss::carrier::{create_carrier_service, CreateCarrierServiceInput},
    platform::audit::{AuditRepo, NewAuditLog},
};
use uuid::Uuid;

use crate::{ApiError, AppState, Db};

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
    Db(pool): Db,
    Extension(auth): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Json(payload): Json<CreateCarrierServicePayload>,
) -> Result<Response, ApiError> {
    match create_carrier_service(
        &pool,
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
                &pool,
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
            Ok((StatusCode::CREATED, Json(rec)).into_response())
        }
        Err(err) => Err(err.into()),
    }
}

pub(crate) fn router(state: &AppState) -> axum::Router<AppState> {
    use crate::rbac::require_permission;
    use axum::routing::post;
    axum::Router::new().route(
        "/api/v1/ops/carrier-services",
        require_permission(post(create_carrier_service_handler), state, "ops:write"),
    )
}
