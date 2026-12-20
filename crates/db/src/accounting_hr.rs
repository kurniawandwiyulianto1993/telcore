use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Row};
use telcore_core::{
    build_financial_statements, calculate_employee_payroll_input,
    calculate_monthly_straight_line_depreciation, validate_manual_journal_lines, AccountBalanceRow,
    FinancialStatements, ManualJournalLineInput, PayrollRecapInput, PayrollRecapSummary,
};
use uuid::Uuid;

use crate::DbError;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PostManualJournalInput {
    pub entry_number: String,
    pub entry_date: NaiveDate,
    pub description: String,
    pub lines: Vec<ManualJournalLineInput>,
    pub idempotency_key: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountingPeriodRecord {
    pub id: Uuid,
    pub period_ym: String,
    pub start_date: NaiveDate,
    pub end_date: NaiveDate,
    pub status: String,
    pub closed_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateApBillInput {
    pub bill_number: String,
    pub vendor_name: String,
    pub expense_account_code: String,
    pub bill_date: NaiveDate,
    pub due_date: NaiveDate,
    pub amount: Decimal,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApBillRecord {
    pub id: Uuid,
    pub bill_number: String,
    pub vendor_name: String,
    pub expense_account_code: String,
    pub bill_date: NaiveDate,
    pub due_date: NaiveDate,
    pub amount: Decimal,
    pub status: String,
    pub accrual_journal_entry_id: Option<Uuid>,
    pub payment_journal_entry_id: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegisterFixedAssetInput {
    pub asset_code: String,
    pub name: String,
    pub asset_category: String,
    pub acquisition_date: NaiveDate,
    pub acquisition_cost: Decimal,
    pub salvage_value: Decimal,
    pub useful_life_months: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FixedAssetRecord {
    pub id: Uuid,
    pub asset_code: String,
    pub name: String,
    pub asset_category: String,
    pub acquisition_date: NaiveDate,
    pub acquisition_cost: Decimal,
    pub salvage_value: Decimal,
    pub useful_life_months: i32,
    pub accumulated_depreciation: Decimal,
    pub net_book_value: Decimal,
    pub status: String,
    pub acquisition_journal_entry_id: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MonthlyDepreciationRunSummary {
    pub period_ym: String,
    pub assets_depreciated: usize,
    pub total_depreciation_amount: Decimal,
}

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

#[derive(Debug, Clone, Serialize, Deserialize)]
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

#[allow(clippy::too_many_arguments)]
async fn insert_balanced_journal_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    entry_number: &str,
    entry_date: NaiveDate,
    reference_type: &str,
    reference_id: Uuid,
    description: &str,
    idempotency_key: &str,
    lines: &[ManualJournalLineInput],
) -> Result<Uuid, DbError> {
    let total =
        validate_manual_journal_lines(lines).map_err(|e| DbError::Validation(e.to_string()))?;

    let journal_id: Uuid = sqlx::query_scalar(
        r#"
        INSERT INTO journal_entries (
            entry_number, entry_date, reference_type, reference_id,
            currency, description, total_debit, total_credit, idempotency_key
        )
        VALUES ($1, $2, $3, $4, 'IDR', $5, $6, $6, $7)
        RETURNING id
        "#,
    )
    .bind(entry_number)
    .bind(entry_date)
    .bind(reference_type)
    .bind(reference_id)
    .bind(description)
    .bind(total)
    .bind(idempotency_key)
    .fetch_one(&mut **tx)
    .await
    .map_err(|e| match &e {
        sqlx::Error::Database(db) if db.code().as_deref() == Some("P0001") => {
            DbError::Conflict(db.message().to_string())
        }
        sqlx::Error::Database(db) if db.is_unique_violation() => {
            DbError::Conflict("entry_number atau idempotency_key jurnal sudah terdaftar".into())
        }
        _ => DbError::Sqlx(e),
    })?;

    for line in lines {
        sqlx::query(
            r#"
            INSERT INTO journal_entry_lines (journal_entry_id, account_code, debit, credit, memo)
            VALUES ($1, $2, $3, $4, $5)
            "#,
        )
        .bind(journal_id)
        .bind(line.account_code.trim())
        .bind(line.debit)
        .bind(line.credit)
        .bind(line.memo.trim())
        .execute(&mut **tx)
        .await?;
    }

    Ok(journal_id)
}

pub async fn post_manual_journal(
    pool: &PgPool,
    input: PostManualJournalInput,
) -> Result<Uuid, DbError> {
    let mut tx = pool.begin().await?;
    let id = insert_balanced_journal_tx(
        &mut tx,
        input.entry_number.trim(),
        input.entry_date,
        "manual_journal",
        Uuid::new_v4(),
        input.description.trim(),
        input.idempotency_key.trim(),
        &input.lines,
    )
    .await?;
    tx.commit().await?;
    Ok(id)
}

pub async fn close_accounting_period(
    pool: &PgPool,
    period_ym: &str,
    start_date: NaiveDate,
    end_date: NaiveDate,
    closed_by: Option<Uuid>,
) -> Result<AccountingPeriodRecord, DbError> {
    let ym = period_ym.trim();
    if ym.len() != 7 || end_date < start_date {
        return Err(DbError::Validation(
            "format period_ym harus YYYY-MM dan end_date >= start_date".into(),
        ));
    }
    let row = sqlx::query(
        r#"
        INSERT INTO accounting_periods (period_ym, start_date, end_date, status, closed_by, closed_at)
        VALUES ($1, $2, $3, 'closed', $4, NOW())
        ON CONFLICT (period_ym)
        DO UPDATE SET status = 'closed', closed_by = EXCLUDED.closed_by, closed_at = NOW()
        RETURNING id, period_ym, start_date, end_date, status, closed_at
        "#,
    )
    .bind(ym)
    .bind(start_date)
    .bind(end_date)
    .bind(closed_by)
    .fetch_one(pool)
    .await?;

    Ok(AccountingPeriodRecord {
        id: row.get("id"),
        period_ym: row.get("period_ym"),
        start_date: row.get("start_date"),
        end_date: row.get("end_date"),
        status: row.get("status"),
        closed_at: row.get("closed_at"),
    })
}

pub async fn create_ap_bill(
    pool: &PgPool,
    input: CreateApBillInput,
) -> Result<ApBillRecord, DbError> {
    if input.bill_number.trim().is_empty()
        || input.vendor_name.trim().is_empty()
        || input.amount <= Decimal::ZERO
        || input.due_date < input.bill_date
    {
        return Err(DbError::Validation(
            "parameter tagihan AP tidak valid".into(),
        ));
    }
    let mut tx = pool.begin().await?;
    let bill_id = Uuid::new_v4();
    let jid = insert_balanced_journal_tx(
        &mut tx,
        &format!("JRN-AP-{}", input.bill_number.trim()),
        input.bill_date,
        "ap_bill_recorded",
        bill_id,
        &format!("Tagihan vendor {}", input.vendor_name.trim()),
        &format!("ap-bill-{}", input.bill_number.trim()),
        &[
            ManualJournalLineInput {
                account_code: input.expense_account_code.trim().to_string(),
                debit: input.amount,
                credit: Decimal::ZERO,
                memo: format!("Beban AP {}", input.vendor_name.trim()),
            },
            ManualJournalLineInput {
                account_code: "2150".into(),
                debit: Decimal::ZERO,
                credit: input.amount,
                memo: format!("Hutang usaha {}", input.vendor_name.trim()),
            },
        ],
    )
    .await?;

    let row = sqlx::query(
        r#"
        INSERT INTO ap_bills (id, bill_number, vendor_name, expense_account_code, bill_date, due_date, amount, status, accrual_journal_entry_id)
        VALUES ($1, $2, $3, $4, $5, $6, $7, 'open', $8)
        RETURNING id, bill_number, vendor_name, expense_account_code, bill_date, due_date, amount, status, accrual_journal_entry_id, payment_journal_entry_id
        "#,
    )
    .bind(bill_id)
    .bind(input.bill_number.trim())
    .bind(input.vendor_name.trim())
    .bind(input.expense_account_code.trim())
    .bind(input.bill_date)
    .bind(input.due_date)
    .bind(input.amount)
    .bind(jid)
    .fetch_one(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(ApBillRecord {
        id: row.get("id"),
        bill_number: row.get("bill_number"),
        vendor_name: row.get("vendor_name"),
        expense_account_code: row.get("expense_account_code"),
        bill_date: row.get("bill_date"),
        due_date: row.get("due_date"),
        amount: row.get("amount"),
        status: row.get("status"),
        accrual_journal_entry_id: row.get("accrual_journal_entry_id"),
        payment_journal_entry_id: row.get("payment_journal_entry_id"),
    })
}

pub async fn pay_ap_bill(
    pool: &PgPool,
    bill_id: Uuid,
    payment_date: NaiveDate,
) -> Result<ApBillRecord, DbError> {
    let mut tx = pool.begin().await?;
    let cur = sqlx::query(
        "SELECT bill_number, vendor_name, amount, status FROM ap_bills WHERE id = $1 FOR UPDATE",
    )
    .bind(bill_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| DbError::Validation("tagihan AP tidak ditemukan".into()))?;

    let status: String = cur.get("status");
    if status == "paid" {
        return Err(DbError::Conflict("tagihan AP sudah lunas".into()));
    }
    let bill_number: String = cur.get("bill_number");
    let vendor_name: String = cur.get("vendor_name");
    let amount: Decimal = cur.get("amount");

    let pay_jid = insert_balanced_journal_tx(
        &mut tx,
        &format!("JRN-APPAY-{bill_number}"),
        payment_date,
        "ap_bill_paid",
        bill_id,
        &format!("Pelunasan AP {vendor_name}"),
        &format!("ap-pay-{bill_id}"),
        &[
            ManualJournalLineInput {
                account_code: "2150".into(),
                debit: amount,
                credit: Decimal::ZERO,
                memo: format!("Pelunasan hutang {vendor_name}"),
            },
            ManualJournalLineInput {
                account_code: "1110".into(),
                debit: Decimal::ZERO,
                credit: amount,
                memo: format!("Kas keluar AP {vendor_name}"),
            },
        ],
    )
    .await?;

    let row = sqlx::query(
        r#"
        UPDATE ap_bills
        SET status = 'paid', payment_journal_entry_id = $2, paid_at = NOW()
        WHERE id = $1
        RETURNING id, bill_number, vendor_name, expense_account_code, bill_date, due_date, amount, status, accrual_journal_entry_id, payment_journal_entry_id
        "#,
    )
    .bind(bill_id)
    .bind(pay_jid)
    .fetch_one(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(ApBillRecord {
        id: row.get("id"),
        bill_number: row.get("bill_number"),
        vendor_name: row.get("vendor_name"),
        expense_account_code: row.get("expense_account_code"),
        bill_date: row.get("bill_date"),
        due_date: row.get("due_date"),
        amount: row.get("amount"),
        status: row.get("status"),
        accrual_journal_entry_id: row.get("accrual_journal_entry_id"),
        payment_journal_entry_id: row.get("payment_journal_entry_id"),
    })
}

pub async fn get_financial_statements(
    pool: &PgPool,
    as_of_date: Option<NaiveDate>,
) -> Result<FinancialStatements, DbError> {
    let rows = match as_of_date {
        Some(dt) => {
            sqlx::query(
                r#"
                SELECT c.code, c.name, c.category, c.normal_side,
                       COALESCE(SUM(l.debit), 0) AS total_debit,
                       COALESCE(SUM(l.credit), 0) AS total_credit
                FROM chart_of_accounts c
                LEFT JOIN journal_entry_lines l ON l.account_code = c.code
                LEFT JOIN journal_entries e ON e.id = l.journal_entry_id AND e.entry_date <= $1
                WHERE e.id IS NOT NULL OR l.id IS NULL
                GROUP BY c.code, c.name, c.category, c.normal_side
                ORDER BY c.code ASC
                "#,
            )
            .bind(dt)
            .fetch_all(pool)
            .await?
        }
        None => {
            sqlx::query(
                r#"
                SELECT c.code, c.name, c.category, c.normal_side,
                       COALESCE(SUM(l.debit), 0) AS total_debit,
                       COALESCE(SUM(l.credit), 0) AS total_credit
                FROM chart_of_accounts c
                LEFT JOIN journal_entry_lines l ON l.account_code = c.code
                GROUP BY c.code, c.name, c.category, c.normal_side
                ORDER BY c.code ASC
                "#,
            )
            .fetch_all(pool)
            .await?
        }
    };

    let balances: Vec<AccountBalanceRow> = rows
        .into_iter()
        .map(|r| AccountBalanceRow {
            account_code: r.get("code"),
            account_name: r.get("name"),
            category: r.get("category"),
            normal_side: r.get("normal_side"),
            total_debit: r.get("total_debit"),
            total_credit: r.get("total_credit"),
        })
        .collect();

    Ok(build_financial_statements(&balances))
}

pub async fn register_fixed_asset(
    pool: &PgPool,
    input: RegisterFixedAssetInput,
) -> Result<FixedAssetRecord, DbError> {
    let code = input.asset_code.trim().to_uppercase();
    let cat = input.asset_category.trim().to_ascii_lowercase();
    if code.is_empty()
        || input.name.trim().is_empty()
        || !matches!(
            cat.as_str(),
            "olt" | "core_router" | "server" | "backbone_cable" | "vehicle" | "other"
        )
    {
        return Err(DbError::Validation(
            "parameter aset tetap tidak valid".into(),
        ));
    }
    let _ = calculate_monthly_straight_line_depreciation(
        input.acquisition_cost,
        input.salvage_value,
        input.useful_life_months,
        Decimal::ZERO,
    )
    .map_err(|e| DbError::Validation(e.to_string()))?;

    let mut tx = pool.begin().await?;
    let asset_id = Uuid::new_v4();
    let acq_jid = insert_balanced_journal_tx(
        &mut tx,
        &format!("JRN-FA-ACQ-{code}"),
        input.acquisition_date,
        "fixed_asset_acquired",
        asset_id,
        &format!("Perolehan aset tetap {}", input.name.trim()),
        &format!("fa-acq-{code}"),
        &[
            ManualJournalLineInput {
                account_code: "1210".into(),
                debit: input.acquisition_cost,
                credit: Decimal::ZERO,
                memo: format!("Aset tetap {code}"),
            },
            ManualJournalLineInput {
                account_code: "1110".into(),
                debit: Decimal::ZERO,
                credit: input.acquisition_cost,
                memo: format!("Pembelian aset tetap {code}"),
            },
        ],
    )
    .await?;

    let row = sqlx::query(
        r#"
        INSERT INTO fixed_assets (
            id, asset_code, name, asset_category, acquisition_date,
            acquisition_cost, salvage_value, useful_life_months,
            accumulated_depreciation, net_book_value, status, acquisition_journal_entry_id
        )
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, 0, $6, 'active', $9)
        RETURNING id, asset_code, name, asset_category, acquisition_date,
                  acquisition_cost, salvage_value, useful_life_months,
                  accumulated_depreciation, net_book_value, status, acquisition_journal_entry_id
        "#,
    )
    .bind(asset_id)
    .bind(&code)
    .bind(input.name.trim())
    .bind(&cat)
    .bind(input.acquisition_date)
    .bind(input.acquisition_cost)
    .bind(input.salvage_value)
    .bind(input.useful_life_months)
    .bind(acq_jid)
    .fetch_one(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(FixedAssetRecord {
        id: row.get("id"),
        asset_code: row.get("asset_code"),
        name: row.get("name"),
        asset_category: row.get("asset_category"),
        acquisition_date: row.get("acquisition_date"),
        acquisition_cost: row.get("acquisition_cost"),
        salvage_value: row.get("salvage_value"),
        useful_life_months: row.get("useful_life_months"),
        accumulated_depreciation: row.get("accumulated_depreciation"),
        net_book_value: row.get("net_book_value"),
        status: row.get("status"),
        acquisition_journal_entry_id: row.get("acquisition_journal_entry_id"),
    })
}

pub async fn run_monthly_depreciation(
    pool: &PgPool,
    period_ym: &str,
    depreciation_date: NaiveDate,
) -> Result<MonthlyDepreciationRunSummary, DbError> {
    let ym = period_ym.trim();
    if ym.len() != 7 {
        return Err(DbError::Validation(
            "period_ym harus berformat YYYY-MM".into(),
        ));
    }

    let mut tx = pool.begin().await?;
    let assets = sqlx::query(
        r#"
        SELECT id, asset_code, name, acquisition_cost, salvage_value, useful_life_months, accumulated_depreciation
        FROM fixed_assets
        WHERE status = 'active'
          AND acquisition_date <= $1
          AND NOT EXISTS (
              SELECT 1 FROM fixed_asset_depreciations d
              WHERE d.asset_id = fixed_assets.id AND d.period_ym = $2
          )
        FOR UPDATE
        "#,
    )
    .bind(depreciation_date)
    .bind(ym)
    .fetch_all(&mut *tx)
    .await?;

    let mut count = 0usize;
    let mut total_dep = Decimal::ZERO;

    for a in assets {
        let asset_id: Uuid = a.get("id");
        let asset_code: String = a.get("asset_code");
        let name: String = a.get("name");
        let calc = calculate_monthly_straight_line_depreciation(
            a.get("acquisition_cost"),
            a.get("salvage_value"),
            a.get("useful_life_months"),
            a.get("accumulated_depreciation"),
        )
        .map_err(|e| DbError::Validation(e.to_string()))?;

        if calc.monthly_amount <= Decimal::ZERO {
            continue;
        }

        let jid = insert_balanced_journal_tx(
            &mut tx,
            &format!("JRN-DEP-{asset_code}-{ym}"),
            depreciation_date,
            "fixed_asset_depreciation",
            asset_id,
            &format!("Penyusutan bulanan {name} ({ym})"),
            &format!("fa-dep-{asset_id}-{ym}"),
            &[
                ManualJournalLineInput {
                    account_code: "5210".into(),
                    debit: calc.monthly_amount,
                    credit: Decimal::ZERO,
                    memo: format!("Beban penyusutan {asset_code}"),
                },
                ManualJournalLineInput {
                    account_code: "1290".into(),
                    debit: Decimal::ZERO,
                    credit: calc.monthly_amount,
                    memo: format!("Akumulasi penyusutan {asset_code}"),
                },
            ],
        )
        .await?;

        sqlx::query(
            r#"
            INSERT INTO fixed_asset_depreciations (asset_id, period_ym, depreciation_date, depreciation_amount, journal_entry_id)
            VALUES ($1, $2, $3, $4, $5)
            "#,
        )
        .bind(asset_id)
        .bind(ym)
        .bind(depreciation_date)
        .bind(calc.monthly_amount)
        .bind(jid)
        .execute(&mut *tx)
        .await?;

        let new_status = if calc.fully_depreciated {
            "fully_depreciated"
        } else {
            "active"
        };
        sqlx::query(
            "UPDATE fixed_assets SET accumulated_depreciation = $2, net_book_value = $3, status = $4 WHERE id = $1",
        )
        .bind(asset_id)
        .bind(calc.new_accumulated_depreciation)
        .bind(calc.new_net_book_value)
        .bind(new_status)
        .execute(&mut *tx)
        .await?;

        count += 1;
        total_dep += calc.monthly_amount;
    }

    tx.commit().await?;
    Ok(MonthlyDepreciationRunSummary {
        period_ym: ym.to_string(),
        assets_depreciated: count,
        total_depreciation_amount: total_dep.round_dp(2),
    })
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
    let row = sqlx::query(
        r#"
        INSERT INTO hr_employees (employee_code, user_id, full_name, department, role_title, base_salary, hourly_overtime_rate, psb_incentive_rate)
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
        RETURNING id, employee_code, full_name, department, role_title, base_salary, hourly_overtime_rate, psb_incentive_rate, is_active
        "#,
    )
    .bind(&code)
    .bind(input.user_id)
    .bind(input.full_name.trim())
    .bind(&dept)
    .bind(input.role_title.trim())
    .bind(input.base_salary)
    .bind(input.hourly_overtime_rate)
    .bind(input.psb_incentive_rate)
    .fetch_one(pool)
    .await
    .map_err(|e| match &e {
        sqlx::Error::Database(db) if db.is_unique_violation() => {
            DbError::Conflict("employee_code sudah terdaftar".into())
        }
        _ => DbError::Sqlx(e),
    })?;

    Ok(EmployeeRecord {
        id: row.get("id"),
        employee_code: row.get("employee_code"),
        full_name: row.get("full_name"),
        department: row.get("department"),
        role_title: row.get("role_title"),
        base_salary: row.get("base_salary"),
        hourly_overtime_rate: row.get("hourly_overtime_rate"),
        psb_incentive_rate: row.get("psb_incentive_rate"),
        is_active: row.get("is_active"),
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
    let id: Uuid = sqlx::query_scalar(
        r#"
        INSERT INTO hr_shift_schedules (employee_id, shift_date, shift_code, start_time, end_time)
        VALUES ($1, $2, $3, $4, $5)
        RETURNING id
        "#,
    )
    .bind(input.employee_id)
    .bind(input.shift_date)
    .bind(&scode)
    .bind(input.start_time.trim())
    .bind(input.end_time.trim())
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
    let id: Uuid = sqlx::query_scalar(
        r#"
        INSERT INTO hr_attendances (employee_id, shift_schedule_id, attendance_date, status, overtime_hours, psb_installations_count, notes)
        VALUES ($1, $2, $3, $4, $5, $6, $7)
        ON CONFLICT (employee_id, attendance_date)
        DO UPDATE SET status = EXCLUDED.status, overtime_hours = EXCLUDED.overtime_hours,
                      psb_installations_count = EXCLUDED.psb_installations_count, notes = EXCLUDED.notes
        RETURNING id
        "#,
    )
    .bind(input.employee_id)
    .bind(input.shift_schedule_id)
    .bind(input.attendance_date)
    .bind(&status)
    .bind(input.overtime_hours)
    .bind(input.psb_installations_count)
    .bind(input.notes.trim())
    .fetch_one(pool)
    .await?;
    Ok(id)
}

pub async fn get_monthly_payroll_recap(
    pool: &PgPool,
    start_date: NaiveDate,
    end_date: NaiveDate,
) -> Result<Vec<EmployeePayrollRecapRow>, DbError> {
    let rows = sqlx::query(
        r#"
        SELECT e.id, e.employee_code, e.full_name, e.department,
               e.base_salary, e.hourly_overtime_rate, e.psb_incentive_rate,
               COUNT(a.id) FILTER (WHERE a.status IN ('present', 'late'))::bigint AS days_present,
               COALESCE(SUM(a.overtime_hours), 0) AS total_overtime_hours,
               COALESCE(SUM(a.psb_installations_count), 0)::bigint AS total_psb_installations
        FROM hr_employees e
        LEFT JOIN hr_attendances a
            ON a.employee_id = e.id AND a.attendance_date BETWEEN $1 AND $2
        WHERE e.is_active = TRUE
        GROUP BY e.id, e.employee_code, e.full_name, e.department,
                 e.base_salary, e.hourly_overtime_rate, e.psb_incentive_rate
        ORDER BY e.employee_code ASC
        "#,
    )
    .bind(start_date)
    .bind(end_date)
    .fetch_all(pool)
    .await?;

    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        let overtime_hours: Decimal = r.get("total_overtime_hours");
        let psb_count: i64 = r.get("total_psb_installations");
        let payroll = calculate_employee_payroll_input(&PayrollRecapInput {
            base_salary: r.get("base_salary"),
            overtime_hours,
            hourly_overtime_rate: r.get("hourly_overtime_rate"),
            psb_installations_count: psb_count as i32,
            psb_incentive_rate: r.get("psb_incentive_rate"),
        })
        .map_err(|e| DbError::Validation(e.to_string()))?;

        out.push(EmployeePayrollRecapRow {
            employee_id: r.get("id"),
            employee_code: r.get("employee_code"),
            full_name: r.get("full_name"),
            department: r.get("department"),
            days_present: r.get("days_present"),
            total_overtime_hours: overtime_hours,
            total_psb_installations: psb_count,
            payroll,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[sqlx::test(migrations = "./migrations")]
    async fn full_gl_closed_period_guard_fixed_asset_depreciation_and_hr_noc_shift_e2e(
        pool: PgPool,
    ) {
        // 1. Seed initial capital via manual journal (DR 1110 Kas / CR 3110 Modal)
        let cap_jid = post_manual_journal(
            &pool,
            PostManualJournalInput {
                entry_number: "JRN-CAP-31".into(),
                entry_date: NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(),
                description: "Setoran modal awal".into(),
                lines: vec![
                    ManualJournalLineInput {
                        account_code: "1110".into(),
                        debit: Decimal::from(100_000_000),
                        credit: Decimal::ZERO,
                        memo: "Kas masuk modal".into(),
                    },
                    ManualJournalLineInput {
                        account_code: "3110".into(),
                        debit: Decimal::ZERO,
                        credit: Decimal::from(100_000_000),
                        memo: "Modal disetor".into(),
                    },
                ],
                idempotency_key: "cap-31".into(),
            },
        )
        .await
        .expect("capital journal");
        assert!(!cap_jid.is_nil());

        // 2. AP Bill recorded & paid
        let bill = create_ap_bill(
            &pool,
            CreateApBillInput {
                bill_number: "AP-31-001".into(),
                vendor_name: "PT Upstream Bandwidth".into(),
                expense_account_code: "5220".into(),
                bill_date: NaiveDate::from_ymd_opt(2026, 12, 5).unwrap(),
                due_date: NaiveDate::from_ymd_opt(2026, 12, 20).unwrap(),
                amount: Decimal::from(10_000_000),
            },
        )
        .await
        .expect("ap bill");
        let paid_bill = pay_ap_bill(
            &pool,
            bill.id,
            NaiveDate::from_ymd_opt(2026, 12, 10).unwrap(),
        )
        .await
        .expect("pay ap");
        assert_eq!(paid_bill.status, "paid");

        // 3. Register capital fixed asset (OLT 36M / 36 months = 1M/mo) & run monthly depreciation
        let asset = register_fixed_asset(
            &pool,
            RegisterFixedAssetInput {
                asset_code: "OLT-ZTE-C600-01".into(),
                name: "OLT ZTE C600 POP Medan".into(),
                asset_category: "olt".into(),
                acquisition_date: NaiveDate::from_ymd_opt(2026, 12, 2).unwrap(),
                acquisition_cost: Decimal::from(36_000_000),
                salvage_value: Decimal::ZERO,
                useful_life_months: 36,
            },
        )
        .await
        .expect("fixed asset");
        assert_eq!(asset.net_book_value, Decimal::from(36_000_000));

        let dep_run = run_monthly_depreciation(
            &pool,
            "2026-12",
            NaiveDate::from_ymd_opt(2026, 12, 31).unwrap(),
        )
        .await
        .expect("dep run");
        assert_eq!(dep_run.assets_depreciated, 1);
        assert_eq!(dep_run.total_depreciation_amount, Decimal::from(1_000_000));

        // 4. Financial statements: Balance sheet MUST always balance (Assets == Liabilities + Equity)
        let st = get_financial_statements(&pool, None)
            .await
            .expect("statements");
        assert!(st.balance_sheet_balanced);
        assert_eq!(st.total_assets, st.total_liabilities + st.total_equity);
        assert_eq!(st.total_expenses, Decimal::from(11_000_000));

        // 5. Close accounting period 2026-12 -> posting new journal in Dec 2026 MUST be rejected
        let closed = close_accounting_period(
            &pool,
            "2026-12",
            NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(),
            NaiveDate::from_ymd_opt(2026, 12, 31).unwrap(),
            None,
        )
        .await
        .expect("close period");
        assert_eq!(closed.status, "closed");

        let rejected = post_manual_journal(
            &pool,
            PostManualJournalInput {
                entry_number: "JRN-LATE-31".into(),
                entry_date: NaiveDate::from_ymd_opt(2026, 12, 15).unwrap(),
                description: "Harus ditolak karena tutup buku".into(),
                lines: vec![
                    ManualJournalLineInput {
                        account_code: "5220".into(),
                        debit: Decimal::from(500_000),
                        credit: Decimal::ZERO,
                        memo: "Late".into(),
                    },
                    ManualJournalLineInput {
                        account_code: "1110".into(),
                        debit: Decimal::ZERO,
                        credit: Decimal::from(500_000),
                        memo: "Late".into(),
                    },
                ],
                idempotency_key: "late-31".into(),
            },
        )
        .await;
        assert!(
            rejected.is_err(),
            "posting to closed accounting period must be rejected"
        );

        // 6. HR Operational: Employee + 24/7 NOC Shift + Attendance + Payroll Recap
        let emp = create_employee(
            &pool,
            CreateEmployeeInput {
                employee_code: "EMP-NOC-01".into(),
                user_id: None,
                full_name: "Andi NOC 24/7".into(),
                department: "noc".into(),
                role_title: "NOC Engineer".into(),
                base_salary: Decimal::from(6_500_000),
                hourly_overtime_rate: Decimal::from(50_000),
                psb_incentive_rate: Decimal::from(100_000),
            },
        )
        .await
        .expect("emp");

        let shift_id = schedule_employee_shift(
            &pool,
            CreateShiftScheduleInput {
                employee_id: emp.id,
                shift_date: NaiveDate::from_ymd_opt(2026, 12, 20).unwrap(),
                shift_code: "malam".into(),
                start_time: "22:00".into(),
                end_time: "06:00".into(),
            },
        )
        .await
        .expect("shift");

        record_employee_attendance(
            &pool,
            RecordAttendanceInput {
                employee_id: emp.id,
                shift_schedule_id: Some(shift_id),
                attendance_date: NaiveDate::from_ymd_opt(2026, 12, 20).unwrap(),
                status: "present".into(),
                overtime_hours: Decimal::from(4),
                psb_installations_count: 3,
                notes: "Shift malam + 3 aktivasi".into(),
            },
        )
        .await
        .expect("attendance");

        let recap = get_monthly_payroll_recap(
            &pool,
            NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(),
            NaiveDate::from_ymd_opt(2026, 12, 31).unwrap(),
        )
        .await
        .expect("recap");
        assert_eq!(recap.len(), 1);
        assert_eq!(recap[0].payroll.overtime_pay, Decimal::from(200_000));
        assert_eq!(
            recap[0].payroll.installation_incentive,
            Decimal::from(300_000)
        );
        assert_eq!(recap[0].payroll.gross_pay, Decimal::from(7_000_000));
    }
}
