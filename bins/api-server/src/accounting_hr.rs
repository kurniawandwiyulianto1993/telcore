use axum::{
    extract::{Extension, Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use chrono::NaiveDate;
use rust_decimal::Decimal;
use serde::Deserialize;
use serde_json::json;
use telcore_core::{AuthContext, ManualJournalLineInput, TraceId};
use telcore_db::{
    accounting_hr::{
        close_accounting_period, create_ap_bill, create_employee, get_financial_statements,
        get_monthly_payroll_recap, pay_ap_bill, post_manual_journal, record_employee_attendance,
        register_fixed_asset, run_monthly_depreciation, schedule_employee_shift, CreateApBillInput,
        CreateEmployeeInput, CreateShiftScheduleInput, PostManualJournalInput,
        RecordAttendanceInput, RegisterFixedAssetInput,
    },
    audit::{AuditRepo, NewAuditLog},
};
use uuid::Uuid;

use crate::{map_db_error, require_db, AppState};

#[derive(Debug, Deserialize)]
pub(crate) struct PostManualJournalPayload {
    pub entry_number: String,
    pub entry_date: NaiveDate,
    pub description: String,
    pub lines: Vec<ManualJournalLineInput>,
    pub idempotency_key: String,
}

#[derive(Debug, Deserialize)]
pub(crate) struct ClosePeriodPayload {
    pub period_ym: String,
    pub start_date: NaiveDate,
    pub end_date: NaiveDate,
}

#[derive(Debug, Deserialize)]
pub(crate) struct FinancialStatementsQuery {
    pub as_of_date: Option<NaiveDate>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct CreateApBillPayload {
    pub bill_number: String,
    pub vendor_name: String,
    pub expense_account_code: String,
    pub bill_date: NaiveDate,
    pub due_date: NaiveDate,
    pub amount: Decimal,
}

#[derive(Debug, Deserialize)]
pub(crate) struct PayApBillPayload {
    pub payment_date: NaiveDate,
}

#[derive(Debug, Deserialize)]
pub(crate) struct RegisterFixedAssetPayload {
    pub asset_code: String,
    pub name: String,
    pub asset_category: String,
    pub acquisition_date: NaiveDate,
    pub acquisition_cost: Decimal,
    #[serde(default)]
    pub salvage_value: Decimal,
    pub useful_life_months: i32,
}

#[derive(Debug, Deserialize)]
pub(crate) struct RunDepreciationPayload {
    pub period_ym: String,
    pub depreciation_date: NaiveDate,
}

#[derive(Debug, Deserialize)]
pub(crate) struct CreateEmployeePayload {
    pub employee_code: String,
    pub user_id: Option<Uuid>,
    pub full_name: String,
    pub department: String,
    pub role_title: String,
    pub base_salary: Decimal,
    #[serde(default)]
    pub hourly_overtime_rate: Decimal,
    #[serde(default)]
    pub psb_incentive_rate: Decimal,
}

#[derive(Debug, Deserialize)]
pub(crate) struct CreateShiftPayload {
    pub employee_id: Uuid,
    pub shift_date: NaiveDate,
    pub shift_code: String,
    pub start_time: String,
    pub end_time: String,
}

#[derive(Debug, Deserialize)]
pub(crate) struct RecordAttendancePayload {
    pub employee_id: Uuid,
    pub shift_schedule_id: Option<Uuid>,
    pub attendance_date: NaiveDate,
    pub status: String,
    #[serde(default)]
    pub overtime_hours: Decimal,
    #[serde(default)]
    pub psb_installations_count: i32,
    #[serde(default)]
    pub notes: String,
}

#[derive(Debug, Deserialize)]
pub(crate) struct PayrollRecapQuery {
    pub start_date: NaiveDate,
    pub end_date: NaiveDate,
}

#[utoipa::path(
    post,
    path = "/api/v1/accounting/manual-journals",
    tag = "Accounting & HR",
    security(("BearerAuth" = [])),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Post manual journal", body = serde_json::Value)
    )
)]
pub(crate) async fn post_manual_journal_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Json(payload): Json<PostManualJournalPayload>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let entry_number = payload.entry_number.clone();
    match post_manual_journal(
        pool,
        PostManualJournalInput {
            entry_number: payload.entry_number,
            entry_date: payload.entry_date,
            description: payload.description,
            lines: payload.lines,
            idempotency_key: payload.idempotency_key,
        },
    )
    .await
    {
        Ok(id) => {
            let _ = AuditRepo::append(
                pool,
                NewAuditLog {
                    actor_id: Some(auth.user_id),
                    actor_username: Some(auth.username),
                    branch_id: None,
                    action: "accounting.manual_journal_posted".into(),
                    resource_type: "journal_entry".into(),
                    resource_id: id.to_string(),
                    ip_address: None,
                    request_id: trace_id.as_str().to_string(),
                    before_payload: None,
                    after_payload: Some(json!({ "entry_number": entry_number })),
                },
            )
            .await;
            (StatusCode::CREATED, Json(json!({ "journal_entry_id": id }))).into_response()
        }
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/accounting/periods/close",
    tag = "Accounting & HR",
    security(("BearerAuth" = [])),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Close accounting period", body = serde_json::Value)
    )
)]
pub(crate) async fn close_accounting_period_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Json(payload): Json<ClosePeriodPayload>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match close_accounting_period(
        pool,
        &payload.period_ym,
        payload.start_date,
        payload.end_date,
        Some(auth.user_id),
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
                    action: "accounting.period_closed".into(),
                    resource_type: "accounting_period".into(),
                    resource_id: rec.id.to_string(),
                    ip_address: None,
                    request_id: trace_id.as_str().to_string(),
                    before_payload: None,
                    after_payload: Some(json!({ "period_ym": rec.period_ym })),
                },
            )
            .await;
            (StatusCode::OK, Json(rec)).into_response()
        }
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/accounting/financial-statements",
    tag = "Accounting & HR",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "Get financial statements", body = telcore_core::FinancialStatements)
    )
)]
pub(crate) async fn get_financial_statements_handler(
    State(state): State<AppState>,
    Query(query): Query<FinancialStatementsQuery>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match get_financial_statements(pool, query.as_of_date).await {
        Ok(st) => (StatusCode::OK, Json(st)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/accounting/ap-bills",
    tag = "Accounting & HR",
    security(("BearerAuth" = [])),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Create ap bill", body = serde_json::Value)
    )
)]
pub(crate) async fn create_ap_bill_handler(
    State(state): State<AppState>,
    Json(payload): Json<CreateApBillPayload>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match create_ap_bill(
        pool,
        CreateApBillInput {
            bill_number: payload.bill_number,
            vendor_name: payload.vendor_name,
            expense_account_code: payload.expense_account_code,
            bill_date: payload.bill_date,
            due_date: payload.due_date,
            amount: payload.amount,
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
    path = "/api/v1/accounting/ap-bills/{id}/pay",
    tag = "Accounting & HR",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "id")),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Pay ap bill", body = serde_json::Value)
    )
)]
pub(crate) async fn pay_ap_bill_handler(
    State(state): State<AppState>,
    Path(bill_id): Path<Uuid>,
    Json(payload): Json<PayApBillPayload>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match pay_ap_bill(pool, bill_id, payload.payment_date).await {
        Ok(rec) => (StatusCode::OK, Json(rec)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/accounting/fixed-assets",
    tag = "Accounting & HR",
    security(("BearerAuth" = [])),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Register fixed asset", body = serde_json::Value)
    )
)]
pub(crate) async fn register_fixed_asset_handler(
    State(state): State<AppState>,
    Json(payload): Json<RegisterFixedAssetPayload>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match register_fixed_asset(
        pool,
        RegisterFixedAssetInput {
            asset_code: payload.asset_code,
            name: payload.name,
            asset_category: payload.asset_category,
            acquisition_date: payload.acquisition_date,
            acquisition_cost: payload.acquisition_cost,
            salvage_value: payload.salvage_value,
            useful_life_months: payload.useful_life_months,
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
    path = "/api/v1/accounting/fixed-assets/depreciate",
    tag = "Accounting & HR",
    security(("BearerAuth" = [])),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Run monthly depreciation", body = serde_json::Value)
    )
)]
pub(crate) async fn run_monthly_depreciation_handler(
    State(state): State<AppState>,
    Json(payload): Json<RunDepreciationPayload>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match run_monthly_depreciation(pool, &payload.period_ym, payload.depreciation_date).await {
        Ok(summary) => (StatusCode::OK, Json(summary)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/hr/employees",
    tag = "Accounting & HR",
    security(("BearerAuth" = [])),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Create employee", body = serde_json::Value)
    )
)]
pub(crate) async fn create_employee_handler(
    State(state): State<AppState>,
    Json(payload): Json<CreateEmployeePayload>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match create_employee(
        pool,
        CreateEmployeeInput {
            employee_code: payload.employee_code,
            user_id: payload.user_id,
            full_name: payload.full_name,
            department: payload.department,
            role_title: payload.role_title,
            base_salary: payload.base_salary,
            hourly_overtime_rate: payload.hourly_overtime_rate,
            psb_incentive_rate: payload.psb_incentive_rate,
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
    path = "/api/v1/hr/shifts",
    tag = "Accounting & HR",
    security(("BearerAuth" = [])),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Schedule employee shift", body = serde_json::Value)
    )
)]
pub(crate) async fn schedule_employee_shift_handler(
    State(state): State<AppState>,
    Json(payload): Json<CreateShiftPayload>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match schedule_employee_shift(
        pool,
        CreateShiftScheduleInput {
            employee_id: payload.employee_id,
            shift_date: payload.shift_date,
            shift_code: payload.shift_code,
            start_time: payload.start_time,
            end_time: payload.end_time,
        },
    )
    .await
    {
        Ok(id) => (StatusCode::CREATED, Json(json!({ "shift_id": id }))).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/hr/attendances",
    tag = "Accounting & HR",
    security(("BearerAuth" = [])),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Record employee attendance", body = serde_json::Value)
    )
)]
pub(crate) async fn record_employee_attendance_handler(
    State(state): State<AppState>,
    Json(payload): Json<RecordAttendancePayload>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match record_employee_attendance(
        pool,
        RecordAttendanceInput {
            employee_id: payload.employee_id,
            shift_schedule_id: payload.shift_schedule_id,
            attendance_date: payload.attendance_date,
            status: payload.status,
            overtime_hours: payload.overtime_hours,
            psb_installations_count: payload.psb_installations_count,
            notes: payload.notes,
        },
    )
    .await
    {
        Ok(id) => (StatusCode::CREATED, Json(json!({ "attendance_id": id }))).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/hr/payroll-recap",
    tag = "Accounting & HR",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "Get payroll recap", body = Vec<telcore_db::hr::EmployeePayrollRecapRow>)
    )
)]
pub(crate) async fn get_payroll_recap_handler(
    State(state): State<AppState>,
    Query(query): Query<PayrollRecapQuery>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match get_monthly_payroll_recap(pool, query.start_date, query.end_date).await {
        Ok(rows) => (StatusCode::OK, Json(rows)).into_response(),
        Err(err) => map_db_error(err),
    }
}

pub(crate) fn router(state: &AppState) -> axum::Router<AppState> {
    use crate::rbac::require_permission;
    use axum::routing::{get, post};
    axum::Router::new()
        .route(
            "/api/v1/accounting/manual-journals",
            require_permission(post(post_manual_journal_handler), state, "accounting:write"),
        )
        .route(
            "/api/v1/accounting/periods/close",
            require_permission(
                post(close_accounting_period_handler),
                state,
                "accounting:write",
            ),
        )
        .route(
            "/api/v1/accounting/financial-statements",
            require_permission(
                get(get_financial_statements_handler),
                state,
                "accounting:read",
            ),
        )
        .route(
            "/api/v1/accounting/ap-bills",
            require_permission(post(create_ap_bill_handler), state, "accounting:write"),
        )
        .route(
            "/api/v1/accounting/ap-bills/{id}/pay",
            require_permission(post(pay_ap_bill_handler), state, "accounting:write"),
        )
        .route(
            "/api/v1/accounting/fixed-assets",
            require_permission(
                post(register_fixed_asset_handler),
                state,
                "accounting:write",
            ),
        )
        .route(
            "/api/v1/accounting/fixed-assets/depreciate",
            require_permission(
                post(run_monthly_depreciation_handler),
                state,
                "accounting:write",
            ),
        )
        .route(
            "/api/v1/hr/employees",
            require_permission(post(create_employee_handler), state, "hr:write"),
        )
        .route(
            "/api/v1/hr/shifts",
            require_permission(post(schedule_employee_shift_handler), state, "hr:write"),
        )
        .route(
            "/api/v1/hr/attendances",
            require_permission(post(record_employee_attendance_handler), state, "hr:write"),
        )
        .route(
            "/api/v1/hr/payroll-recap",
            require_permission(get(get_payroll_recap_handler), state, "hr:read"),
        )
}
