use axum::{
    body::Bytes,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Extension, Json, Router,
};
use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use telcore_core::{verify_webhook_signature, AuthContext, PaymentChannel, TraceId};
use telcore_db::{
    audit::{AuditRepo, NewAuditLog},
    payments::{
        CreateManualPaymentInput, CreatePaymentChannelInput, CustomerDepositLedgerRecord,
        GatewayWebhookSettlementInput, PaymentRepo, VerifyManualPaymentInput,
    },
};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{error_response, map_db_error, rbac::require_permission, require_db, AppState};

pub(crate) fn public_router() -> Router<AppState> {
    Router::new().route("/api/v1/webhooks/payments", post(payment_webhook_handler))
}

pub(crate) fn protected_router(state: &AppState) -> Router<AppState> {
    Router::new()
        .route(
            "/api/v1/invoices/{id}/payment-channels",
            require_permission(post(create_payment_channel_handler), state, "payment:write"),
        )
        .route(
            "/api/v1/invoices/{id}/manual-payments",
            require_permission(post(create_manual_payment_handler), state, "payment:write"),
        )
        .route(
            "/api/v1/payments/{id}/verify",
            require_permission(post(verify_manual_payment_handler), state, "payment:verify"),
        )
        .route(
            "/api/v1/customers/{id}/deposit",
            require_permission(get(get_customer_deposit_handler), state, "payment:read"),
        )
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CreatePaymentChannelRequest {
    pub channel: String,
    pub bank_code: Option<String>,
    pub provider: String,
    pub expires_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct PaymentWebhookPayload {
    pub invoice_id: Uuid,
    pub channel: String,
    pub amount: Decimal,
    pub currency: String,
    pub idempotency_key: String,
    pub external_reference: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateManualPaymentRequest {
    pub amount: Decimal,
    pub currency: String,
    pub bank_name: String,
    pub external_reference: Option<String>,
    pub proof_storage_key: String,
    pub idempotency_key: String,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct VerifyManualPaymentRequest {
    pub approve: bool,
    pub notes: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct CustomerDepositResponse {
    pub customer_id: Uuid,
    pub balance: Decimal,
    pub ledger: Vec<CustomerDepositLedgerRecord>,
}

#[utoipa::path(
    post,
    path = "/api/v1/invoices/{id}/payment-channels",
    tag = "Payments",
    security(("BearerAuth" = [])),
    params(("id" = Uuid, Path, description = "Invoice UUID")),
    request_body = CreatePaymentChannelRequest,
    responses(
        (status = 201, description = "Payment channel created", body = serde_json::Value),
        (status = 400, description = "Invalid payment channel request", body = crate::ErrorBody)
    )
)]
pub(crate) async fn create_payment_channel_handler(
    State(state): State<AppState>,
    Path(invoice_id): Path<Uuid>,
    Json(payload): Json<CreatePaymentChannelRequest>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    let channel = match PaymentChannel::parse(&payload.channel) {
        Ok(c) => c,
        Err(err) => return error_response(StatusCode::BAD_REQUEST, err.to_string()),
    };

    match PaymentRepo::upsert_payment_channel(
        pool,
        CreatePaymentChannelInput {
            invoice_id,
            channel,
            bank_code: payload.bank_code,
            provider: payload.provider,
            expires_at: payload.expires_at,
        },
    )
    .await
    {
        Ok(record) => (StatusCode::CREATED, Json(record)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/webhooks/payments",
    tag = "Payments",
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Payment webhook", body = serde_json::Value)
    )
)]
pub(crate) async fn payment_webhook_handler(
    State(state): State<AppState>,
    Extension(trace_id): Extension<TraceId>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(secret) = state.payment_webhook_secret.as_ref() else {
        return error_response(
            StatusCode::SERVICE_UNAVAILABLE,
            "payment webhook secret not configured",
        );
    };

    let Some(signature) = headers
        .get("x-payment-signature")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return error_response(
            StatusCode::UNAUTHORIZED,
            "missing payment webhook signature",
        );
    };

    if !verify_webhook_signature(secret, &body, signature) {
        return error_response(
            StatusCode::UNAUTHORIZED,
            "invalid payment webhook signature",
        );
    }

    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    let payload: PaymentWebhookPayload = match serde_json::from_slice(&body) {
        Ok(p) => p,
        Err(err) => {
            return error_response(
                StatusCode::BAD_REQUEST,
                format!("invalid webhook JSON payload: {err}"),
            );
        }
    };

    let channel = match PaymentChannel::parse(&payload.channel) {
        Ok(c) => c,
        Err(err) => return error_response(StatusCode::BAD_REQUEST, err.to_string()),
    };

    match PaymentRepo::settle_gateway_payment(
        pool,
        GatewayWebhookSettlementInput {
            invoice_id: payload.invoice_id,
            channel,
            amount: payload.amount,
            currency: payload.currency,
            idempotency_key: payload.idempotency_key,
            external_reference: payload.external_reference,
            trace_id: trace_id.as_str().to_string(),
        },
    )
    .await
    {
        Ok(res) => (StatusCode::OK, Json(res)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/invoices/{id}/manual-payments",
    tag = "Payments",
    security(("BearerAuth" = [])),
    params(("id" = Uuid, Path, description = "Invoice UUID")),
    request_body = CreateManualPaymentRequest,
    responses(
        (status = 201, description = "Manual payment recorded", body = telcore_db::payments::PaymentRecord),
        (status = 400, description = "Invalid manual payment request", body = crate::ErrorBody)
    )
)]
pub(crate) async fn create_manual_payment_handler(
    State(state): State<AppState>,
    Path(invoice_id): Path<Uuid>,
    Json(payload): Json<CreateManualPaymentRequest>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    match PaymentRepo::create_manual_payment(
        pool,
        CreateManualPaymentInput {
            invoice_id,
            amount: payload.amount,
            currency: payload.currency,
            bank_name: payload.bank_name,
            external_reference: payload.external_reference,
            proof_storage_key: payload.proof_storage_key,
            idempotency_key: payload.idempotency_key,
        },
    )
    .await
    {
        Ok(record) => (StatusCode::CREATED, Json(record)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/payments/{id}/verify",
    tag = "Payments",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "Payment UUID")),
    responses(
        (status = 200, description = "Verify manual payment", body = telcore_db::payments::PaymentReconciliationResult)
    )
)]
pub(crate) async fn verify_manual_payment_handler(
    State(state): State<AppState>,
    Extension(auth_ctx): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Path(payment_id): Path<Uuid>,
    Json(payload): Json<VerifyManualPaymentRequest>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    let res = match PaymentRepo::verify_manual_payment(
        pool,
        VerifyManualPaymentInput {
            payment_id,
            approve: payload.approve,
            verified_by: auth_ctx.user_id,
            notes: payload.notes,
            trace_id: trace_id.as_str().to_string(),
        },
    )
    .await
    {
        Ok(r) => r,
        Err(err) => return map_db_error(err),
    };

    let action = if payload.approve {
        "payment.manual_approved"
    } else {
        "payment.manual_rejected"
    };
    let _ = AuditRepo::append(
        pool,
        NewAuditLog {
            actor_id: Some(auth_ctx.user_id),
            actor_username: Some(auth_ctx.username),
            branch_id: None,
            action: action.to_string(),
            resource_type: "payment".to_string(),
            resource_id: payment_id.to_string(),
            ip_address: None,
            request_id: trace_id.as_str().to_string(),
            before_payload: None,
            after_payload: serde_json::to_value(&res).ok(),
        },
    )
    .await;

    (StatusCode::OK, Json(res)).into_response()
}

#[utoipa::path(
    get,
    path = "/api/v1/customers/{id}/deposit",
    tag = "Payments",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "id")),
    responses(
        (status = 200, description = "Get customer deposit", body = serde_json::Value)
    )
)]
pub(crate) async fn get_customer_deposit_handler(
    State(state): State<AppState>,
    Path(customer_id): Path<Uuid>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    let balance = match PaymentRepo::get_customer_deposit_balance(pool, customer_id).await {
        Ok(b) => b,
        Err(err) => return map_db_error(err),
    };
    let ledger = match PaymentRepo::list_customer_deposit_ledger(pool, customer_id).await {
        Ok(l) => l,
        Err(err) => return map_db_error(err),
    };

    (
        StatusCode::OK,
        Json(CustomerDepositResponse {
            customer_id,
            balance,
            ledger,
        }),
    )
        .into_response()
}
