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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::billing::adjustments_tax::{AdjustmentRepo, CreateAdjustmentInput};
    use crate::billing::payments::{GatewayWebhookSettlementInput, PaymentRepo};
    use crate::billing::BillingRepo;
    use crate::test_fixtures::{seed_branch, seed_package, seed_service_location};
    use std::str::FromStr;
    use telcore_core::{
        build_credit_note_journal, build_debit_note_journal, build_invoice_issued_journal,
        build_payment_received_journal, calculate_invoice_draft, resolve_billing_period,
        AdjustmentType, BillingCycleType, BillingModel, PaymentChannel,
    };

    #[sqlx::test(migrations = "./migrations")]
    async fn double_entry_db_invariant_reconciliation_and_ar_aging_filters(pool: PgPool) {
        // 1. Verify DB-level DEFERRABLE INITIALLY DEFERRED trigger rejects unbalanced journal on COMMIT
        let mut bad_tx = pool.begin().await.expect("tx");
        let bad_je_id = Uuid::new_v4();
        sqlx::query(
            r#"
            INSERT INTO journal_entries (
                id, entry_number, entry_date, reference_type, reference_id,
                currency, description, total_debit, total_credit, idempotency_key
            )
            VALUES ($1, 'JE-BAD-1', '2026-03-01', 'invoice_issued', $2, 'IDR', 'Bad test', 100.0000, 100.0000, 'bad-je-1')
            "#,
        )
        .bind(bad_je_id)
        .bind(Uuid::new_v4())
        .execute(&mut *bad_tx)
        .await
        .expect("header");
        sqlx::query(
            "INSERT INTO journal_entry_lines (journal_entry_id, account_code, debit, credit, memo) VALUES ($1, '1120', 100.0000, 0, 'dr'), ($1, '4110', 0, 90.0000, 'cr')",
        )
        .bind(bad_je_id)
        .execute(&mut *bad_tx)
        .await
        .expect("lines");
        assert!(
            bad_tx.commit().await.is_err(),
            "DB constraint trigger must reject unbalanced journal at COMMIT"
        );

        let b_jkt = seed_branch(&pool, "ACCJ", "Jakarta Acc").await;
        let b_sby = seed_branch(&pool, "ACCS", "Surabaya Acc").await;

        let sales_a = Uuid::new_v4();
        let sales_b = Uuid::new_v4();

        let c_corp: Uuid = sqlx::query_scalar(
            r#"
            INSERT INTO customers (customer_code, customer_type, full_name, npwp, email, phone, billing_address, sales_user_id)
            VALUES ('C-ACC-1', 'corporate', 'PT Akuntansi Satu', '0123456789012345', 'acc1@ex.com', '081277770001', 'Jl. 1', $1)
            RETURNING id
            "#,
        )
        .bind(sales_a)
        .fetch_one(&pool)
        .await
        .expect("c1");

        let c_res: Uuid = sqlx::query_scalar(
            r#"
            INSERT INTO customers (customer_code, customer_type, full_name, nik, email, phone, billing_address, sales_user_id)
            VALUES ('C-ACC-2', 'residential', 'Budi Akuntansi', '3174011203900088', 'acc2@ex.com', '081277770002', 'Jl. 2', $1)
            RETURNING id
            "#,
        )
        .bind(sales_b)
        .fetch_one(&pool)
        .await
        .expect("c2");

        let l1 = seed_service_location(&pool, c_corp, b_jkt, "HQ").await;
        let l2 = seed_service_location(&pool, c_res, b_sby, "Home").await;
        let pkg_id = seed_package(&pool, "PKG-ACC-1", "Fiber 500M", "1000000.0000").await;

        let sub1: Uuid = sqlx::query_scalar(
            "INSERT INTO subscriptions (subscription_code, customer_id, service_location_id, package_id, status, discount_amount, effective_date, billing_model, billing_cycle_type, billing_day) VALUES ('SUB-ACC-1', $1, $2, $3, 'active', 0.0000, '2026-01-01T00:00:00Z', 'prepaid', 'calendar_first', 1) RETURNING id",
        )
        .bind(c_corp)
        .bind(l1)
        .bind(pkg_id)
        .fetch_one(&pool)
        .await
        .expect("sub1");
        let sub2: Uuid = sqlx::query_scalar(
            "INSERT INTO subscriptions (subscription_code, customer_id, service_location_id, package_id, status, discount_amount, effective_date, billing_model, billing_cycle_type, billing_day) VALUES ('SUB-ACC-2', $1, $2, $3, 'active', 0.0000, '2026-04-01T00:00:00Z', 'postpaid', 'calendar_first', 1) RETURNING id",
        )
        .bind(c_res)
        .bind(l2)
        .bind(pkg_id)
        .fetch_one(&pool)
        .await
        .expect("sub2");

        let jan_date = NaiveDate::from_ymd_opt(2026, 1, 1).expect("jan");
        let chunk = BillingRepo::fetch_active_billable_chunk(&pool, None, 10)
            .await
            .expect("chunk");
        let item1 = chunk
            .iter()
            .find(|i| i.subscription_id == sub1)
            .expect("s1");
        let p1 = resolve_billing_period(
            BillingModel::Prepaid,
            BillingCycleType::CalendarFirst,
            item1.activation_date,
            jan_date,
        )
        .expect("r1")
        .expect("p1");
        let d1 = calculate_invoice_draft(item1, p1, jan_date, 14).expect("d1");
        let run1 = BillingRepo::create_billing_run(&pool, jan_date, "trace-acc-1")
            .await
            .expect("run1");
        BillingRepo::insert_invoices_batch(&pool, run1.id, &[d1], "trace-acc-1", false)
            .await
            .expect("ins1");

        let may_date = NaiveDate::from_ymd_opt(2026, 5, 1).expect("may");
        let item2 = chunk
            .iter()
            .find(|i| i.subscription_id == sub2)
            .expect("s2");
        let p2 = resolve_billing_period(
            BillingModel::Postpaid,
            BillingCycleType::CalendarFirst,
            item2.activation_date,
            may_date,
        )
        .expect("r2")
        .expect("p2");
        let d2 = calculate_invoice_draft(item2, p2, may_date, 14).expect("d2");
        let run2 = BillingRepo::create_billing_run(&pool, may_date, "trace-acc-2")
            .await
            .expect("run2");
        BillingRepo::insert_invoices_batch(&pool, run2.id, &[d2], "trace-acc-2", false)
            .await
            .expect("ins2");

        let inv1 = &BillingRepo::list_invoices_for_subscription(&pool, sub1)
            .await
            .expect("i1")[0];
        let inv2 = &BillingRepo::list_invoices_for_subscription(&pool, sub2)
            .await
            .expect("i2")[0];

        let je_inv1 = build_invoice_issued_journal(
            inv1.id,
            &inv1.invoice_number,
            c_corp,
            Some(b_jkt),
            inv1.issue_date,
            BillingModel::Prepaid,
            inv1.total_amount,
            Decimal::ZERO,
            &inv1.currency,
        )
        .expect("je1");
        AccountingRepo::post_journal_entry(&pool, &je_inv1)
            .await
            .expect("post je1");

        let je_inv2 = build_invoice_issued_journal(
            inv2.id,
            &inv2.invoice_number,
            c_res,
            Some(b_sby),
            inv2.issue_date,
            BillingModel::Postpaid,
            inv2.total_amount,
            Decimal::ZERO,
            &inv2.currency,
        )
        .expect("je2");
        AccountingRepo::post_journal_entry(&pool, &je_inv2)
            .await
            .expect("post je2");

        let pay1 = PaymentRepo::settle_gateway_payment(
            &pool,
            GatewayWebhookSettlementInput {
                invoice_id: inv1.id,
                channel: PaymentChannel::VaDynamic,
                amount: Decimal::from_str("300000.0000").expect("300k"),
                currency: "IDR".to_string(),
                idempotency_key: "acc-pay-1".to_string(),
                external_reference: Some("PG-ACC-1".to_string()),
                trace_id: "trace-acc-pay".to_string(),
            },
        )
        .await
        .expect("pay1");
        let je_pay1 = build_payment_received_journal(
            pay1.payment.id,
            &inv1.invoice_number,
            c_corp,
            Some(b_jkt),
            jan_date,
            pay1.payment.applied_amount,
            pay1.payment.overpayment_amount,
            &pay1.payment.currency,
        )
        .expect("je pay1");
        AccountingRepo::post_journal_entry(&pool, &je_pay1)
            .await
            .expect("post je pay1");

        let cn1 = AdjustmentRepo::create_adjustment(
            &pool,
            CreateAdjustmentInput {
                invoice_id: inv1.id,
                adjustment_type: AdjustmentType::CreditNote,
                amount: Decimal::from_str("200000.0000").expect("200k"),
                reason: "Koreksi minor".to_string(),
                sla_target_percent: None,
                sla_downtime_minutes: None,
                sla_period_minutes: None,
                idempotency_key: "acc-cn-1".to_string(),
                created_by: None,
                trace_id: "trace-acc-cn".to_string(),
            },
        )
        .await
        .expect("cn1");
        let je_cn1 = build_credit_note_journal(
            cn1.id,
            &cn1.note_number,
            c_corp,
            Some(b_jkt),
            jan_date,
            cn1.amount,
            Decimal::ZERO,
            &cn1.currency,
        )
        .expect("je cn1");
        AccountingRepo::post_journal_entry(&pool, &je_cn1)
            .await
            .expect("post je cn1");

        let dn2 = AdjustmentRepo::create_adjustment(
            &pool,
            CreateAdjustmentInput {
                invoice_id: inv2.id,
                adjustment_type: AdjustmentType::DebitNote,
                amount: Decimal::from_str("100000.0000").expect("100k"),
                reason: "Biaya tambahan".to_string(),
                sla_target_percent: None,
                sla_downtime_minutes: None,
                sla_period_minutes: None,
                idempotency_key: "acc-dn-2".to_string(),
                created_by: None,
                trace_id: "trace-acc-dn".to_string(),
            },
        )
        .await
        .expect("dn2");
        let je_dn2 = build_debit_note_journal(
            dn2.id,
            &dn2.note_number,
            c_res,
            Some(b_sby),
            may_date,
            dn2.amount,
            Decimal::ZERO,
            &dn2.currency,
        )
        .expect("je dn2");
        AccountingRepo::post_journal_entry(&pool, &je_dn2)
            .await
            .expect("post je dn2");

        let recon = AccountingRepo::reconcile_ar_subledger(&pool)
            .await
            .expect("recon");
        assert_eq!(recon.operational_ar_balance.to_string(), "1600000.0000");
        assert_eq!(recon.gl_ar_balance.to_string(), "1600000.0000");
        assert_eq!(recon.discrepancy.to_string(), "0.0000");

        let as_of = NaiveDate::from_ymd_opt(2026, 5, 15).expect("as_of");
        let aging_all = AccountingRepo::ar_aging_report(
            &pool,
            ArAgingFilter {
                as_of_date: Some(as_of),
                ..Default::default()
            },
        )
        .await
        .expect("aging all");
        assert_eq!(aging_all.bucket_over_90_total.to_string(), "500000.0000");
        assert_eq!(aging_all.bucket_0_30_total.to_string(), "1100000.0000");
        assert_eq!(
            aging_all.grand_total_outstanding.to_string(),
            "1600000.0000"
        );

        let aging_filtered = AccountingRepo::ar_aging_report(
            &pool,
            ArAgingFilter {
                as_of_date: Some(as_of),
                customer_segment: Some("corporate".to_string()),
                branch_id: Some(b_jkt),
                sales_user_id: Some(sales_a),
            },
        )
        .await
        .expect("aging filtered");
        assert_eq!(aging_filtered.rows.len(), 1);
        assert_eq!(
            aging_filtered.grand_total_outstanding.to_string(),
            "500000.0000"
        );
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn journal_reference_types_lookup_enforces_fk_and_supports_extensibility(pool: PgPool) {
        // 1. All 17 active reference types must be seeded in journal_reference_types
        let expected_codes = [
            "invoice_issued",
            "payment_received",
            "deposit_applied",
            "credit_note_approved",
            "debit_note_approved",
            "deferred_revenue_recognition",
            "inventory_inbound",
            "inventory_consumed",
            "inventory_scrap",
            "inventory_returned",
            "cpe_replacement_penalty",
            "inventory_opname_adjustment",
            "manual_journal",
            "ap_bill_recorded",
            "ap_bill_paid",
            "fixed_asset_acquired",
            "fixed_asset_depreciation",
        ];

        let seeded_codes: Vec<String> =
            sqlx::query_scalar("SELECT code FROM journal_reference_types ORDER BY code")
                .fetch_all(&pool)
                .await
                .expect("query journal_reference_types");
        for code in expected_codes {
            assert!(
                seeded_codes.iter().any(|c| c == code),
                "missing seeded journal_reference_types code: {code}"
            );
        }

        // 2. Old CHECK constraint must be dropped and FK constraint must exist
        let check_exists: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM pg_constraint WHERE conname = 'journal_entries_reference_type_check')",
        )
        .fetch_one(&pool)
        .await
        .expect("check constraint lookup");
        assert!(
            !check_exists,
            "journal_entries_reference_type_check must be replaced by FK"
        );

        let fk_exists: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM pg_constraint WHERE conname = 'journal_entries_reference_type_fkey' AND contype = 'f')",
        )
        .fetch_one(&pool)
        .await
        .expect("fk constraint lookup");
        assert!(fk_exists, "journal_entries_reference_type_fkey must exist");

        // 3. Valid registered reference_type succeeds
        let mut ok_tx = pool.begin().await.expect("begin ok_tx");
        let ok_je_id = Uuid::new_v4();
        sqlx::query(
            r#"
            INSERT INTO journal_entries (
                id, entry_number, entry_date, reference_type, reference_id,
                currency, description, total_debit, total_credit, idempotency_key
            )
            VALUES ($1, 'JE-FK-OK-1', '2026-03-01', 'invoice_issued', $2, 'IDR', 'Valid ref type', 100.0000, 100.0000, 'fk-ok-1')
            "#,
        )
        .bind(ok_je_id)
        .bind(Uuid::new_v4())
        .execute(&mut *ok_tx)
        .await
        .expect("valid reference_type must be accepted");
        sqlx::query(
            "INSERT INTO journal_entry_lines (journal_entry_id, account_code, debit, credit, memo) VALUES ($1, '1120', 100.0000, 0, 'dr'), ($1, '4110', 0, 100.0000, 'cr')",
        )
        .bind(ok_je_id)
        .execute(&mut *ok_tx)
        .await
        .expect("lines");
        ok_tx.commit().await.expect("commit valid je");

        // 4. Unregistered reference_type is rejected by FK constraint
        let bad_insert = sqlx::query(
            r#"
            INSERT INTO journal_entries (
                id, entry_number, entry_date, reference_type, reference_id,
                currency, description, total_debit, total_credit, idempotency_key
            )
            VALUES ($1, 'JE-FK-BAD-1', '2026-03-01', 'unregistered_future_type', $2, 'IDR', 'Invalid ref type', 100.0000, 100.0000, 'fk-bad-1')
            "#,
        )
        .bind(Uuid::new_v4())
        .bind(Uuid::new_v4())
        .execute(&pool)
        .await;
        assert!(
            bad_insert.is_err(),
            "unregistered reference_type must be rejected by FK"
        );

        // 5. Adding a new domain reference_type via INSERT ON CONFLICT DO NOTHING works without ALTER TABLE
        sqlx::query(
            r#"
            INSERT INTO journal_reference_types (code, description)
            VALUES ('partner_commission_settled', 'Settlement of reseller/partner commission')
            ON CONFLICT (code) DO NOTHING
            "#,
        )
        .execute(&pool)
        .await
        .expect("insert new reference type");

        let mut ext_tx = pool.begin().await.expect("begin ext_tx");
        let ext_je_id = Uuid::new_v4();
        sqlx::query(
            r#"
            INSERT INTO journal_entries (
                id, entry_number, entry_date, reference_type, reference_id,
                currency, description, total_debit, total_credit, idempotency_key
            )
            VALUES ($1, 'JE-FK-EXT-1', '2026-03-02', 'partner_commission_settled', $2, 'IDR', 'New ref type', 50.0000, 50.0000, 'fk-ext-1')
            "#,
        )
        .bind(ext_je_id)
        .bind(Uuid::new_v4())
        .execute(&mut *ext_tx)
        .await
        .expect("newly inserted reference_type must be accepted");
        sqlx::query(
            "INSERT INTO journal_entry_lines (journal_entry_id, account_code, debit, credit, memo) VALUES ($1, '5220', 50.0000, 0, 'dr'), ($1, '2150', 0, 50.0000, 'cr')",
        )
        .bind(ext_je_id)
        .execute(&mut *ext_tx)
        .await
        .expect("ext lines");
        ext_tx.commit().await.expect("commit ext je");

        // 6. ON DELETE RESTRICT prevents deleting referenced lookup row
        let delete_referenced = sqlx::query(
            "DELETE FROM journal_reference_types WHERE code = 'partner_commission_settled'",
        )
        .execute(&pool)
        .await;
        assert!(
            delete_referenced.is_err(),
            "ON DELETE RESTRICT must block deleting a referenced journal_reference_types row"
        );
    }
}
