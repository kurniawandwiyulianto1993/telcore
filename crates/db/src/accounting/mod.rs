pub mod gl_ap_assets;
pub use gl_ap_assets::*;

use crate::DbError;
use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use telcore_core::{
    classify_aging_bucket, validate_journal_draft, AgingBucket, ArAgingRow, InvoiceExportRow,
    JournalEntryDraft, JournalExportRow, COA_ACCOUNTS_RECEIVABLE,
};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct ChartOfAccountRecord {
    pub code: String,
    pub name: String,
    pub category: String,
    pub normal_side: String,
    pub is_active: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JournalEntryRecord {
    pub id: Uuid,
    pub entry_number: String,
    pub entry_date: NaiveDate,
    pub reference_type: String,
    pub reference_id: Uuid,
    pub customer_id: Option<Uuid>,
    pub branch_id: Option<Uuid>,
    pub currency: String,
    pub description: String,
    pub total_debit: Decimal,
    pub total_credit: Decimal,
    pub idempotency_key: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Default)]
pub struct ArAgingFilter {
    pub as_of_date: Option<NaiveDate>,
    pub customer_segment: Option<String>,
    pub branch_id: Option<Uuid>,
    pub sales_user_id: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct ArAgingReport {
    pub as_of_date: NaiveDate,
    pub bucket_0_30_total: Decimal,
    pub bucket_31_60_total: Decimal,
    pub bucket_61_90_total: Decimal,
    pub bucket_over_90_total: Decimal,
    pub grand_total_outstanding: Decimal,
    pub rows: Vec<ArAgingRow>,
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct ArReconciliationSummary {
    pub total_invoiced: Decimal,
    pub total_approved_debits: Decimal,
    pub total_approved_credits: Decimal,
    pub total_payments_applied: Decimal,
    pub operational_ar_balance: Decimal,
    pub gl_ar_debit_total: Decimal,
    pub gl_ar_credit_total: Decimal,
    pub gl_ar_balance: Decimal,
    pub discrepancy: Decimal,
}

fn scale4(mut d: Decimal) -> Decimal {
    d.rescale(4);
    d
}

pub struct AccountingRepo;

impl AccountingRepo {
    pub async fn list_coa(pool: &PgPool) -> Result<Vec<ChartOfAccountRecord>, DbError> {
        let rows = sqlx::query_as!(
            ChartOfAccountRecord,
            r#"
            SELECT code, name, category, normal_side, is_active
            FROM chart_of_accounts
            ORDER BY code ASC
            "#,
        )
        .fetch_all(pool)
        .await?;
        Ok(rows)
    }

    pub async fn post_journal_entry(
        pool: &PgPool,
        draft: &JournalEntryDraft,
    ) -> Result<JournalEntryRecord, DbError> {
        let (total_debit, total_credit) =
            validate_journal_draft(draft).map_err(|e| DbError::Validation(e.to_string()))?;

        let mut tx = pool.begin().await?;

        // Idempotent replay check
        if let Some(existing) = sqlx::query_as!(
            JournalEntryRecord,
            r#"
            SELECT
                id,
                entry_number,
                entry_date,
                reference_type,
                reference_id,
                customer_id,
                branch_id,
                currency,
                description,
                total_debit,
                total_credit,
                idempotency_key,
                created_at
            FROM journal_entries
            WHERE idempotency_key = $1
            "#,
            draft.idempotency_key.trim(),
        )
        .fetch_optional(&mut *tx)
        .await?
        {
            tx.commit().await?;
            return Ok(existing);
        }

        let id = Uuid::new_v4();
        let suffix = &id.simple().to_string()[..8].to_ascii_uppercase();
        let entry_number = format!("JE/{}/{}", draft.entry_date.format("%Y%m"), suffix);

        let header = sqlx::query_as!(
            JournalEntryRecord,
            r#"
            INSERT INTO journal_entries (
                id,
                entry_number,
                entry_date,
                reference_type,
                reference_id,
                customer_id,
                branch_id,
                currency,
                description,
                total_debit,
                total_credit,
                idempotency_key
            )
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)
            RETURNING
                id,
                entry_number,
                entry_date,
                reference_type,
                reference_id,
                customer_id,
                branch_id,
                currency,
                description,
                total_debit,
                total_credit,
                idempotency_key,
                created_at
            "#,
            id,
            entry_number,
            draft.entry_date,
            draft.reference_type.as_str(),
            draft.reference_id,
            draft.customer_id,
            draft.branch_id,
            draft.currency,
            draft.description,
            total_debit,
            total_credit,
            draft.idempotency_key.trim(),
        )
        .fetch_one(&mut *tx)
        .await?;

        for line in &draft.lines {
            sqlx::query!(
                r#"
                INSERT INTO journal_entry_lines (
                    journal_entry_id,
                    account_code,
                    debit,
                    credit,
                    memo
                )
                VALUES ($1, $2, $3, $4, $5)
                "#,
                header.id,
                line.account_code,
                line.debit,
                line.credit,
                line.memo,
            )
            .execute(&mut *tx)
            .await?;
        }

        tx.commit().await?;
        Ok(header)
    }

    pub async fn reconcile_ar_subledger(pool: &PgPool) -> Result<ArReconciliationSummary, DbError> {
        let total_invoiced: Decimal =
            sqlx::query_scalar!(r#"SELECT COALESCE(SUM(total_amount), 0) AS "val!" FROM invoices"#)
                .fetch_one(pool)
                .await?;

        let adj = sqlx::query!(
            r#"
            SELECT
                COALESCE(SUM(CASE WHEN status = 'approved' AND adjustment_type = 'debit_note' THEN amount ELSE 0 END), 0) AS "debits!",
                COALESCE(SUM(CASE WHEN status = 'approved' AND adjustment_type IN ('credit_note', 'sla_restitution') THEN amount ELSE 0 END), 0) AS "credits!"
            FROM billing_adjustments
            "#,
        )
        .fetch_one(pool)
        .await?;

        let total_payments_applied: Decimal = sqlx::query_scalar!(
            r#"
            SELECT COALESCE(SUM(applied_amount), 0) AS "val!"
            FROM payments
            WHERE status = 'settled'
            "#,
        )
        .fetch_one(pool)
        .await?;

        let gl_ar = sqlx::query!(
            r#"
            SELECT
                COALESCE(SUM(debit), 0) AS "dr!",
                COALESCE(SUM(credit), 0) AS "cr!"
            FROM journal_entry_lines
            WHERE account_code = $1
            "#,
            COA_ACCOUNTS_RECEIVABLE,
        )
        .fetch_one(pool)
        .await?;

        let total_invoiced = scale4(total_invoiced);
        let total_approved_debits = scale4(adj.debits);
        let total_approved_credits = scale4(adj.credits);
        let total_payments_applied = scale4(total_payments_applied);
        let operational_ar_balance = scale4(
            total_invoiced + total_approved_debits
                - total_approved_credits
                - total_payments_applied,
        );

        let gl_ar_debit_total = scale4(gl_ar.dr);
        let gl_ar_credit_total = scale4(gl_ar.cr);
        let gl_ar_balance = scale4(gl_ar_debit_total - gl_ar_credit_total);
        let discrepancy = scale4(operational_ar_balance - gl_ar_balance);

        Ok(ArReconciliationSummary {
            total_invoiced,
            total_approved_debits,
            total_approved_credits,
            total_payments_applied,
            operational_ar_balance,
            gl_ar_debit_total,
            gl_ar_credit_total,
            gl_ar_balance,
            discrepancy,
        })
    }

    pub async fn ar_aging_report(
        pool: &PgPool,
        filter: ArAgingFilter,
    ) -> Result<ArAgingReport, DbError> {
        let as_of_date = filter.as_of_date.unwrap_or_else(|| Utc::now().date_naive());
        let segment = filter
            .customer_segment
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty());

        let rows = sqlx::query!(
            r#"
            SELECT
                i.id AS invoice_id,
                i.invoice_number,
                i.customer_id,
                c.customer_code,
                c.full_name AS customer_name,
                c.customer_type AS customer_segment,
                i.branch_id,
                b.code AS "branch_code?",
                c.sales_user_id,
                i.due_date,
                i.currency,
                i.total_amount,
                i.paid_amount,
                COALESCE(SUM(CASE WHEN a.status = 'approved' AND a.adjustment_type = 'debit_note' THEN a.amount ELSE 0 END), 0) AS "approved_debit!",
                COALESCE(SUM(CASE WHEN a.status = 'approved' AND a.adjustment_type IN ('credit_note', 'sla_restitution') THEN a.amount ELSE 0 END), 0) AS "approved_credit!"
            FROM invoices i
            INNER JOIN customers c ON c.id = i.customer_id
            LEFT JOIN branches b ON b.id = i.branch_id
            LEFT JOIN billing_adjustments a ON a.invoice_id = i.id
            WHERE ($1::varchar IS NULL OR c.customer_type = $1)
              AND ($2::uuid IS NULL OR i.branch_id = $2)
              AND ($3::uuid IS NULL OR c.sales_user_id = $3)
            GROUP BY
                i.id, i.invoice_number, i.customer_id, c.customer_code, c.full_name,
                c.customer_type, i.branch_id, b.code, c.sales_user_id, i.due_date,
                i.currency, i.total_amount, i.paid_amount
            ORDER BY i.due_date ASC, i.invoice_number ASC
            "#,
            segment,
            filter.branch_id,
            filter.sales_user_id,
        )
        .fetch_all(pool)
        .await?;

        let mut b0 = scale4(Decimal::ZERO);
        let mut b31 = scale4(Decimal::ZERO);
        let mut b61 = scale4(Decimal::ZERO);
        let mut b90 = scale4(Decimal::ZERO);
        let mut out_rows = Vec::new();

        for r in rows {
            let outstanding =
                scale4(r.total_amount + r.approved_debit - r.approved_credit - r.paid_amount);
            if outstanding <= Decimal::ZERO {
                continue;
            }
            let (days_overdue, bucket) = classify_aging_bucket(r.due_date, as_of_date);
            match bucket {
                AgingBucket::Days0To30 => b0 = scale4(b0 + outstanding),
                AgingBucket::Days31To60 => b31 = scale4(b31 + outstanding),
                AgingBucket::Days61To90 => b61 = scale4(b61 + outstanding),
                AgingBucket::Over90Days => b90 = scale4(b90 + outstanding),
            }
            out_rows.push(ArAgingRow {
                invoice_id: r.invoice_id,
                invoice_number: r.invoice_number,
                customer_id: r.customer_id,
                customer_code: r.customer_code,
                customer_name: r.customer_name,
                customer_segment: r.customer_segment,
                branch_id: r.branch_id,
                branch_code: r.branch_code,
                sales_user_id: r.sales_user_id,
                due_date: r.due_date,
                days_overdue,
                bucket,
                outstanding_amount: outstanding,
                currency: r.currency,
            });
        }

        let grand = scale4(b0 + b31 + b61 + b90);
        Ok(ArAgingReport {
            as_of_date,
            bucket_0_30_total: b0,
            bucket_31_60_total: b31,
            bucket_61_90_total: b61,
            bucket_over_90_total: b90,
            grand_total_outstanding: grand,
            rows: out_rows,
        })
    }

    pub async fn list_journal_export_rows(
        pool: &PgPool,
        from_date: Option<NaiveDate>,
        to_date: Option<NaiveDate>,
    ) -> Result<Vec<JournalExportRow>, DbError> {
        let rows = sqlx::query!(
            r#"
            SELECT
                je.entry_number,
                je.entry_date,
                je.reference_type,
                jel.account_code,
                coa.name AS account_name,
                jel.debit,
                jel.credit,
                je.currency,
                jel.memo
            FROM journal_entries je
            INNER JOIN journal_entry_lines jel ON jel.journal_entry_id = je.id
            INNER JOIN chart_of_accounts coa ON coa.code = jel.account_code
            WHERE ($1::date IS NULL OR je.entry_date >= $1)
              AND ($2::date IS NULL OR je.entry_date <= $2)
            ORDER BY je.entry_date ASC, je.entry_number ASC, jel.id ASC
            "#,
            from_date,
            to_date,
        )
        .fetch_all(pool)
        .await?;

        Ok(rows
            .into_iter()
            .map(|r| JournalExportRow {
                entry_number: r.entry_number,
                entry_date: r.entry_date,
                reference_type: r.reference_type,
                account_code: r.account_code,
                account_name: r.account_name,
                debit: scale4(r.debit),
                credit: scale4(r.credit),
                currency: r.currency,
                memo: r.memo,
            })
            .collect())
    }

    pub async fn list_invoice_export_rows(
        pool: &PgPool,
        from_date: Option<NaiveDate>,
        to_date: Option<NaiveDate>,
    ) -> Result<Vec<InvoiceExportRow>, DbError> {
        let rows = sqlx::query!(
            r#"
            SELECT
                i.invoice_number,
                c.customer_code,
                c.full_name AS customer_name,
                c.customer_type AS customer_segment,
                COALESCE(b.code, '') AS "branch_code!",
                i.issue_date,
                i.due_date,
                i.total_amount,
                i.paid_amount,
                i.status,
                i.currency
            FROM invoices i
            INNER JOIN customers c ON c.id = i.customer_id
            LEFT JOIN branches b ON b.id = i.branch_id
            WHERE ($1::date IS NULL OR i.issue_date >= $1)
              AND ($2::date IS NULL OR i.issue_date <= $2)
            ORDER BY i.issue_date ASC, i.invoice_number ASC
            "#,
            from_date,
            to_date,
        )
        .fetch_all(pool)
        .await?;

        Ok(rows
            .into_iter()
            .map(|r| InvoiceExportRow {
                invoice_number: r.invoice_number,
                customer_code: r.customer_code,
                customer_name: r.customer_name,
                customer_segment: r.customer_segment,
                branch_code: r.branch_code,
                issue_date: r.issue_date,
                due_date: r.due_date,
                total_amount: scale4(r.total_amount),
                paid_amount: scale4(r.paid_amount),
                status: r.status,
                currency: r.currency,
            })
            .collect())
    }
}
