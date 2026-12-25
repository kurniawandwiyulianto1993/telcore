use crate::error::{ApiError, Db};
use axum::{
    extract::{Extension, Path},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use chrono::NaiveDate;
use rust_decimal::Decimal;
use serde::Deserialize;
use serde_json::json;
use telcore_core::{AuthContext, TraceId};
use telcore_db::{
    billing::b2b_finance::{
        apply_subscription_promo_for_cycle, assign_promo_to_subscription,
        calculate_billing_group_split, confirm_bank_statement_match, convert_amount_with_latest_fx,
        create_autodebit_mandate, create_billing_group, create_promo_campaign,
        import_bank_statement_and_match, upsert_fx_rate, BillingGroupMemberInput,
        CreateAutodebitMandateInput, CreateBillingGroupInput, CreatePromoCampaignInput,
        UpsertFxRateInput,
    },
    platform::audit::{AuditRepo, NewAuditLog},
};
use uuid::Uuid;

use crate::AppState;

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
    path = "/api/v1/b2b/fx-rates",
    tag = "B2B Billing",
    security(("BearerAuth" = [])),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Upsert fx rate", body = serde_json::Value)
    )
)]
pub(crate) async fn upsert_fx_rate_handler(
    Db(ref pool): Db,
    Json(payload): Json<UpsertFxRatePayload>,
) -> Result<Response, ApiError> {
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
        Ok(rec) => Ok((StatusCode::CREATED, Json(rec)).into_response()),
        Err(err) => Err(err.into()),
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
    Db(ref pool): Db,
    Json(payload): Json<ConvertFxPayload>,
) -> Result<Response, ApiError> {
    match convert_amount_with_latest_fx(
        pool,
        &payload.currency,
        payload.foreign_amount,
        payload.ppn_rate,
    )
    .await
    {
        Ok(conv) => Ok((StatusCode::OK, Json(conv)).into_response()),
        Err(err) => Err(err.into()),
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
    Db(ref pool): Db,
    Json(payload): Json<CreateBillingGroupPayload>,
) -> Result<Response, ApiError> {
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
        Ok(rec) => Ok((StatusCode::CREATED, Json(rec)).into_response()),
        Err(err) => Err(err.into()),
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
    Db(ref pool): Db,
    Path(group_id): Path<Uuid>,
    Json(payload): Json<SplitBillPayload>,
) -> Result<Response, ApiError> {
    match calculate_billing_group_split(pool, group_id, payload.total_amount).await {
        Ok(splits) => Ok((StatusCode::OK, Json(splits)).into_response()),
        Err(err) => Err(err.into()),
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
    Db(ref pool): Db,
    Json(payload): Json<CreatePromoPayload>,
) -> Result<Response, ApiError> {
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
        Ok(rec) => Ok((StatusCode::CREATED, Json(rec)).into_response()),
        Err(err) => Err(err.into()),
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
    Db(ref pool): Db,
    Path(subscription_id): Path<Uuid>,
    Json(payload): Json<AssignPromoPayload>,
) -> Result<Response, ApiError> {
    match assign_promo_to_subscription(pool, subscription_id, &payload.promo_code).await {
        Ok(id) => Ok((
            StatusCode::CREATED,
            Json(json!({ "subscription_promo_id": id })),
        )
            .into_response()),
        Err(err) => Err(err.into()),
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
    Db(ref pool): Db,
    Path(subscription_promo_id): Path<Uuid>,
    Json(payload): Json<ApplyPromoCyclePayload>,
) -> Result<Response, ApiError> {
    match apply_subscription_promo_for_cycle(pool, subscription_promo_id, payload.base_amount).await
    {
        Ok(outcome) => Ok((StatusCode::OK, Json(outcome)).into_response()),
        Err(err) => Err(err.into()),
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
    Db(ref pool): Db,
    Json(payload): Json<CreateAutodebitPayload>,
) -> Result<Response, ApiError> {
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
        Ok(rec) => Ok((StatusCode::CREATED, Json(rec)).into_response()),
        Err(err) => Err(err.into()),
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
    Db(ref pool): Db,
    Extension(auth): Extension<AuthContext>,
    Json(payload): Json<ImportBankStatementPayload>,
) -> Result<Response, ApiError> {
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
        Ok(outcome) => Ok((StatusCode::CREATED, Json(outcome)).into_response()),
        Err(err) => Err(err.into()),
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
    Db(ref pool): Db,
    Extension(auth): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Path(line_id): Path<Uuid>,
) -> Result<Response, ApiError> {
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
            Ok((StatusCode::OK, Json(line)).into_response())
        }
        Err(err) => Err(err.into()),
    }
}

pub(crate) fn router(state: &AppState) -> axum::Router<AppState> {
    use crate::rbac::require_permission;
    use axum::routing::post;
    axum::Router::new()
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
