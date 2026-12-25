use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use telcore_core::{
    build_financial_statements, calculate_monthly_straight_line_depreciation,
    validate_manual_journal_lines, AccountBalanceRow, FinancialStatements, ManualJournalLineInput,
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

    let journal_id: Uuid = sqlx::query_scalar!(
        r#"
        INSERT INTO journal_entries (
            entry_number, entry_date, reference_type, reference_id,
            currency, description, total_debit, total_credit, idempotency_key
        )
        VALUES ($1, $2, $3, $4, 'IDR', $5, $6, $6, $7)
        RETURNING id
        "#,
        entry_number,
        entry_date,
        reference_type,
        reference_id,
        description,
        total,
        idempotency_key,
    )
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
        sqlx::query!(
            r#"
            INSERT INTO journal_entry_lines (journal_entry_id, account_code, debit, credit, memo)
            VALUES ($1, $2, $3, $4, $5)
            "#,
            journal_id,
            line.account_code.trim(),
            line.debit,
            line.credit,
            line.memo.trim(),
        )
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
    let row = sqlx::query!(
        r#"
        INSERT INTO accounting_periods (period_ym, start_date, end_date, status, closed_by, closed_at)
        VALUES ($1, $2, $3, 'closed', $4, NOW())
        ON CONFLICT (period_ym)
        DO UPDATE SET status = 'closed', closed_by = EXCLUDED.closed_by, closed_at = NOW()
        RETURNING id, period_ym, start_date, end_date, status, closed_at
        "#,
        ym,
        start_date,
        end_date,
        closed_by,
    )
    .fetch_one(pool)
    .await?;

    Ok(AccountingPeriodRecord {
        id: row.id,
        period_ym: row.period_ym,
        start_date: row.start_date,
        end_date: row.end_date,
        status: row.status,
        closed_at: row.closed_at,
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

    let row = sqlx::query!(
        r#"
        INSERT INTO ap_bills (id, bill_number, vendor_name, expense_account_code, bill_date, due_date, amount, status, accrual_journal_entry_id)
        VALUES ($1, $2, $3, $4, $5, $6, $7, 'open', $8)
        RETURNING id, bill_number, vendor_name, expense_account_code, bill_date, due_date, amount, status, accrual_journal_entry_id, payment_journal_entry_id
        "#,
        bill_id,
        input.bill_number.trim(),
        input.vendor_name.trim(),
        input.expense_account_code.trim(),
        input.bill_date,
        input.due_date,
        input.amount,
        jid,
    )
    .fetch_one(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(ApBillRecord {
        id: row.id,
        bill_number: row.bill_number,
        vendor_name: row.vendor_name,
        expense_account_code: row.expense_account_code,
        bill_date: row.bill_date,
        due_date: row.due_date,
        amount: row.amount,
        status: row.status,
        accrual_journal_entry_id: row.accrual_journal_entry_id,
        payment_journal_entry_id: row.payment_journal_entry_id,
    })
}

pub async fn pay_ap_bill(
    pool: &PgPool,
    bill_id: Uuid,
    payment_date: NaiveDate,
) -> Result<ApBillRecord, DbError> {
    let mut tx = pool.begin().await?;
    let cur = sqlx::query!(
        "SELECT bill_number, vendor_name, amount, status FROM ap_bills WHERE id = $1 FOR UPDATE",
        bill_id,
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| DbError::Validation("tagihan AP tidak ditemukan".into()))?;

    if cur.status == "paid" {
        return Err(DbError::Conflict("tagihan AP sudah lunas".into()));
    }
    let bill_number = cur.bill_number;
    let vendor_name = cur.vendor_name;
    let amount = cur.amount;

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

    let row = sqlx::query!(
        r#"
        UPDATE ap_bills
        SET status = 'paid', payment_journal_entry_id = $2, paid_at = NOW()
        WHERE id = $1
        RETURNING id, bill_number, vendor_name, expense_account_code, bill_date, due_date, amount, status, accrual_journal_entry_id, payment_journal_entry_id
        "#,
        bill_id,
        pay_jid,
    )
    .fetch_one(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(ApBillRecord {
        id: row.id,
        bill_number: row.bill_number,
        vendor_name: row.vendor_name,
        expense_account_code: row.expense_account_code,
        bill_date: row.bill_date,
        due_date: row.due_date,
        amount: row.amount,
        status: row.status,
        accrual_journal_entry_id: row.accrual_journal_entry_id,
        payment_journal_entry_id: row.payment_journal_entry_id,
    })
}

pub async fn get_financial_statements(
    pool: &PgPool,
    as_of_date: Option<NaiveDate>,
) -> Result<FinancialStatements, DbError> {
    let balances: Vec<AccountBalanceRow> = match as_of_date {
        Some(dt) => sqlx::query!(
            r#"
            SELECT c.code, c.name, c.category, c.normal_side,
                   COALESCE(SUM(l.debit), 0) AS "total_debit!",
                   COALESCE(SUM(l.credit), 0) AS "total_credit!"
            FROM chart_of_accounts c
            LEFT JOIN journal_entry_lines l ON l.account_code = c.code
            LEFT JOIN journal_entries e ON e.id = l.journal_entry_id AND e.entry_date <= $1
            WHERE e.id IS NOT NULL OR l.id IS NULL
            GROUP BY c.code, c.name, c.category, c.normal_side
            ORDER BY c.code ASC
            "#,
            dt,
        )
        .fetch_all(pool)
        .await?
        .into_iter()
        .map(|r| AccountBalanceRow {
            account_code: r.code,
            account_name: r.name,
            category: r.category,
            normal_side: r.normal_side,
            total_debit: r.total_debit,
            total_credit: r.total_credit,
        })
        .collect(),
        None => sqlx::query!(
            r#"
            SELECT c.code, c.name, c.category, c.normal_side,
                   COALESCE(SUM(l.debit), 0) AS "total_debit!",
                   COALESCE(SUM(l.credit), 0) AS "total_credit!"
            FROM chart_of_accounts c
            LEFT JOIN journal_entry_lines l ON l.account_code = c.code
            GROUP BY c.code, c.name, c.category, c.normal_side
            ORDER BY c.code ASC
            "#,
        )
        .fetch_all(pool)
        .await?
        .into_iter()
        .map(|r| AccountBalanceRow {
            account_code: r.code,
            account_name: r.name,
            category: r.category,
            normal_side: r.normal_side,
            total_debit: r.total_debit,
            total_credit: r.total_credit,
        })
        .collect(),
    };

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

    let row = sqlx::query!(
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
        asset_id,
        &code,
        input.name.trim(),
        &cat,
        input.acquisition_date,
        input.acquisition_cost,
        input.salvage_value,
        input.useful_life_months,
        acq_jid,
    )
    .fetch_one(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(FixedAssetRecord {
        id: row.id,
        asset_code: row.asset_code,
        name: row.name,
        asset_category: row.asset_category,
        acquisition_date: row.acquisition_date,
        acquisition_cost: row.acquisition_cost,
        salvage_value: row.salvage_value,
        useful_life_months: row.useful_life_months,
        accumulated_depreciation: row.accumulated_depreciation,
        net_book_value: row.net_book_value,
        status: row.status,
        acquisition_journal_entry_id: row.acquisition_journal_entry_id,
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
    let assets = sqlx::query!(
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
        depreciation_date,
        ym,
    )
    .fetch_all(&mut *tx)
    .await?;

    let mut count = 0usize;
    let mut total_dep = Decimal::ZERO;

    for a in assets {
        let asset_id = a.id;
        let asset_code = a.asset_code;
        let name = a.name;
        let calc = calculate_monthly_straight_line_depreciation(
            a.acquisition_cost,
            a.salvage_value,
            a.useful_life_months,
            a.accumulated_depreciation,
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

        sqlx::query!(
            r#"
            INSERT INTO fixed_asset_depreciations (asset_id, period_ym, depreciation_date, depreciation_amount, journal_entry_id)
            VALUES ($1, $2, $3, $4, $5)
            "#,
            asset_id,
            ym,
            depreciation_date,
            calc.monthly_amount,
            jid,
        )
        .execute(&mut *tx)
        .await?;

        let new_status = if calc.fully_depreciated {
            "fully_depreciated"
        } else {
            "active"
        };
        sqlx::query!(
            "UPDATE fixed_assets SET accumulated_depreciation = $2, net_book_value = $3, status = $4 WHERE id = $1",
            asset_id,
            calc.new_accumulated_depreciation,
            calc.new_net_book_value,
            new_status,
        )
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
