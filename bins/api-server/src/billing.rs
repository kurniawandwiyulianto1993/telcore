use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
    Extension, Json, Router,
};
use chrono::NaiveDate;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use telcore_core::{
    calculate_invoice_draft, calculate_sla_restitution, resolve_billing_period, AdjustmentType,
    AuthContext, Currency, DppMode, SlaRestitutionInput, TaxMode, TraceId,
};
use telcore_db::{
    adjustments_tax::{
        AdjustmentRepo, CreateAdjustmentInput, DecideAdjustmentInput, TaxConfigRepo,
        UpsertTaxConfigInput,
    },
    audit::{AuditRepo, NewAuditLog},
    billing::BillingRepo,
};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{error_response, map_db_error, rbac::require_permission, require_db, AppState};

pub(crate) fn router(state: &AppState) -> Router<AppState> {
    Router::new()
        .route(
            "/api/v1/tax-configs/active",
            require_permission(get(get_active_tax_config_handler), state, "tax:read"),
        )
        .route(
            "/api/v1/tax-configs",
            require_permission(post(upsert_tax_config_handler), state, "tax:write"),
        )
        .route(
            "/api/v1/invoices/{id}/adjustments",
            require_permission(
                post(create_billing_adjustment_handler),
                state,
                "adjustment:write",
            ),
        )
        .route(
            "/api/v1/invoices/{id}/receivable",
            require_permission(
                get(get_invoice_receivable_handler),
                state,
                "adjustment:read",
            ),
        )
        .route(
            "/api/v1/adjustments/{id}/decision",
            require_permission(
                post(decide_billing_adjustment_handler),
                state,
                "adjustment:approve",
            ),
        )
        .route(
            "/api/v1/tax/coretax-export",
            require_permission(get(export_coretax_handler), state, "tax:export"),
        )
        .route(
            "/api/v1/billing/runs",
            require_permission(post(run_billing_handler), state, "billing:run"),
        )
        .route(
            "/api/v1/invoices",
            require_permission(get(list_invoices_handler), state, "billing:read"),
        )
}

#[derive(Debug, Deserialize)]
pub struct UpsertTaxConfigRequest {
    pub code: String,
    pub name: String,
    pub tax_mode: String,
    pub dpp_mode: String,
    pub vat_rate: Decimal,
    pub dpp_numerator: i32,
    pub dpp_denominator: i32,
    pub credit_note_approval_threshold: Decimal,
    pub seller_npwp: String,
    pub seller_name: String,
    pub effective_from: NaiveDate,
    pub effective_to: Option<NaiveDate>,
    pub is_active: bool,
}

#[derive(utoipa::ToSchema, Debug, Deserialize)]
pub struct CreateBillingAdjustmentRequest {
    pub adjustment_type: String,
    pub amount: Option<Decimal>,
    pub reason: String,
    pub sla_target_percent: Option<Decimal>,
    pub sla_downtime_minutes: Option<i32>,
    pub sla_period_minutes: Option<i32>,
    pub sla_mrc_amount: Option<Decimal>,
    pub idempotency_key: String,
}

#[derive(Debug, Deserialize)]
pub struct DecideAdjustmentRequest {
    pub approve: bool,
    pub notes: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct CoretaxExportQuery {
    pub period: String,
    pub tax_config_code: Option<String>,
}

#[utoipa::path(
    get,
    path = "/api/v1/tax-configs/active",
    tag = "Billing",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "Get active tax config", body = serde_json::Value)
    )
)]
pub(crate) async fn get_active_tax_config_handler(State(state): State<AppState>) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match TaxConfigRepo::get_active(pool).await {
        Ok(cfg) => (StatusCode::OK, Json(cfg)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/tax-configs",
    tag = "Billing",
    security(("BearerAuth" = [])),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Upsert tax config", body = serde_json::Value)
    )
)]
pub(crate) async fn upsert_tax_config_handler(
    State(state): State<AppState>,
    Extension(auth_ctx): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Json(payload): Json<UpsertTaxConfigRequest>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    let tax_mode = match TaxMode::parse(&payload.tax_mode) {
        Ok(m) => m,
        Err(err) => return error_response(StatusCode::BAD_REQUEST, err.to_string()),
    };
    let dpp_mode = match DppMode::parse(&payload.dpp_mode) {
        Ok(m) => m,
        Err(err) => return error_response(StatusCode::BAD_REQUEST, err.to_string()),
    };

    let record = match TaxConfigRepo::upsert_config(
        pool,
        UpsertTaxConfigInput {
            code: payload.code,
            name: payload.name,
            tax_mode,
            dpp_mode,
            vat_rate: payload.vat_rate,
            dpp_numerator: payload.dpp_numerator,
            dpp_denominator: payload.dpp_denominator,
            credit_note_approval_threshold: payload.credit_note_approval_threshold,
            seller_npwp: payload.seller_npwp,
            seller_name: payload.seller_name,
            effective_from: payload.effective_from,
            effective_to: payload.effective_to,
            is_active: payload.is_active,
        },
    )
    .await
    {
        Ok(r) => r,
        Err(err) => return map_db_error(err),
    };

    let _ = AuditRepo::append(
        pool,
        NewAuditLog {
            actor_id: Some(auth_ctx.user_id),
            actor_username: Some(auth_ctx.username),
            branch_id: None,
            action: "tax_config.upserted".to_string(),
            resource_type: "tax_configuration".to_string(),
            resource_id: record.id.to_string(),
            ip_address: None,
            request_id: trace_id.as_str().to_string(),
            before_payload: None,
            after_payload: serde_json::to_value(&record).ok(),
        },
    )
    .await;

    (StatusCode::CREATED, Json(record)).into_response()
}

#[utoipa::path(
    post,
    path = "/api/v1/invoices/{id}/adjustments",
    tag = "Billing",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "Invoice UUID")),
    responses(
        (status = 200, description = "Create billing adjustment", body = serde_json::Value)
    )
)]
pub(crate) async fn create_billing_adjustment_handler(
    State(state): State<AppState>,
    Extension(auth_ctx): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Path(invoice_id): Path<Uuid>,
    Json(payload): Json<CreateBillingAdjustmentRequest>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    let adjustment_type = match AdjustmentType::parse(&payload.adjustment_type) {
        Ok(t) => t,
        Err(err) => return error_response(StatusCode::BAD_REQUEST, err.to_string()),
    };

    let resolved_amount = match payload.amount {
        Some(a) => a,
        None if adjustment_type == AdjustmentType::SlaRestitution => {
            let (Some(mrc), Some(target), Some(downtime), Some(period)) = (
                payload.sla_mrc_amount,
                payload.sla_target_percent,
                payload.sla_downtime_minutes,
                payload.sla_period_minutes,
            ) else {
                return error_response(
                    StatusCode::BAD_REQUEST,
                    "sla_restitution requires either amount or sla_mrc_amount + sla_target_percent + sla_downtime_minutes + sla_period_minutes",
                );
            };
            if downtime < 0 || period <= 0 {
                return error_response(
                    StatusCode::BAD_REQUEST,
                    "invalid SLA downtime or period minutes",
                );
            }
            match calculate_sla_restitution(&SlaRestitutionInput {
                mrc_amount: mrc,
                currency: Currency::IDR,
                sla_target_percent: target,
                downtime_minutes: downtime as u32,
                period_total_minutes: period as u32,
            }) {
                Ok(calc) => calc.restitution_amount,
                Err(err) => return error_response(StatusCode::BAD_REQUEST, err.to_string()),
            }
        }
        None => {
            return error_response(StatusCode::BAD_REQUEST, "amount is required");
        }
    };

    let record = match AdjustmentRepo::create_adjustment(
        pool,
        CreateAdjustmentInput {
            invoice_id,
            adjustment_type,
            amount: resolved_amount,
            reason: payload.reason,
            sla_target_percent: payload.sla_target_percent,
            sla_downtime_minutes: payload.sla_downtime_minutes,
            sla_period_minutes: payload.sla_period_minutes,
            idempotency_key: payload.idempotency_key,
            created_by: Some(auth_ctx.user_id),
            trace_id: trace_id.as_str().to_string(),
        },
    )
    .await
    {
        Ok(r) => r,
        Err(err) => return map_db_error(err),
    };

    let _ = AuditRepo::append(
        pool,
        NewAuditLog {
            actor_id: Some(auth_ctx.user_id),
            actor_username: Some(auth_ctx.username),
            branch_id: None,
            action: "billing_adjustment.created".to_string(),
            resource_type: "billing_adjustment".to_string(),
            resource_id: record.id.to_string(),
            ip_address: None,
            request_id: trace_id.as_str().to_string(),
            before_payload: None,
            after_payload: serde_json::to_value(&record).ok(),
        },
    )
    .await;

    (StatusCode::CREATED, Json(record)).into_response()
}

#[utoipa::path(
    get,
    path = "/api/v1/invoices/{id}/receivable",
    tag = "Billing",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "id")),
    responses(
        (status = 200, description = "Get invoice receivable", body = serde_json::Value)
    )
)]
pub(crate) async fn get_invoice_receivable_handler(
    State(state): State<AppState>,
    Path(invoice_id): Path<Uuid>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    match AdjustmentRepo::get_invoice_receivable_summary(pool, invoice_id).await {
        Ok(summary) => (StatusCode::OK, Json(summary)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/adjustments/{id}/decision",
    tag = "Billing",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "id")),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Decide billing adjustment", body = serde_json::Value)
    )
)]
pub(crate) async fn decide_billing_adjustment_handler(
    State(state): State<AppState>,
    Extension(auth_ctx): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Path(adjustment_id): Path<Uuid>,
    Json(payload): Json<DecideAdjustmentRequest>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    let record = match AdjustmentRepo::decide_adjustment(
        pool,
        DecideAdjustmentInput {
            adjustment_id,
            approve: payload.approve,
            decided_by: auth_ctx.user_id,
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
        "billing_adjustment.approved"
    } else {
        "billing_adjustment.rejected"
    };
    let _ = AuditRepo::append(
        pool,
        NewAuditLog {
            actor_id: Some(auth_ctx.user_id),
            actor_username: Some(auth_ctx.username),
            branch_id: None,
            action: action.to_string(),
            resource_type: "billing_adjustment".to_string(),
            resource_id: record.id.to_string(),
            ip_address: None,
            request_id: trace_id.as_str().to_string(),
            before_payload: None,
            after_payload: serde_json::to_value(&record).ok(),
        },
    )
    .await;

    (StatusCode::OK, Json(record)).into_response()
}

#[utoipa::path(
    get,
    path = "/api/v1/tax/coretax-export",
    tag = "Billing",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "Export Coretax XML/JSON")
    )
)]
pub(crate) async fn export_coretax_handler(
    State(state): State<AppState>,
    Query(query): Query<CoretaxExportQuery>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    match AdjustmentRepo::generate_coretax_export(
        pool,
        &query.period,
        query.tax_config_code.as_deref(),
    )
    .await
    {
        Ok(export) => (StatusCode::OK, Json(export)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[derive(Debug, Deserialize)]
pub struct ListInvoicesQuery {
    pub limit: Option<i64>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct RunBillingRequest {
    pub run_date: NaiveDate,
    pub due_days: Option<u32>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct RunBillingResponse {
    pub billing_run_id: Uuid,
    pub run_date: NaiveDate,
    pub eligible_count: usize,
    pub created_count: usize,
    pub skipped_duplicate_count: usize,
}

#[utoipa::path(
    get,
    path = "/api/v1/invoices",
    tag = "Billing",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "List invoices", body = Vec<telcore_db::billing::InvoiceRecord>)
    )
)]
pub(crate) async fn list_invoices_handler(
    State(state): State<AppState>,
    Query(query): Query<ListInvoicesQuery>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match BillingRepo::list_invoices(pool, query.limit.unwrap_or(100)).await {
        Ok(rows) => (StatusCode::OK, Json(rows)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/billing/runs",
    tag = "Billing",
    security(("BearerAuth" = [])),
    request_body = RunBillingRequest,
    responses(
        (status = 200, description = "Recurring billing run completed", body = RunBillingResponse),
        (status = 401, description = "Unauthorized", body = crate::ErrorBody)
    )
)]
pub(crate) async fn run_billing_handler(
    State(state): State<AppState>,
    Extension(trace_id): Extension<TraceId>,
    Json(req): Json<RunBillingRequest>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let due_days = req.due_days.unwrap_or(14).clamp(1, 90);
    let run = match BillingRepo::create_billing_run(pool, req.run_date, trace_id.as_str()).await {
        Ok(r) => r,
        Err(err) => return map_db_error(err),
    };

    let mut after_id: Option<Uuid> = None;
    let mut eligible_count: usize = 0;
    let mut created_count: usize = 0;
    let mut skipped_duplicate_count: usize = 0;

    loop {
        let chunk = match BillingRepo::fetch_active_billable_chunk(pool, after_id, 500).await {
            Ok(c) => c,
            Err(err) => {
                let _ = BillingRepo::complete_billing_run(
                    pool,
                    run.id,
                    "failed",
                    eligible_count as i32,
                    created_count as i32,
                    skipped_duplicate_count as i32,
                )
                .await;
                return map_db_error(err);
            }
        };
        if chunk.is_empty() {
            break;
        }
        after_id = chunk.last().map(|item| item.subscription_id);

        let mut drafts = Vec::with_capacity(chunk.len());
        for item in &chunk {
            let period = match resolve_billing_period(
                item.billing_model,
                item.billing_cycle_type,
                item.activation_date,
                req.run_date,
            ) {
                Ok(Some(p)) => p,
                Ok(None) => continue,
                Err(err) => {
                    let _ = BillingRepo::complete_billing_run(
                        pool,
                        run.id,
                        "failed",
                        eligible_count as i32,
                        created_count as i32,
                        skipped_duplicate_count as i32,
                    )
                    .await;
                    return error_response(StatusCode::UNPROCESSABLE_ENTITY, err.to_string());
                }
            };
            match calculate_invoice_draft(item, period, req.run_date, due_days) {
                Ok(draft) => drafts.push(draft),
                Err(err) => {
                    let _ = BillingRepo::complete_billing_run(
                        pool,
                        run.id,
                        "failed",
                        eligible_count as i32,
                        created_count as i32,
                        skipped_duplicate_count as i32,
                    )
                    .await;
                    return error_response(StatusCode::UNPROCESSABLE_ENTITY, err.to_string());
                }
            }
        }
        eligible_count += drafts.len();
        if !drafts.is_empty() {
            match BillingRepo::insert_invoices_batch(pool, run.id, &drafts, trace_id.as_str(), true)
                .await
            {
                Ok(summary) => {
                    created_count += summary.inserted_count;
                    skipped_duplicate_count += summary.skipped_duplicate_count;
                }
                Err(err) => {
                    let _ = BillingRepo::complete_billing_run(
                        pool,
                        run.id,
                        "failed",
                        eligible_count as i32,
                        created_count as i32,
                        skipped_duplicate_count as i32,
                    )
                    .await;
                    return map_db_error(err);
                }
            }
        }
    }

    if let Err(err) = BillingRepo::complete_billing_run(
        pool,
        run.id,
        "completed",
        eligible_count as i32,
        created_count as i32,
        skipped_duplicate_count as i32,
    )
    .await
    {
        return map_db_error(err);
    }

    (
        StatusCode::CREATED,
        Json(RunBillingResponse {
            billing_run_id: run.id,
            run_date: req.run_date,
            eligible_count,
            created_count,
            skipped_duplicate_count,
        }),
    )
        .into_response()
}
