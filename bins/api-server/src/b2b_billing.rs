use axum::{
    extract::{Extension, Path, State},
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
    audit::{AuditRepo, NewAuditLog},
    b2b_billing::{
        accrue_partner_commission, apply_subscription_promo_for_cycle,
        assign_promo_to_subscription, calculate_billing_group_split, compute_customer_churn_risk,
        confirm_bank_statement_match, convert_amount_with_latest_fx, convert_quotation_to_contract,
        create_autodebit_mandate, create_billing_group, create_promo_campaign,
        create_quotation_version, create_sales_partner, generate_quotation_pdf_bytes,
        import_bank_statement_and_match, upsert_fx_rate, BillingGroupMemberInput,
        CreateAutodebitMandateInput, CreateBillingGroupInput, CreatePartnerInput,
        CreatePromoCampaignInput, CreateQuotationInput, UpsertFxRateInput,
    },
};
use uuid::Uuid;

use crate::{map_db_error, require_db, AppState};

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

#[derive(Debug, Deserialize)]
pub(crate) struct UpsertFxRatePayload {
    pub currency: String,
    pub effective_date: NaiveDate,
    pub transaction_rate: Decimal,
    pub tax_rate: Decimal,
}

#[derive(Debug, Deserialize)]
pub(crate) struct ConvertFxPayload {
    pub currency: String,
    pub foreign_amount: Decimal,
    pub ppn_rate: Decimal,
}

#[derive(Debug, Deserialize)]
pub(crate) struct CreateBillingGroupPayload {
    pub code: String,
    pub customer_id: Uuid,
    pub mode: String,
    pub name: String,
    pub members: Vec<BillingGroupMemberInput>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct SplitBillPayload {
    pub total_amount: Decimal,
}

#[derive(Debug, Deserialize)]
pub(crate) struct CreatePromoPayload {
    pub code: String,
    pub name: String,
    pub discount_percent: Option<Decimal>,
    pub discount_amount: Option<Decimal>,
    pub duration_months: i32,
    #[serde(default)]
    pub min_amount: Decimal,
}

#[derive(Debug, Deserialize)]
pub(crate) struct AssignPromoPayload {
    pub promo_code: String,
}

#[derive(Debug, Deserialize)]
pub(crate) struct ApplyPromoCyclePayload {
    pub base_amount: Decimal,
}

#[derive(Debug, Deserialize)]
pub(crate) struct CreateAutodebitPayload {
    pub customer_id: Uuid,
    pub provider: String,
    pub account_masked: String,
    pub max_debit_amount: Decimal,
}

#[derive(Debug, Deserialize)]
pub(crate) struct ImportBankStatementPayload {
    pub bank_name: String,
    pub format: String,
    pub filename: String,
    pub raw_content: String,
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
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Json(payload): Json<CreateQuotationPayload>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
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
            (StatusCode::CREATED, Json(rec)).into_response()
        }
        Err(err) => map_db_error(err),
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
    State(state): State<AppState>,
    Path(quotation_id): Path<Uuid>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match generate_quotation_pdf_bytes(pool, quotation_id).await {
        Ok(bytes) => (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/pdf")],
            bytes,
        )
            .into_response(),
        Err(err) => map_db_error(err),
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
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Path(quotation_id): Path<Uuid>,
    Json(payload): Json<ConvertQuotationPayload>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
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
            (StatusCode::CREATED, Json(contract)).into_response()
        }
        Err(err) => map_db_error(err),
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
    State(state): State<AppState>,
    Json(payload): Json<CreatePartnerPayload>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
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
        Ok(rec) => (StatusCode::CREATED, Json(rec)).into_response(),
        Err(err) => map_db_error(err),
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
    State(state): State<AppState>,
    Path(partner_id): Path<Uuid>,
    Json(payload): Json<AccrueCommissionPayload>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match accrue_partner_commission(
        pool,
        partner_id,
        payload.contract_id,
        payload.invoice_id,
        payload.deal_amount,
    )
    .await
    {
        Ok(rec) => (StatusCode::CREATED, Json(rec)).into_response(),
        Err(err) => map_db_error(err),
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
    State(state): State<AppState>,
    Path(customer_id): Path<Uuid>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match compute_customer_churn_risk(pool, customer_id).await {
        Ok(eval) => (StatusCode::OK, Json(eval)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/b2b/fx-rates",
    tag = "B2B Billing",
    security(("BearerAuth" = [])),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Upsert fx rate", body = serde_json::Value)
    )
)]
pub(crate) async fn upsert_fx_rate_handler(
    State(state): State<AppState>,
    Json(payload): Json<UpsertFxRatePayload>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match upsert_fx_rate(
        pool,
        UpsertFxRateInput {
            currency: payload.currency,
            effective_date: payload.effective_date,
            transaction_rate: payload.transaction_rate,
            tax_rate: payload.tax_rate,
        },
    )
    .await
    {
        Ok(rec) => (StatusCode::CREATED, Json(rec)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/b2b/fx-rates/convert",
    tag = "B2B Billing",
    security(("BearerAuth" = [])),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Convert fx", body = serde_json::Value)
    )
)]
pub(crate) async fn convert_fx_handler(
    State(state): State<AppState>,
    Json(payload): Json<ConvertFxPayload>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match convert_amount_with_latest_fx(
        pool,
        &payload.currency,
        payload.foreign_amount,
        payload.ppn_rate,
    )
    .await
    {
        Ok(conv) => (StatusCode::OK, Json(conv)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/b2b/billing-groups",
    tag = "B2B Billing",
    security(("BearerAuth" = [])),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Create billing group", body = serde_json::Value)
    )
)]
pub(crate) async fn create_billing_group_handler(
    State(state): State<AppState>,
    Json(payload): Json<CreateBillingGroupPayload>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match create_billing_group(
        pool,
        CreateBillingGroupInput {
            code: payload.code,
            customer_id: payload.customer_id,
            mode: payload.mode,
            name: payload.name,
            members: payload.members,
        },
    )
    .await
    {
        Ok(rec) => (StatusCode::CREATED, Json(rec)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/b2b/billing-groups/{id}/split",
    tag = "B2B Billing",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "id")),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Split billing group", body = serde_json::Value)
    )
)]
pub(crate) async fn split_billing_group_handler(
    State(state): State<AppState>,
    Path(group_id): Path<Uuid>,
    Json(payload): Json<SplitBillPayload>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match calculate_billing_group_split(pool, group_id, payload.total_amount).await {
        Ok(splits) => (StatusCode::OK, Json(splits)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/b2b/promos",
    tag = "B2B Billing",
    security(("BearerAuth" = [])),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Create promo", body = serde_json::Value)
    )
)]
pub(crate) async fn create_promo_handler(
    State(state): State<AppState>,
    Json(payload): Json<CreatePromoPayload>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match create_promo_campaign(
        pool,
        CreatePromoCampaignInput {
            code: payload.code,
            name: payload.name,
            discount_percent: payload.discount_percent,
            discount_amount: payload.discount_amount,
            duration_months: payload.duration_months,
            min_amount: payload.min_amount,
        },
    )
    .await
    {
        Ok(rec) => (StatusCode::CREATED, Json(rec)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/b2b/subscriptions/{id}/promos",
    tag = "B2B Billing",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "id")),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Assign promo", body = serde_json::Value)
    )
)]
pub(crate) async fn assign_promo_handler(
    State(state): State<AppState>,
    Path(subscription_id): Path<Uuid>,
    Json(payload): Json<AssignPromoPayload>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match assign_promo_to_subscription(pool, subscription_id, &payload.promo_code).await {
        Ok(id) => (
            StatusCode::CREATED,
            Json(json!({ "subscription_promo_id": id })),
        )
            .into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/b2b/subscription-promos/{id}/apply-cycle",
    tag = "B2B Billing",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "id")),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Apply promo cycle", body = serde_json::Value)
    )
)]
pub(crate) async fn apply_promo_cycle_handler(
    State(state): State<AppState>,
    Path(subscription_promo_id): Path<Uuid>,
    Json(payload): Json<ApplyPromoCyclePayload>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match apply_subscription_promo_for_cycle(pool, subscription_promo_id, payload.base_amount).await
    {
        Ok(outcome) => (StatusCode::OK, Json(outcome)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/b2b/autodebit-mandates",
    tag = "B2B Billing",
    security(("BearerAuth" = [])),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Create autodebit mandate", body = serde_json::Value)
    )
)]
pub(crate) async fn create_autodebit_mandate_handler(
    State(state): State<AppState>,
    Json(payload): Json<CreateAutodebitPayload>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match create_autodebit_mandate(
        pool,
        CreateAutodebitMandateInput {
            customer_id: payload.customer_id,
            provider: payload.provider,
            account_masked: payload.account_masked,
            max_debit_amount: payload.max_debit_amount,
        },
    )
    .await
    {
        Ok(rec) => (StatusCode::CREATED, Json(rec)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/b2b/bank-statements/import",
    tag = "B2B Billing",
    security(("BearerAuth" = [])),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Import bank statement", body = serde_json::Value)
    )
)]
pub(crate) async fn import_bank_statement_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Json(payload): Json<ImportBankStatementPayload>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match import_bank_statement_and_match(
        pool,
        &payload.bank_name,
        &payload.format,
        &payload.filename,
        &payload.raw_content,
        Some(auth.user_id),
    )
    .await
    {
        Ok(outcome) => (StatusCode::CREATED, Json(outcome)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/b2b/bank-statements/lines/{id}/confirm",
    tag = "B2B Billing",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "id")),
    responses(
        (status = 200, description = "Confirm bank statement line", body = serde_json::Value)
    )
)]
pub(crate) async fn confirm_bank_statement_line_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Path(line_id): Path<Uuid>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match confirm_bank_statement_match(pool, line_id, Some(auth.user_id)).await {
        Ok(line) => {
            let _ = AuditRepo::append(
                pool,
                NewAuditLog {
                    actor_id: Some(auth.user_id),
                    actor_username: Some(auth.username),
                    branch_id: None,
                    action: "b2b.bank_statement_confirmed".into(),
                    resource_type: "bank_statement_line".into(),
                    resource_id: line.id.to_string(),
                    ip_address: None,
                    request_id: trace_id.as_str().to_string(),
                    before_payload: None,
                    after_payload: Some(json!({
                        "suggested_invoice_id": line.suggested_invoice_id,
                        "amount": line.amount,
                    })),
                },
            )
            .await;
            (StatusCode::OK, Json(line)).into_response()
        }
        Err(err) => map_db_error(err),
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
        .route(
            "/api/v1/b2b/fx-rates",
            require_permission(post(upsert_fx_rate_handler), state, "b2b:write"),
        )
        .route(
            "/api/v1/b2b/fx-rates/convert",
            require_permission(post(convert_fx_handler), state, "b2b:write"),
        )
        .route(
            "/api/v1/b2b/billing-groups",
            require_permission(post(create_billing_group_handler), state, "b2b:write"),
        )
        .route(
            "/api/v1/b2b/billing-groups/{id}/split",
            require_permission(post(split_billing_group_handler), state, "b2b:write"),
        )
        .route(
            "/api/v1/b2b/promos",
            require_permission(post(create_promo_handler), state, "b2b:write"),
        )
        .route(
            "/api/v1/b2b/subscriptions/{id}/promos",
            require_permission(post(assign_promo_handler), state, "b2b:write"),
        )
        .route(
            "/api/v1/b2b/subscription-promos/{id}/apply-cycle",
            require_permission(post(apply_promo_cycle_handler), state, "b2b:write"),
        )
        .route(
            "/api/v1/b2b/autodebit-mandates",
            require_permission(post(create_autodebit_mandate_handler), state, "b2b:write"),
        )
        .route(
            "/api/v1/b2b/bank-statements/import",
            require_permission(post(import_bank_statement_handler), state, "b2b:write"),
        )
        .route(
            "/api/v1/b2b/bank-statements/lines/{id}/confirm",
            require_permission(
                post(confirm_bank_statement_line_handler),
                state,
                "b2b:write",
            ),
        )
}
