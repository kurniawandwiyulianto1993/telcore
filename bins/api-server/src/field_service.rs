use axum::{
    extract::{Extension, Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde::Deserialize;
use telcore_core::{AuthContext, TraceId, WorkOrderKind};
use telcore_db::field_service::{
    accept_work_order, checkin_work_order, complete_incident_ont_replacement,
    complete_psb_work_order, create_work_order, list_work_orders, CheckinWorkOrderInput,
    CompleteIncidentReplacementInput, CompletePsbWorkOrderInput, CreateWorkOrderInput,
    MaterialUsageInput,
};
use uuid::Uuid;

use crate::{map_db_error, require_db, AppState};

#[derive(Debug, Deserialize)]
pub(crate) struct ListWorkOrdersQuery {
    pub status: Option<String>,
    pub wo_kind: Option<String>,
    pub team_id: Option<Uuid>,
}

#[derive(utoipa::ToSchema, Debug, Deserialize)]
pub(crate) struct CreateWorkOrderBody {
    #[schema(value_type = String)]
    pub wo_kind: WorkOrderKind,
    pub branch_id: Option<Uuid>,
    pub ticket_id: Option<Uuid>,
    pub subscription_id: Uuid,
    pub assigned_technician_id: Uuid,
    pub team_id: Option<Uuid>,
    pub scheduled_at: DateTime<Utc>,
    pub notes: Option<String>,
}

#[derive(utoipa::ToSchema, Debug, Deserialize)]
pub(crate) struct CompletePsbBody {
    pub cpe_serial_number: String,
    pub odp_id: Uuid,
    pub odp_port_number: i32,
    pub optical_rx_dbm: Decimal,
    #[serde(default)]
    #[schema(value_type = Vec<crate::openapi_schemas::MaterialUsagePayloadSchema>)]
    pub materials: Vec<MaterialUsageInput>,
    #[serde(default)]
    pub installation_photo_keys: Vec<String>,
    pub baa_signer_name: String,
    pub baa_signature_data: String,
    pub notes: Option<String>,
}

#[derive(utoipa::ToSchema, Debug, Deserialize)]
pub(crate) struct CompleteReplacementBody {
    pub old_cpe_serial_number: String,
    pub new_cpe_serial_number: String,
    pub optical_rx_dbm: Decimal,
    #[serde(default)]
    #[schema(value_type = Vec<crate::openapi_schemas::MaterialUsagePayloadSchema>)]
    pub materials: Vec<MaterialUsageInput>,
    #[serde(default)]
    pub installation_photo_keys: Vec<String>,
    pub notes: Option<String>,
}

fn is_field_technician_scoped(auth: &AuthContext) -> bool {
    let has_field_tech = auth.roles.iter().any(|r| r == "field_technician");
    let has_broader_role = auth.roles.iter().any(|r| {
        matches!(
            r.as_str(),
            "super_admin" | "noc_engineer" | "sales_cs" | "auditor" | "warehouse_procurement"
        )
    });
    has_field_tech && !has_broader_role
}

#[utoipa::path(
    get,
    path = "/api/v1/field-service/work-orders",
    tag = "Field Service",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "List field service work orders", body = Vec<crate::openapi_schemas::WorkOrderRecordSchema>)
    )
)]
pub(crate) async fn list_work_orders_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Query(q): Query<ListWorkOrdersQuery>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let (tech_scope, team_scope) = if is_field_technician_scoped(&auth) {
        (Some(auth.user_id), q.team_id)
    } else {
        (None, q.team_id)
    };
    match list_work_orders(
        pool,
        q.status.as_deref(),
        q.wo_kind.as_deref(),
        tech_scope,
        team_scope,
    )
    .await
    {
        Ok(items) => (StatusCode::OK, Json(items)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/field-service/work-orders",
    tag = "Field Service",
    security(("BearerAuth" = [])),
    responses(
        (status = 201, description = "Create work order", body = crate::openapi_schemas::WorkOrderRecordSchema)
    )
)]
pub(crate) async fn create_work_order_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Json(body): Json<CreateWorkOrderBody>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let input = CreateWorkOrderInput {
        wo_kind: body.wo_kind,
        branch_id: body.branch_id,
        ticket_id: body.ticket_id,
        subscription_id: body.subscription_id,
        assigned_technician_id: body.assigned_technician_id,
        team_id: body.team_id,
        scheduled_at: body.scheduled_at,
        notes: body.notes,
        created_by: Some(auth.user_id),
    };
    match create_work_order(pool, input).await {
        Ok(record) => (StatusCode::CREATED, Json(record)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/field-service/work-orders/{id}/accept",
    tag = "Field Service",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "Work order UUID")),
    responses(
        (status = 200, description = "Accept work order", body = crate::openapi_schemas::WorkOrderRecordSchema)
    )
)]
pub(crate) async fn accept_work_order_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Path(wo_id): Path<Uuid>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match accept_work_order(pool, wo_id, Some(auth.user_id)).await {
        Ok(record) => (StatusCode::OK, Json(record)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/field-service/work-orders/{id}/checkin",
    tag = "Field Service",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "Work order UUID")),
    responses(
        (status = 200, description = "Check in technician GPS for work order", body = crate::openapi_schemas::WorkOrderRecordSchema)
    )
)]
pub(crate) async fn checkin_work_order_handler(
    State(state): State<AppState>,
    Path(wo_id): Path<Uuid>,
    Json(raw_body): Json<serde_json::Value>,
) -> Response {
    let body: CheckinWorkOrderInput = match serde_json::from_value(raw_body) {
        Ok(v) => v,
        Err(err) => {
            return (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(serde_json::json!({ "error": err.to_string() })),
            )
                .into_response()
        }
    };
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match checkin_work_order(pool, wo_id, body).await {
        Ok(record) => (StatusCode::OK, Json(record)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/field-service/work-orders/{id}/complete-psb",
    tag = "Field Service",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "Work order UUID")),
    responses(
        (status = 200, description = "Complete PSB installation work order", body = crate::openapi_schemas::PsbCompletionOutcomeSchema)
    )
)]
pub(crate) async fn complete_psb_work_order_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Path(wo_id): Path<Uuid>,
    Json(body): Json<CompletePsbBody>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let input = CompletePsbWorkOrderInput {
        cpe_serial_number: body.cpe_serial_number,
        odp_id: body.odp_id,
        odp_port_number: body.odp_port_number,
        optical_rx_dbm: body.optical_rx_dbm,
        materials: body.materials,
        installation_photo_keys: body.installation_photo_keys,
        baa_signer_name: body.baa_signer_name,
        baa_signature_data: body.baa_signature_data,
        notes: body.notes,
        actor_id: Some(auth.user_id),
        trace_id: trace_id.as_str().to_string(),
    };
    match complete_psb_work_order(pool, wo_id, input).await {
        Ok(outcome) => (StatusCode::OK, Json(outcome)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/field-service/work-orders/{id}/complete-replacement",
    tag = "Field Service",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "Work order UUID")),
    responses(
        (status = 200, description = "Complete incident CPE replacement work order", body = crate::openapi_schemas::IncidentReplacementOutcomeSchema)
    )
)]
pub(crate) async fn complete_replacement_work_order_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Path(wo_id): Path<Uuid>,
    Json(body): Json<CompleteReplacementBody>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let input = CompleteIncidentReplacementInput {
        old_cpe_serial_number: body.old_cpe_serial_number,
        new_cpe_serial_number: body.new_cpe_serial_number,
        optical_rx_dbm: body.optical_rx_dbm,
        materials: body.materials,
        installation_photo_keys: body.installation_photo_keys,
        notes: body.notes,
        actor_id: Some(auth.user_id),
        trace_id: trace_id.as_str().to_string(),
    };
    match complete_incident_ont_replacement(pool, wo_id, input).await {
        Ok(outcome) => (StatusCode::OK, Json(outcome)).into_response(),
        Err(err) => map_db_error(err),
    }
}

pub(crate) fn router(state: &AppState) -> axum::Router<AppState> {
    use crate::rbac::require_permission;
    use axum::routing::{get, post};
    axum::Router::new()
        .route(
            "/api/v1/field-service/work-orders",
            require_permission(get(list_work_orders_handler), state, "field_service:read").merge(
                require_permission(
                    post(create_work_order_handler),
                    state,
                    "field_service:write",
                ),
            ),
        )
        .route(
            "/api/v1/field-service/work-orders/{id}/accept",
            require_permission(
                post(accept_work_order_handler),
                state,
                "field_service:write",
            ),
        )
        .route(
            "/api/v1/field-service/work-orders/{id}/checkin",
            require_permission(
                post(checkin_work_order_handler),
                state,
                "field_service:write",
            ),
        )
        .route(
            "/api/v1/field-service/work-orders/{id}/complete-psb",
            require_permission(
                post(complete_psb_work_order_handler),
                state,
                "field_service:write",
            ),
        )
        .route(
            "/api/v1/field-service/work-orders/{id}/complete-replacement",
            require_permission(
                post(complete_replacement_work_order_handler),
                state,
                "field_service:write",
            ),
        )
}
