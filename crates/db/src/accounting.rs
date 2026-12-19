use crate::DbError;
use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use telcore_core::{ArAgingRow, InvoiceExportRow, JournalEntryDraft, JournalExportRow};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArAgingReport {
    pub as_of_date: NaiveDate,
    pub bucket_0_30_total: Decimal,
    pub bucket_31_60_total: Decimal,
    pub bucket_61_90_total: Decimal,
    pub bucket_over_90_total: Decimal,
    pub grand_total_outstanding: Decimal,
    pub rows: Vec<ArAgingRow>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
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

pub struct AccountingRepo;

impl AccountingRepo {
    pub async fn list_coa(_pool: &PgPool) -> Result<Vec<ChartOfAccountRecord>, DbError> {
        Err(DbError::Validation(
            "AccountingRepo::list_coa not implemented yet".to_string(),
        ))
    }

    pub async fn post_journal_entry(
        _pool: &PgPool,
        _draft: &JournalEntryDraft,
    ) -> Result<JournalEntryRecord, DbError> {
        Err(DbError::Validation(
            "AccountingRepo::post_journal_entry not implemented yet".to_string(),
        ))
    }

    pub async fn reconcile_ar_subledger(
        _pool: &PgPool,
    ) -> Result<ArReconciliationSummary, DbError> {
        Err(DbError::Validation(
            "AccountingRepo::reconcile_ar_subledger not implemented yet".to_string(),
        ))
    }

    pub async fn ar_aging_report(
        _pool: &PgPool,
        _filter: ArAgingFilter,
    ) -> Result<ArAgingReport, DbError> {
        Err(DbError::Validation(
            "AccountingRepo::ar_aging_report not implemented yet".to_string(),
        ))
    }

    pub async fn list_journal_export_rows(
        _pool: &PgPool,
        _from_date: Option<NaiveDate>,
        _to_date: Option<NaiveDate>,
    ) -> Result<Vec<JournalExportRow>, DbError> {
        Err(DbError::Validation(
            "AccountingRepo::list_journal_export_rows not implemented yet".to_string(),
        ))
    }

    pub async fn list_invoice_export_rows(
        _pool: &PgPool,
        _from_date: Option<NaiveDate>,
        _to_date: Option<NaiveDate>,
    ) -> Result<Vec<InvoiceExportRow>, DbError> {
        Err(DbError::Validation(
            "AccountingRepo::list_invoice_export_rows not implemented yet".to_string(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adjustments_tax::{AdjustmentRepo, CreateAdjustmentInput};
    use crate::billing::BillingRepo;
    use crate::payments::{GatewayWebhookSettlementInput, PaymentRepo};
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

        // 2. Seed 2 branches, 2 sales users, 2 customers (corporate & residential), 2 invoices (Jan & Apr)
        let b_jkt: Uuid = sqlx::query_scalar(
            "INSERT INTO branches (code, name) VALUES ('ACCJ', 'Jakarta Acc') RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .expect("b1");
        let b_sby: Uuid = sqlx::query_scalar(
            "INSERT INTO branches (code, name) VALUES ('ACCS', 'Surabaya Acc') RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .expect("b2");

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

        let l1: Uuid = sqlx::query_scalar(
            "INSERT INTO customer_service_locations (customer_id, branch_id, site_label, installation_address) VALUES ($1, $2, 'HQ', 'Jl. 1') RETURNING id",
        )
        .bind(c_corp)
        .bind(b_jkt)
        .fetch_one(&pool)
        .await
        .expect("l1");
        let l2: Uuid = sqlx::query_scalar(
            "INSERT INTO customer_service_locations (customer_id, branch_id, site_label, installation_address) VALUES ($1, $2, 'Home', 'Jl. 2') RETURNING id",
        )
        .bind(c_res)
        .bind(b_sby)
        .fetch_one(&pool)
        .await
        .expect("l2");

        let pkg_id: Uuid = sqlx::query_scalar(
            "INSERT INTO service_packages (code, name, download_mbps, upload_mbps, currency, otc_amount, mrc_amount, sla_tier, radius_profile) VALUES ('PKG-ACC-1', 'Fiber 500M', 500, 500, 'IDR', 0.0000, 1000000.0000, 'gold', 'p500') RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .expect("pkg");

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

        // Issue Jan 2026 invoice for sub1 (due Jan 15 -> >90 days overdue on May 15)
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

        // Issue May 2026 invoice for sub2 (postpaid April cycle, due May 15 -> 0 days overdue on May 15)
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

        // Post invoice journals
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

        // Partial payment on inv1 (300,000) + post payment journal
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

        // Approved Credit Note on inv1 (200,000 <= threshold -> auto-approved) + post CN journal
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

        // Approved Debit Note on inv2 (+100,000) + post DN journal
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

        // 3. AR Sub-Ledger Reconciliation MUST show exact 0.0000 discrepancy!
        // inv1 outstanding = 1,000,000 - 300,000 - 200,000 = 500,000
        // inv2 outstanding = 1,000,000 + 100,000 = 1,100,000
        // Total operational AR = 1,600,000.0000 == GL AR 1,600,000.0000 => discrepancy 0.0000
        let recon = AccountingRepo::reconcile_ar_subledger(&pool)
            .await
            .expect("recon");
        assert_eq!(recon.operational_ar_balance.to_string(), "1600000.0000");
        assert_eq!(recon.gl_ar_balance.to_string(), "1600000.0000");
        assert_eq!(recon.discrepancy.to_string(), "0.0000");

        // 4. AR Aging Report on 2026-05-15 (inv1 is >90d overdue, inv2 is 0-30d)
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

        // Filter by corporate segment + branch b_jkt + sales_a -> only inv1 (500,000)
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
}
