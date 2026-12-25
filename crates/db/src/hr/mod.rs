use chrono::NaiveDate;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use telcore_core::{calculate_employee_payroll_input, PayrollRecapInput, PayrollRecapSummary};
use uuid::Uuid;

use crate::DbError;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateEmployeeInput {
    pub employee_code: String,
    pub user_id: Option<Uuid>,
    pub full_name: String,
    pub department: String,
    pub role_title: String,
    pub base_salary: Decimal,
    pub hourly_overtime_rate: Decimal,
    pub psb_incentive_rate: Decimal,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EmployeeRecord {
    pub id: Uuid,
    pub employee_code: String,
    pub full_name: String,
    pub department: String,
    pub role_title: String,
    pub base_salary: Decimal,
    pub hourly_overtime_rate: Decimal,
    pub psb_incentive_rate: Decimal,
    pub is_active: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateShiftScheduleInput {
    pub employee_id: Uuid,
    pub shift_date: NaiveDate,
    pub shift_code: String,
    pub start_time: String,
    pub end_time: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecordAttendanceInput {
    pub employee_id: Uuid,
    pub shift_schedule_id: Option<Uuid>,
    pub attendance_date: NaiveDate,
    pub status: String,
    pub overtime_hours: Decimal,
    pub psb_installations_count: i32,
    pub notes: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct EmployeePayrollRecapRow {
    pub employee_id: Uuid,
    pub employee_code: String,
    pub full_name: String,
    pub department: String,
    pub days_present: i64,
    pub total_overtime_hours: Decimal,
    pub total_psb_installations: i64,
    pub payroll: PayrollRecapSummary,
}

pub async fn create_employee(
    pool: &PgPool,
    input: CreateEmployeeInput,
) -> Result<EmployeeRecord, DbError> {
    let code = input.employee_code.trim().to_uppercase();
    let dept = input.department.trim().to_ascii_lowercase();
    if code.is_empty()
        || input.full_name.trim().is_empty()
        || !matches!(
            dept.as_str(),
            "noc" | "field_ops" | "finance" | "sales" | "management"
        )
    {
        return Err(DbError::Validation("data karyawan HR tidak valid".into()));
    }
    let full_name = input.full_name.trim();
    let role_title = input.role_title.trim();

    let row = sqlx::query!(
        r#"
        INSERT INTO hr_employees (employee_code, user_id, full_name, department, role_title, base_salary, hourly_overtime_rate, psb_incentive_rate)
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
        RETURNING id, employee_code, full_name, department, role_title, base_salary, hourly_overtime_rate, psb_incentive_rate, is_active
        "#,
        code,
        input.user_id,
        full_name,
        dept,
        role_title,
        input.base_salary,
        input.hourly_overtime_rate,
        input.psb_incentive_rate,
    )
    .fetch_one(pool)
    .await
    .map_err(|e| match &e {
        sqlx::Error::Database(db) if db.is_unique_violation() => {
            DbError::Conflict("employee_code sudah terdaftar".into())
        }
        _ => DbError::Sqlx(e),
    })?;

    Ok(EmployeeRecord {
        id: row.id,
        employee_code: row.employee_code,
        full_name: row.full_name,
        department: row.department,
        role_title: row.role_title,
        base_salary: row.base_salary,
        hourly_overtime_rate: row.hourly_overtime_rate,
        psb_incentive_rate: row.psb_incentive_rate,
        is_active: row.is_active,
    })
}

pub async fn schedule_employee_shift(
    pool: &PgPool,
    input: CreateShiftScheduleInput,
) -> Result<Uuid, DbError> {
    let scode = input.shift_code.trim().to_ascii_lowercase();
    if !matches!(scode.as_str(), "pagi" | "siang" | "malam") {
        return Err(DbError::Validation(
            "shift_code harus pagi, siang, atau malam".into(),
        ));
    }
    let start_time = input.start_time.trim();
    let end_time = input.end_time.trim();
    let id = sqlx::query_scalar!(
        r#"
        INSERT INTO hr_shift_schedules (employee_id, shift_date, shift_code, start_time, end_time)
        VALUES ($1, $2, $3, $4, $5)
        RETURNING id
        "#,
        input.employee_id,
        input.shift_date,
        scode,
        start_time,
        end_time,
    )
    .fetch_one(pool)
    .await?;
    Ok(id)
}

pub async fn record_employee_attendance(
    pool: &PgPool,
    input: RecordAttendanceInput,
) -> Result<Uuid, DbError> {
    let status = input.status.trim().to_ascii_lowercase();
    if !matches!(status.as_str(), "present" | "late" | "absent" | "leave") {
        return Err(DbError::Validation("status absensi tidak valid".into()));
    }
    let notes = input.notes.trim();
    let id = sqlx::query_scalar!(
        r#"
        INSERT INTO hr_attendances (employee_id, shift_schedule_id, attendance_date, status, overtime_hours, psb_installations_count, notes)
        VALUES ($1, $2, $3, $4, $5, $6, $7)
        ON CONFLICT (employee_id, attendance_date)
        DO UPDATE SET status = EXCLUDED.status, overtime_hours = EXCLUDED.overtime_hours,
                      psb_installations_count = EXCLUDED.psb_installations_count, notes = EXCLUDED.notes
        RETURNING id
        "#,
        input.employee_id,
        input.shift_schedule_id,
        input.attendance_date,
        status,
        input.overtime_hours,
        input.psb_installations_count,
        notes,
    )
    .fetch_one(pool)
    .await?;
    Ok(id)
}

pub async fn get_monthly_payroll_recap(
    pool: &PgPool,
    start_date: NaiveDate,
    end_date: NaiveDate,
) -> Result<Vec<EmployeePayrollRecapRow>, DbError> {
    let rows = sqlx::query!(
        r#"
        SELECT e.id, e.employee_code, e.full_name, e.department,
               e.base_salary, e.hourly_overtime_rate, e.psb_incentive_rate,
               COUNT(a.id) FILTER (WHERE a.status IN ('present', 'late'))::bigint AS "days_present!",
               COALESCE(SUM(a.overtime_hours), 0) AS "total_overtime_hours!",
               COALESCE(SUM(a.psb_installations_count), 0)::bigint AS "total_psb_installations!"
        FROM hr_employees e
        LEFT JOIN hr_attendances a
            ON a.employee_id = e.id AND a.attendance_date BETWEEN $1 AND $2
        WHERE e.is_active = TRUE
        GROUP BY e.id, e.employee_code, e.full_name, e.department,
                 e.base_salary, e.hourly_overtime_rate, e.psb_incentive_rate
        ORDER BY e.employee_code ASC
        "#,
        start_date,
        end_date,
    )
    .fetch_all(pool)
    .await?;

    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        let overtime_hours: Decimal = r.total_overtime_hours;
        let psb_count: i64 = r.total_psb_installations;
        let payroll = calculate_employee_payroll_input(&PayrollRecapInput {
            base_salary: r.base_salary,
            overtime_hours,
            hourly_overtime_rate: r.hourly_overtime_rate,
            psb_installations_count: psb_count as i32,
            psb_incentive_rate: r.psb_incentive_rate,
        })
        .map_err(|e| DbError::Validation(e.to_string()))?;

        out.push(EmployeePayrollRecapRow {
            employee_id: r.id,
            employee_code: r.employee_code,
            full_name: r.full_name,
            department: r.department,
            days_present: r.days_present,
            total_overtime_hours: overtime_hours,
            total_psb_installations: psb_count,
            payroll,
        });
    }
    Ok(out)
}
