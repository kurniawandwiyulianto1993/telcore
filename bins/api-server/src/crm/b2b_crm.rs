use crate::error::{ApiError, Db};
use axum::{
    extract::{Extension, Path},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use chrono::NaiveDate;
use rust_decimal::Decimal;
use serde::Deserialize;
use serde_json::json;
use telcore_core::{AuthContext, QuotationLineItem, TraceId};
use telcore_db::{
    crm::b2b_crm::{
        accrue_partner_commission, compute_customer_churn_risk, convert_quotation_to_contract,
        create_quotation_version, create_sales_partner, generate_quotation_pdf_bytes,
        CreatePartnerInput, CreateQuotationInput,
    },
    platform::audit::{AuditRepo, NewAuditLog},
};
use uuid::Uuid;

use crate::AppState;

#[derive(Debug, Deserialize)]
pub(crate) struct CreateQuotationPayload {
    pub quote_number: String,
    pub customer_id: Uuid,
    pub currency: String,
    pub valid_until: NaiveDate,
    pub items: Vec<QuotationLineItem>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct ConvertQuotationPayload {
    pub contract_number: String,
    pub start_date: NaiveDate,
    pub end_date: NaiveDate,
}

#[derive(Debug, Deserialize)]
pub(crate) struct CreatePartnerPayload {
    pub code: String,
    pub name: String,
    pub partner_type: String,
    pub commission_percent: Decimal,
}

#[derive(Debug, Deserialize)]
pub(crate) struct AccrueCommissionPayload {
    pub contract_id: Option<Uuid>,
    pub invoice_id: Option<Uuid>,
    pub deal_amount: Decimal,
}

#[utoipa::path(
    post,
    path = "/api/v1/b2b/quotations",
    tag = "B2B Billing",
    security(("BearerAuth" = [])),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Create quotation", body = serde_json::Value)
    )
)]
pub(crate) async fn create_quotation_handler(
    Db(ref pool): Db,
    Extension(auth): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Json(payload): Json<CreateQuotationPayload>,
) -> Result<Response, ApiError> {
    match create_quotation_version(
        pool,
        CreateQuotationInput {
            quote_number: payload.quote_number,
            customer_id: payload.customer_id,
            currency: payload.currency,
            valid_until: payload.valid_until,
            items: payload.items,
            created_by: Some(auth.user_id),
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
                    action: "b2b.quotation_created".into(),
                    resource_type: "b2b_quotation".into(),
                    resource_id: rec.id.to_string(),
                    ip_address: None,
                    request_id: trace_id.as_str().to_string(),
                    before_payload: None,
                    after_payload: Some(json!({
                        "quote_number": rec.quote_number,
                        "version": rec.version,
                        "net_total": rec.net_total,
                    })),
                },
            )
            .await;
            Ok((StatusCode::CREATED, Json(rec)).into_response())
        }
        Err(err) => Err(err.into()),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/b2b/quotations/{id}/pdf",
    tag = "B2B Billing",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "id")),
    responses(
        (status = 200, description = "Get quotation pdf")
    )
)]
pub(crate) async fn get_quotation_pdf_handler(
    Db(ref pool): Db,
    Path(quotation_id): Path<Uuid>,
) -> Result<Response, ApiError> {
    match generate_quotation_pdf_bytes(pool, quotation_id).await {
        Ok(bytes) => Ok((
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/pdf")],
            bytes,
        )
            .into_response()),
        Err(err) => Err(err.into()),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/b2b/quotations/{id}/convert",
    tag = "B2B Billing",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "id")),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Convert quotation", body = serde_json::Value)
    )
)]
pub(crate) async fn convert_quotation_handler(
    Db(ref pool): Db,
    Extension(auth): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Path(quotation_id): Path<Uuid>,
    Json(payload): Json<ConvertQuotationPayload>,
) -> Result<Response, ApiError> {
    match convert_quotation_to_contract(
        pool,
        quotation_id,
        &payload.contract_number,
        payload.start_date,
        payload.end_date,
    )
    .await
    {
        Ok(contract) => {
            let _ = AuditRepo::append(
                pool,
                NewAuditLog {
                    actor_id: Some(auth.user_id),
                    actor_username: Some(auth.username),
                    branch_id: None,
                    action: "b2b.quotation_converted".into(),
                    resource_type: "b2b_contract".into(),
                    resource_id: contract.id.to_string(),
                    ip_address: None,
                    request_id: trace_id.as_str().to_string(),
                    before_payload: None,
                    after_payload: Some(json!({
                        "contract_number": contract.contract_number,
                        "quotation_id": contract.quotation_id,
                    })),
                },
            )
            .await;
            Ok((StatusCode::CREATED, Json(contract)).into_response())
        }
        Err(err) => Err(err.into()),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/b2b/partners",
    tag = "B2B Billing",
    security(("BearerAuth" = [])),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Create partner", body = serde_json::Value)
    )
)]
pub(crate) async fn create_partner_handler(
    Db(ref pool): Db,
    Json(payload): Json<CreatePartnerPayload>,
) -> Result<Response, ApiError> {
    match create_sales_partner(
        pool,
        CreatePartnerInput {
            code: payload.code,
            name: payload.name,
            partner_type: payload.partner_type,
            commission_percent: payload.commission_percent,
        },
    )
    .await
    {
        Ok(rec) => Ok((StatusCode::CREATED, Json(rec)).into_response()),
        Err(err) => Err(err.into()),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/b2b/partners/{id}/commissions",
    tag = "B2B Billing",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "id")),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Accrue partner commission", body = serde_json::Value)
    )
)]
pub(crate) async fn accrue_partner_commission_handler(
    Db(ref pool): Db,
    Path(partner_id): Path<Uuid>,
    Json(payload): Json<AccrueCommissionPayload>,
) -> Result<Response, ApiError> {
    match accrue_partner_commission(
        pool,
        partner_id,
        payload.contract_id,
        payload.invoice_id,
        payload.deal_amount,
    )
    .await
    {
        Ok(rec) => Ok((StatusCode::CREATED, Json(rec)).into_response()),
        Err(err) => Err(err.into()),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/b2b/customers/{id}/churn-risk",
    tag = "B2B Billing",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "id")),
    responses(
        (status = 200, description = "Customer churn risk", body = serde_json::Value)
    )
)]
pub(crate) async fn customer_churn_risk_handler(
    Db(ref pool): Db,
    Path(customer_id): Path<Uuid>,
) -> Result<Response, ApiError> {
    match compute_customer_churn_risk(pool, customer_id).await {
        Ok(eval) => Ok((StatusCode::OK, Json(eval)).into_response()),
        Err(err) => Err(err.into()),
    }
}

pub(crate) fn router(state: &AppState) -> axum::Router<AppState> {
    use crate::rbac::require_permission;
    use axum::routing::{get, post};
    axum::Router::new()
        .route(
            "/api/v1/b2b/quotations",
            require_permission(post(create_quotation_handler), state, "b2b:write"),
        )
        .route(
            "/api/v1/b2b/quotations/{id}/pdf",
            require_permission(get(get_quotation_pdf_handler), state, "b2b:read"),
        )
        .route(
            "/api/v1/b2b/quotations/{id}/convert",
            require_permission(post(convert_quotation_handler), state, "b2b:write"),
        )
        .route(
            "/api/v1/b2b/partners",
            require_permission(post(create_partner_handler), state, "b2b:write"),
        )
        .route(
            "/api/v1/b2b/partners/{id}/commissions",
            require_permission(post(accrue_partner_commission_handler), state, "b2b:write"),
        )
        .route(
            "/api/v1/b2b/customers/{id}/churn-risk",
            require_permission(get(customer_churn_risk_handler), state, "b2b:read"),
        )
}
