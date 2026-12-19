use crate::DbError;
use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use telcore_core::{InvoiceDraft, SubscriptionBillableItem};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BillingRunRecord {
    pub id: Uuid,
    pub run_date: NaiveDate,
    pub trace_id: String,
    pub status: String,
    pub eligible_count: i32,
    pub created_count: i32,
    pub skipped_duplicate_count: i32,
    pub started_at: DateTime<Utc>,
    pub completed_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InvoiceRecord {
    pub id: Uuid,
    pub invoice_number: String,
    pub billing_run_id: Option<Uuid>,
    pub subscription_id: Uuid,
    pub customer_id: Uuid,
    pub idempotency_key: String,
    pub billing_model: String,
    pub billing_cycle_type: String,
    pub period_start: NaiveDate,
    pub period_end: NaiveDate,
    pub issue_date: NaiveDate,
    pub due_date: NaiveDate,
    pub currency: String,
    pub subtotal_amount: Decimal,
    pub discount_amount: Decimal,
    pub total_amount: Decimal,
    pub status: String,
    pub is_prorated: bool,
    pub billable_days: i32,
    pub cycle_days: i32,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InvoiceItemRecord {
    pub id: Uuid,
    pub invoice_id: Uuid,
    pub item_kind: String,
    pub description: String,
    pub quantity: i32,
    pub unit_amount: Decimal,
    pub line_amount: Decimal,
    pub is_prorated: bool,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BatchInsertSummary {
    pub inserted_count: usize,
    pub skipped_duplicate_count: usize,
}

pub struct BillingRepo;

impl BillingRepo {
    pub async fn create_billing_run(
        _pool: &PgPool,
        _run_date: NaiveDate,
        _trace_id: &str,
    ) -> Result<BillingRunRecord, DbError> {
        todo!("implement BillingRepo::create_billing_run for Issue #7")
    }

    pub async fn complete_billing_run(
        _pool: &PgPool,
        _run_id: Uuid,
        _status: &str,
        _eligible_count: i32,
        _created_count: i32,
        _skipped_duplicate_count: i32,
    ) -> Result<BillingRunRecord, DbError> {
        todo!("implement BillingRepo::complete_billing_run for Issue #7")
    }

    /// Fetches a deterministic keyset-paginated chunk of active subscriptions
    /// along with their package pricing and attached add-ons.
    pub async fn fetch_active_billable_chunk(
        _pool: &PgPool,
        _after_subscription_id: Option<Uuid>,
        _limit: i64,
    ) -> Result<Vec<SubscriptionBillableItem>, DbError> {
        todo!("implement BillingRepo::fetch_active_billable_chunk for Issue #7")
    }

    /// Atomically inserts a chunk of invoice drafts with `ON CONFLICT (idempotency_key) DO NOTHING`,
    /// inserts matching `invoice_items`, marks `subscriptions.otc_billed = TRUE` where applicable,
    /// and optionally enqueues `billing.invoice.issued` outbox events.
    pub async fn insert_invoices_batch(
        _pool: &PgPool,
        _billing_run_id: Uuid,
        _drafts: &[InvoiceDraft],
        _trace_id: &str,
        _enqueue_outbox: bool,
    ) -> Result<BatchInsertSummary, DbError> {
        todo!("implement BillingRepo::insert_invoices_batch for Issue #7")
    }

    pub async fn list_invoices_for_subscription(
        _pool: &PgPool,
        _subscription_id: Uuid,
    ) -> Result<Vec<InvoiceRecord>, DbError> {
        todo!("implement BillingRepo::list_invoices_for_subscription for Issue #7")
    }

    pub async fn list_invoice_items(
        _pool: &PgPool,
        _invoice_id: Uuid,
    ) -> Result<Vec<InvoiceItemRecord>, DbError> {
        todo!("implement BillingRepo::list_invoice_items for Issue #7")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;
    use telcore_core::{
        calculate_invoice_draft, resolve_billing_period, BillingCycleType, BillingModel,
    };

    async fn seed_active_subscription(pool: &PgPool) -> (Uuid, Uuid) {
        let branch_id: Uuid = sqlx::query_scalar(
            "INSERT INTO branches (code, name) VALUES ('BR-BIL-01', 'Billing Branch') RETURNING id",
        )
        .fetch_one(pool)
        .await
        .expect("branch");

        let customer_id: Uuid = sqlx::query_scalar(
            r#"
            INSERT INTO customers (customer_code, customer_type, full_name, nik, email, phone, billing_address)
            VALUES ('CUST-BIL-001', 'residential', 'Budi Billing', '3174011203900001', 'budi.billing@example.com', '081234567890', 'Jl. Billing No. 1')
            RETURNING id
            "#,
        )
        .fetch_one(pool)
        .await
        .expect("customer");

        let location_id: Uuid = sqlx::query_scalar(
            r#"
            INSERT INTO customer_service_locations (customer_id, branch_id, site_label, installation_address)
            VALUES ($1, $2, 'Rumah', 'Jl. Billing No. 1')
            RETURNING id
            "#,
        )
        .bind(customer_id)
        .bind(branch_id)
        .fetch_one(pool)
        .await
        .expect("location");

        let pkg_id: Uuid = sqlx::query_scalar(
            r#"
            INSERT INTO service_packages (code, name, download_mbps, upload_mbps, currency, otc_amount, mrc_amount, sla_tier, radius_profile)
            VALUES ('PKG-BIL-100', 'Fiber 100Mbps', 100, 50, 'IDR', 200000.0000, 300000.0000, 'silver', 'prof-100m')
            RETURNING id
            "#,
        )
        .fetch_one(pool)
        .await
        .expect("pkg");

        let addon_id: Uuid = sqlx::query_scalar(
            r#"
            INSERT INTO service_addons (code, name, addon_kind, currency, otc_amount, mrc_amount)
            VALUES ('ADD-BIL-IP', 'Static Public IP', 'static_public_ip', 'IDR', 0.0000, 100000.0000)
            RETURNING id
            "#,
        )
        .fetch_one(pool)
        .await
        .expect("addon");

        let sub_id: Uuid = sqlx::query_scalar(
            r#"
            INSERT INTO subscriptions (
                subscription_code, customer_id, service_location_id, package_id,
                status, discount_amount, effective_date, billing_model, billing_cycle_type, billing_day
            )
            VALUES ('SUB-BIL-001', $1, $2, $3, 'active', 0.0000, '2026-04-01T00:00:00Z', 'prepaid', 'calendar_first', 1)
            RETURNING id
            "#,
        )
        .bind(customer_id)
        .bind(location_id)
        .bind(pkg_id)
        .fetch_one(pool)
        .await
        .expect("sub");

        sqlx::query(
            "INSERT INTO subscription_addons (subscription_id, addon_id, quantity) VALUES ($1, $2, 1)",
        )
        .bind(sub_id)
        .bind(addon_id)
        .execute(pool)
        .await
        .expect("sub addon");

        (customer_id, sub_id)
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn batch_insert_is_idempotent_and_enforces_invoice_immutability(pool: PgPool) {
        let (_customer_id, sub_id) = seed_active_subscription(&pool).await;

        let chunk = BillingRepo::fetch_active_billable_chunk(&pool, None, 100)
            .await
            .expect("fetch chunk");
        assert_eq!(chunk.len(), 1);
        assert_eq!(chunk[0].subscription_id, sub_id);
        assert_eq!(chunk[0].addons.len(), 1);

        let run_date = NaiveDate::from_ymd_opt(2026, 4, 1).expect("run date");
        let period = resolve_billing_period(
            BillingModel::Prepaid,
            BillingCycleType::CalendarFirst,
            chunk[0].activation_date,
            run_date,
        )
        .expect("resolve")
        .expect("period");

        let draft = calculate_invoice_draft(&chunk[0], period, run_date, 14).expect("draft");

        let run1 = BillingRepo::create_billing_run(&pool, run_date, "trace-bil-1")
            .await
            .expect("run 1");
        let first = BillingRepo::insert_invoices_batch(
            &pool,
            run1.id,
            &[draft.clone()],
            "trace-bil-1",
            true,
        )
        .await
        .expect("first insert");
        assert_eq!(first.inserted_count, 1);
        assert_eq!(first.skipped_duplicate_count, 0);

        // Retry with exact same draft -> 0 duplicates created
        let run2 = BillingRepo::create_billing_run(&pool, run_date, "trace-bil-2")
            .await
            .expect("run 2");
        let second =
            BillingRepo::insert_invoices_batch(&pool, run2.id, &[draft], "trace-bil-2", true)
                .await
                .expect("second insert");
        assert_eq!(second.inserted_count, 0);
        assert_eq!(second.skipped_duplicate_count, 1);

        let invoices = BillingRepo::list_invoices_for_subscription(&pool, sub_id)
            .await
            .expect("list invoices");
        assert_eq!(invoices.len(), 1);
        let inv = &invoices[0];
        // Package MRC 300k + Package OTC 200k + Addon MRC 100k = 600k
        assert_eq!(inv.total_amount.to_string(), "600000.0000");

        let items = BillingRepo::list_invoice_items(&pool, inv.id)
            .await
            .expect("list items");
        assert_eq!(items.len(), 3);

        // Immutability check: UPDATE total_amount must fail
        let update_err = sqlx::query("UPDATE invoices SET total_amount = 1.0000 WHERE id = $1")
            .bind(inv.id)
            .execute(&pool)
            .await;
        assert!(
            update_err.is_err(),
            "mutating issued invoice amount must be rejected by DB trigger"
        );

        // Immutability check: DELETE must fail
        let delete_err = sqlx::query("DELETE FROM invoices WHERE id = $1")
            .bind(inv.id)
            .execute(&pool)
            .await;
        assert!(
            delete_err.is_err(),
            "deleting issued invoice must be rejected by DB trigger"
        );
    }
}
