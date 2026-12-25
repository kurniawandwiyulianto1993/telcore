use axum::{
    extract::{Extension, Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use chrono::{NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::Deserialize;
use serde_json::json;
use telcore_core::{
    encode_base64, AuthContext, ServiceChangeEffectiveMode, ServiceChangeType, TraceId,
};
use telcore_db::crm_pipeline::{
    calculate_subscription_early_termination, check_odp_coverage, convert_lead_to_subscription,
    create_lead, generate_baa_certificate, list_baa_certificates, list_leads, list_service_changes,
    submit_service_change, transition_lead, ConvertLeadInput, CreateLeadInput, GenerateBaaInput,
    SubmitServiceChangeInput, TransitionLeadInput,
};
use uuid::Uuid;

use crate::{map_db_error, require_db, AppState};

#[derive(Debug, Deserialize)]
pub(crate) struct OdpCoverageQuery {
    pub lat: f64,
    pub lon: f64,
    pub max_radius_meters: Option<f64>,
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct LeadsQuery {
    pub status: Option<String>,
    pub assigned_sales_id: Option<Uuid>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct ConvertLeadBody {
    pub package_id: Option<Uuid>,
    pub lock_in_months: Option<i32>,
    pub contract_start_date: Option<NaiveDate>,
    pub early_termination_penalty_percent: Option<Decimal>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct ServiceChangesQuery {
    pub subscription_id: Option<Uuid>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct SubmitServiceChangeBody {
    pub subscription_id: Uuid,
    pub change_type: ServiceChangeType,
    pub effective_mode: Option<ServiceChangeEffectiveMode>,
    pub target_package_id: Option<Uuid>,
    pub effective_date: Option<NaiveDate>,
    pub new_address: Option<String>,
    pub new_latitude: Option<Decimal>,
    pub new_longitude: Option<Decimal>,
    pub suspend_start_date: Option<NaiveDate>,
    pub suspend_end_date: Option<NaiveDate>,
    pub reason: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct PenaltyQuery {
    pub termination_date: Option<NaiveDate>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct BaaQuery {
    pub subscription_id: Option<Uuid>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct GenerateBaaBody {
    pub subscription_id: Uuid,
    pub activation_date: NaiveDate,
    pub technician_name: String,
    pub customer_signer_name: String,
    pub lock_in_months: Option<i32>,
}

#[utoipa::path(
    get,
    path = "/api/v1/crm/coverage/odp",
    tag = "CRM Pipeline",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "Check odp coverage", body = Vec<telcore_db::OdpCoverageCandidate>)
    )
)]
pub(crate) async fn check_odp_coverage_handler(
    State(state): State<AppState>,
    Query(q): Query<OdpCoverageQuery>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let radius = q.max_radius_meters.unwrap_or(1000.0);
    let limit = q.limit.unwrap_or(10);
    match check_odp_coverage(pool, q.lat, q.lon, radius, limit).await {
        Ok(items) => (StatusCode::OK, Json(items)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/crm/leads",
    tag = "CRM Pipeline",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "List leads", body = Vec<telcore_db::CrmLeadRecord>)
    )
)]
pub(crate) async fn list_leads_handler(
    State(state): State<AppState>,
    Query(q): Query<LeadsQuery>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match list_leads(pool, q.status.as_deref(), q.assigned_sales_id).await {
        Ok(items) => (StatusCode::OK, Json(items)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/crm/leads",
    tag = "CRM Pipeline",
    security(("BearerAuth" = [])),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Create lead", body = telcore_db::CrmLeadRecord)
    )
)]
pub(crate) async fn create_lead_handler(
    State(state): State<AppState>,
    Json(body): Json<CreateLeadInput>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match create_lead(pool, body).await {
        Ok(item) => (StatusCode::CREATED, Json(item)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/crm/leads/{id}/transition",
    tag = "CRM Pipeline",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "id")),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Transition lead", body = telcore_db::CrmLeadRecord)
    )
)]
pub(crate) async fn transition_lead_handler(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    Json(body): Json<TransitionLeadInput>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match transition_lead(pool, id, body).await {
        Ok(item) => (StatusCode::OK, Json(item)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/crm/leads/{id}/convert",
    tag = "CRM Pipeline",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "id")),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Convert lead", body = serde_json::Value)
    )
)]
pub(crate) async fn convert_lead_handler(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    Extension(auth): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Json(body): Json<ConvertLeadBody>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let request_id = trace_id.as_str().to_string();
    match convert_lead_to_subscription(
        pool,
        id,
        ConvertLeadInput {
            package_id: body.package_id,
            lock_in_months: body.lock_in_months,
            contract_start_date: body.contract_start_date,
            early_termination_penalty_percent: body.early_termination_penalty_percent,
            actor_id: Some(auth.user_id),
            actor_username: Some(auth.username),
            request_id,
        },
    )
    .await
    {
        Ok(outcome) => (StatusCode::CREATED, Json(outcome)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/crm/service-changes",
    tag = "CRM Pipeline",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "List service changes", body = serde_json::Value)
    )
)]
pub(crate) async fn list_service_changes_handler(
    State(state): State<AppState>,
    Query(q): Query<ServiceChangesQuery>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match list_service_changes(pool, q.subscription_id).await {
        Ok(items) => (StatusCode::OK, Json(items)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/crm/service-changes",
    tag = "CRM Pipeline",
    security(("BearerAuth" = [])),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Submit service change", body = serde_json::Value)
    )
)]
pub(crate) async fn submit_service_change_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Json(body): Json<SubmitServiceChangeBody>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let request_id = trace_id.as_str().to_string();
    match submit_service_change(
        pool,
        SubmitServiceChangeInput {
            subscription_id: body.subscription_id,
            change_type: body.change_type,
            effective_mode: body.effective_mode,
            target_package_id: body.target_package_id,
            effective_date: body.effective_date,
            new_address: body.new_address,
            new_latitude: body.new_latitude,
            new_longitude: body.new_longitude,
            suspend_start_date: body.suspend_start_date,
            suspend_end_date: body.suspend_end_date,
            reason: body.reason,
            requested_by: Some(auth.user_id),
            request_id,
        },
    )
    .await
    {
        Ok(item) => (StatusCode::CREATED, Json(item)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/crm/subscriptions/{subscription_id}/early-termination-penalty",
    tag = "CRM Pipeline",
    security(("BearerAuth" = [])),
    params(("subscription_id" = String, Path, description = "subscription id")),
    responses(
        (status = 200, description = "Early termination penalty", body = serde_json::Value)
    )
)]
pub(crate) async fn early_termination_penalty_handler(
    State(state): State<AppState>,
    Path(subscription_id): Path<Uuid>,
    Query(q): Query<PenaltyQuery>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let term_date = q
        .termination_date
        .unwrap_or_else(|| Utc::now().date_naive());
    match calculate_subscription_early_termination(pool, subscription_id, term_date).await {
        Ok(penalty) => (StatusCode::OK, Json(penalty)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/crm/baa",
    tag = "CRM Pipeline",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "List baa", body = serde_json::Value)
    )
)]
pub(crate) async fn list_baa_handler(
    State(state): State<AppState>,
    Query(q): Query<BaaQuery>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match list_baa_certificates(pool, q.subscription_id).await {
        Ok(items) => (StatusCode::OK, Json(items)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/crm/baa",
    tag = "CRM Pipeline",
    security(("BearerAuth" = [])),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Generate baa", body = serde_json::Value)
    )
)]
pub(crate) async fn generate_baa_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    headers: HeaderMap,
    Extension(trace_id): Extension<TraceId>,
    Json(body): Json<GenerateBaaBody>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let request_id = trace_id.as_str().to_string();
    let wants_pdf = headers
        .get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|a| a.contains("application/pdf"));

    match generate_baa_certificate(
        pool,
        GenerateBaaInput {
            subscription_id: body.subscription_id,
            activation_date: body.activation_date,
            technician_name: body.technician_name,
            customer_signer_name: body.customer_signer_name,
            lock_in_months: body.lock_in_months,
            created_by: Some(auth.user_id),
            actor_username: Some(auth.username),
            request_id,
        },
    )
    .await
    {
        Ok((record, pdf_bytes)) => {
            if wants_pdf {
                (
                    StatusCode::CREATED,
                    [(header::CONTENT_TYPE, "application/pdf")],
                    pdf_bytes,
                )
                    .into_response()
            } else {
                let pdf_base64 = encode_base64(&pdf_bytes);
                (
                    StatusCode::CREATED,
                    Json(json!({
                        "certificate": record,
                        "pdf_base64": pdf_base64,
                    })),
                )
                    .into_response()
            }
        }
        Err(err) => map_db_error(err),
    }
}

pub(crate) fn router(state: &AppState) -> axum::Router<AppState> {
    use crate::rbac::require_permission;
    use axum::routing::{get, post};
    axum::Router::new()
        .route(
            "/api/v1/crm/coverage/odp",
            require_permission(get(check_odp_coverage_handler), state, "crm_lead:read"),
        )
        .route(
            "/api/v1/crm/leads",
            require_permission(get(list_leads_handler), state, "crm_lead:read").merge(
                require_permission(post(create_lead_handler), state, "crm_lead:write"),
            ),
        )
        .route(
            "/api/v1/crm/leads/{id}/transition",
            require_permission(post(transition_lead_handler), state, "crm_lead:write"),
        )
        .route(
            "/api/v1/crm/leads/{id}/convert",
            require_permission(post(convert_lead_handler), state, "crm_lead:write"),
        )
        .route(
            "/api/v1/crm/service-changes",
            require_permission(get(list_service_changes_handler), state, "crm_lead:read").merge(
                require_permission(
                    post(submit_service_change_handler),
                    state,
                    "crm_service_change:write",
                ),
            ),
        )
        .route(
            "/api/v1/crm/subscriptions/{subscription_id}/early-termination-penalty",
            require_permission(
                get(early_termination_penalty_handler),
                state,
                "crm_lead:read",
            ),
        )
        .route(
            "/api/v1/crm/baa",
            require_permission(get(list_baa_handler), state, "crm_lead:read").merge(
                require_permission(post(generate_baa_handler), state, "crm_baa:write"),
            ),
        )
}
