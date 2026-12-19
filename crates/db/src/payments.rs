use crate::DbError;
use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use telcore_core::PaymentChannel;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InvoicePaymentChannelRecord {
    pub id: Uuid,
    pub invoice_id: Uuid,
    pub customer_id: Uuid,
    pub channel: String,
    pub provider: String,
    pub bank_code: Option<String>,
    pub account_or_payload: String,
    pub expected_amount: Option<Decimal>,
    pub expires_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaymentRecord {
    pub id: Uuid,
    pub invoice_id: Uuid,
    pub customer_id: Uuid,
    pub channel: String,
    pub amount: Decimal,
    pub applied_amount: Decimal,
    pub overpayment_amount: Decimal,
    pub currency: String,
    pub status: String,
    pub idempotency_key: String,
    pub external_reference: Option<String>,
    pub bank_name: Option<String>,
    pub proof_storage_key: Option<String>,
    pub verified_by: Option<Uuid>,
    pub verified_at: Option<DateTime<Utc>>,
    pub verification_notes: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomerDepositLedgerRecord {
    pub id: Uuid,
    pub customer_id: Uuid,
    pub invoice_id: Option<Uuid>,
    pub payment_id: Option<Uuid>,
    pub entry_type: String,
    pub amount: Decimal,
    pub balance_after: Decimal,
    pub currency: String,
    pub idempotency_key: String,
    pub notes: Option<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaymentReconciliationResult {
    pub payment: PaymentRecord,
    pub invoice_status: String,
    pub invoice_paid_amount: Decimal,
    pub deposit_balance_after: Decimal,
    pub duplicate: bool,
}

#[derive(Debug, Clone)]
pub struct CreatePaymentChannelInput {
    pub invoice_id: Uuid,
    pub channel: PaymentChannel,
    pub bank_code: Option<String>,
    pub provider: String,
    pub expires_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone)]
pub struct GatewayWebhookSettlementInput {
    pub invoice_id: Uuid,
    pub channel: PaymentChannel,
    pub amount: Decimal,
    pub currency: String,
    pub idempotency_key: String,
    pub external_reference: Option<String>,
    pub trace_id: String,
}

#[derive(Debug, Clone)]
pub struct CreateManualPaymentInput {
    pub invoice_id: Uuid,
    pub amount: Decimal,
    pub currency: String,
    pub bank_name: String,
    pub external_reference: Option<String>,
    pub proof_storage_key: String,
    pub idempotency_key: String,
}

#[derive(Debug, Clone)]
pub struct VerifyManualPaymentInput {
    pub payment_id: Uuid,
    pub approve: bool,
    pub verified_by: Uuid,
    pub notes: Option<String>,
    pub trace_id: String,
}

pub struct PaymentRepo;

impl PaymentRepo {
    pub async fn upsert_payment_channel(
        _pool: &PgPool,
        _input: CreatePaymentChannelInput,
    ) -> Result<InvoicePaymentChannelRecord, DbError> {
        todo!("implement PaymentRepo::upsert_payment_channel for Issue #9")
    }

    pub async fn settle_gateway_payment(
        _pool: &PgPool,
        _input: GatewayWebhookSettlementInput,
    ) -> Result<PaymentReconciliationResult, DbError> {
        todo!("implement PaymentRepo::settle_gateway_payment for Issue #9")
    }

    pub async fn create_manual_payment(
        _pool: &PgPool,
        _input: CreateManualPaymentInput,
    ) -> Result<PaymentRecord, DbError> {
        todo!("implement PaymentRepo::create_manual_payment for Issue #9")
    }

    pub async fn verify_manual_payment(
        _pool: &PgPool,
        _input: VerifyManualPaymentInput,
    ) -> Result<PaymentReconciliationResult, DbError> {
        todo!("implement PaymentRepo::verify_manual_payment for Issue #9")
    }

    pub async fn get_customer_deposit_balance(
        _pool: &PgPool,
        _customer_id: Uuid,
    ) -> Result<Decimal, DbError> {
        todo!("implement PaymentRepo::get_customer_deposit_balance for Issue #9")
    }

    pub async fn list_customer_deposit_ledger(
        _pool: &PgPool,
        _customer_id: Uuid,
    ) -> Result<Vec<CustomerDepositLedgerRecord>, DbError> {
        todo!("implement PaymentRepo::list_customer_deposit_ledger for Issue #9")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::billing::BillingRepo;
    use chrono::NaiveDate;
    use std::str::FromStr;
    use telcore_core::{
        calculate_invoice_draft, resolve_billing_period, BillingCycleType, BillingModel,
    };

    #[sqlx::test(migrations = "./migrations")]
    async fn partial_payment_overpayment_deposit_and_auto_offset_on_next_billing_run(pool: PgPool) {
        let branch_id: Uuid = sqlx::query_scalar(
            "INSERT INTO branches (code, name) VALUES ('PAY', 'Payment Branch') RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .expect("branch");

        let customer_id: Uuid = sqlx::query_scalar(
            r#"
            INSERT INTO customers (customer_code, customer_type, full_name, nik, email, phone, billing_address)
            VALUES ('CUST-PAY-01', 'residential', 'Andi Pembayar', '3174011203900055', 'andi@example.com', '081255556666', 'Jl. Bayar 1')
            RETURNING id
            "#,
        )
        .fetch_one(&pool)
        .await
        .expect("customer");

        let location_id: Uuid = sqlx::query_scalar(
            r#"
            INSERT INTO customer_service_locations (customer_id, branch_id, site_label, installation_address)
            VALUES ($1, $2, 'Rumah Andi', 'Jl. Bayar 1')
            RETURNING id
            "#,
        )
        .bind(customer_id)
        .bind(branch_id)
        .fetch_one(&pool)
        .await
        .expect("location");

        let pkg_id: Uuid = sqlx::query_scalar(
            r#"
            INSERT INTO service_packages (code, name, download_mbps, upload_mbps, currency, otc_amount, mrc_amount, sla_tier, radius_profile)
            VALUES ('PKG-PAY-100', 'Fiber 100Mbps', 100, 50, 'IDR', 0.0000, 300000.0000, 'silver', 'prof-100m')
            RETURNING id
            "#,
        )
        .fetch_one(&pool)
        .await
        .expect("pkg");

        let sub_id: Uuid = sqlx::query_scalar(
            r#"
            INSERT INTO subscriptions (
                subscription_code, customer_id, service_location_id, package_id,
                status, discount_amount, effective_date, billing_model, billing_cycle_type, billing_day
            )
            VALUES ('SUB-PAY-01', $1, $2, $3, 'active', 0.0000, '2026-03-01T00:00:00Z', 'prepaid', 'calendar_first', 1)
            RETURNING id
            "#,
        )
        .bind(customer_id)
        .bind(location_id)
        .bind(pkg_id)
        .fetch_one(&pool)
        .await
        .expect("sub");

        // 1. Issue March invoice (300,000.0000)
        let march_date = NaiveDate::from_ymd_opt(2026, 3, 1).expect("march");
        let chunk = BillingRepo::fetch_active_billable_chunk(&pool, None, 10)
            .await
            .expect("chunk");
        let period_mar = resolve_billing_period(
            BillingModel::Prepaid,
            BillingCycleType::CalendarFirst,
            chunk[0].activation_date,
            march_date,
        )
        .expect("resolve")
        .expect("period");
        let draft_mar =
            calculate_invoice_draft(&chunk[0], period_mar, march_date, 14).expect("draft");
        let run_mar = BillingRepo::create_billing_run(&pool, march_date, "trace-mar")
            .await
            .expect("run mar");
        BillingRepo::insert_invoices_batch(&pool, run_mar.id, &[draft_mar], "trace-mar", false)
            .await
            .expect("insert mar");

        let inv_mar = &BillingRepo::list_invoices_for_subscription(&pool, sub_id)
            .await
            .expect("list")[0];

        // 2. Partial payment: 100,000.0000 -> partially_paid
        let r1 = PaymentRepo::settle_gateway_payment(
            &pool,
            GatewayWebhookSettlementInput {
                invoice_id: inv_mar.id,
                channel: PaymentChannel::VaDynamic,
                amount: Decimal::from_str("100000.0000").expect("100k"),
                currency: "IDR".to_string(),
                idempotency_key: "wh-pay-1".to_string(),
                external_reference: Some("VA-REF-1".to_string()),
                trace_id: "trace-pay-1".to_string(),
            },
        )
        .await
        .expect("partial settle");
        assert!(!r1.duplicate);
        assert_eq!(r1.invoice_status, "partially_paid");
        assert_eq!(r1.invoice_paid_amount.to_string(), "100000.0000");
        assert_eq!(r1.deposit_balance_after.to_string(), "0.0000");

        // 3. Second payment: 250,000.0000 -> paid + 50,000.0000 overpayment to deposit + invoice.paid outbox
        let r2 = PaymentRepo::settle_gateway_payment(
            &pool,
            GatewayWebhookSettlementInput {
                invoice_id: inv_mar.id,
                channel: PaymentChannel::Qris,
                amount: Decimal::from_str("250000.0000").expect("250k"),
                currency: "IDR".to_string(),
                idempotency_key: "wh-pay-2".to_string(),
                external_reference: Some("QRIS-REF-2".to_string()),
                trace_id: "trace-pay-2".to_string(),
            },
        )
        .await
        .expect("overpayment settle");
        assert!(!r2.duplicate);
        assert_eq!(r2.invoice_status, "paid");
        assert_eq!(r2.invoice_paid_amount.to_string(), "300000.0000");
        assert_eq!(r2.deposit_balance_after.to_string(), "50000.0000");

        // 4. Duplicate webhook replay -> idempotent, zero double mutation
        let r2_dup = PaymentRepo::settle_gateway_payment(
            &pool,
            GatewayWebhookSettlementInput {
                invoice_id: inv_mar.id,
                channel: PaymentChannel::Qris,
                amount: Decimal::from_str("250000.0000").expect("250k"),
                currency: "IDR".to_string(),
                idempotency_key: "wh-pay-2".to_string(),
                external_reference: Some("QRIS-REF-2".to_string()),
                trace_id: "trace-pay-2-dup".to_string(),
            },
        )
        .await
        .expect("dup settle");
        assert!(r2_dup.duplicate);
        assert_eq!(
            PaymentRepo::get_customer_deposit_balance(&pool, customer_id)
                .await
                .expect("bal")
                .to_string(),
            "50000.0000"
        );

        let paid_events: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM outbox_events WHERE event_type = 'invoice.paid'",
        )
        .fetch_one(&pool)
        .await
        .expect("count paid events");
        assert_eq!(paid_events, 1);

        // 5. Next billing run (April 2026, 300,000.0000) auto-applies 50,000.0000 deposit!
        let april_date = NaiveDate::from_ymd_opt(2026, 4, 1).expect("april");
        let period_apr = resolve_billing_period(
            BillingModel::Prepaid,
            BillingCycleType::CalendarFirst,
            chunk[0].activation_date,
            april_date,
        )
        .expect("resolve apr")
        .expect("period apr");
        let draft_apr =
            calculate_invoice_draft(&chunk[0], period_apr, april_date, 14).expect("draft apr");
        let run_apr = BillingRepo::create_billing_run(&pool, april_date, "trace-apr")
            .await
            .expect("run apr");
        BillingRepo::insert_invoices_batch(&pool, run_apr.id, &[draft_apr], "trace-apr", false)
            .await
            .expect("insert apr");

        let invs = BillingRepo::list_invoices_for_subscription(&pool, sub_id)
            .await
            .expect("list invs");
        assert_eq!(invs.len(), 2);
        let inv_apr = &invs[0]; // ordered by period_start DESC
        assert_eq!(inv_apr.deposit_applied_amount.to_string(), "50000.0000");
        assert_eq!(inv_apr.paid_amount.to_string(), "50000.0000");
        assert_eq!(inv_apr.status, "partially_paid");

        // Deposit balance is now 0.0000 with 2 append-only ledger rows (credit + debit)
        assert_eq!(
            PaymentRepo::get_customer_deposit_balance(&pool, customer_id)
                .await
                .expect("bal after")
                .to_string(),
            "0.0000"
        );
        let ledger = PaymentRepo::list_customer_deposit_ledger(&pool, customer_id)
            .await
            .expect("ledger");
        assert_eq!(ledger.len(), 2);

        // Append-only trigger rejects UPDATE/DELETE on customer_deposit_ledger
        assert!(
            sqlx::query("DELETE FROM customer_deposit_ledger WHERE id = $1")
                .bind(ledger[0].id)
                .execute(&pool)
                .await
                .is_err()
        );
    }
}
