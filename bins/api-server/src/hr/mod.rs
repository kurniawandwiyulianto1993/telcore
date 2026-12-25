use axum::{
    extract::Query,
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use chrono::NaiveDate;
use rust_decimal::Decimal;
use serde::Deserialize;
use serde_json::json;
use telcore_db::hr::{
    create_employee, get_monthly_payroll_recap, record_employee_attendance,
    schedule_employee_shift, CreateEmployeeInput, CreateShiftScheduleInput, RecordAttendanceInput,
};

use uuid::Uuid;

use crate::{ApiError, AppState, Db};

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
    path = "/api/v1/hr/employees",
    tag = "Accounting & HR",
    security(("BearerAuth" = [])),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Create employee", body = serde_json::Value)
    )
)]
pub(crate) async fn create_employee_handler(
    Db(pool): Db,
    Json(payload): Json<CreateEmployeePayload>,
) -> Result<Response, ApiError> {
    match create_employee(
        &pool,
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
        Ok(rec) => Ok((StatusCode::CREATED, Json(rec)).into_response()),
        Err(err) => Err(err.into()),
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
    Db(pool): Db,
    Json(payload): Json<CreateShiftPayload>,
) -> Result<Response, ApiError> {
    match schedule_employee_shift(
        &pool,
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
        Ok(id) => Ok((StatusCode::CREATED, Json(json!({ "shift_id": id }))).into_response()),
        Err(err) => Err(err.into()),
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
    Db(pool): Db,
    Json(payload): Json<RecordAttendancePayload>,
) -> Result<Response, ApiError> {
    match record_employee_attendance(
        &pool,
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
        Ok(id) => Ok((StatusCode::CREATED, Json(json!({ "attendance_id": id }))).into_response()),
        Err(err) => Err(err.into()),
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
    Db(pool): Db,
    Query(query): Query<PayrollRecapQuery>,
) -> Result<Response, ApiError> {
    match get_monthly_payroll_recap(&pool, query.start_date, query.end_date).await {
        Ok(rows) => Ok((StatusCode::OK, Json(rows)).into_response()),
        Err(err) => Err(err.into()),
    }
}

pub(crate) fn router(state: &AppState) -> axum::Router<AppState> {
    use crate::rbac::require_permission;
    use axum::routing::{get, post};
    axum::Router::new()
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
