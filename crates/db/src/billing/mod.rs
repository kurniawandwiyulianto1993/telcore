pub mod adjustments_tax;
pub mod b2b_finance;
pub mod catalog;
pub mod dunning;
pub mod payments;
pub use b2b_finance::*;

use crate::DbError;
use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{PgPool, Postgres, Transaction};
use std::collections::{BTreeMap, HashMap, HashSet};
use telcore_core::{
    format_sequential_invoice_number, BillableAddon, BillingCycleType, BillingModel, Currency,
    InvoiceDraft, Money, SubscriptionBillableItem,
};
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
    pub branch_id: Option<Uuid>,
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
    pub paid_amount: Decimal,
    pub deposit_applied_amount: Decimal,
    pub status: String,
    pub is_prorated: bool,
    pub billable_days: i32,
    pub cycle_days: i32,
    pub pdf_storage_key: Option<String>,
    pub pdf_generated_at: Option<DateTime<Utc>>,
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InvoiceNotificationRecord {
    pub id: Uuid,
    pub invoice_id: Uuid,
    pub channel: String,
    pub recipient: String,
    pub idempotency_key: String,
    pub status: String,
    pub attempt_count: i32,
    pub max_attempts: i32,
    pub next_attempt_at: DateTime<Utc>,
    pub provider_message_id: Option<String>,
    pub last_error: Option<String>,
    pub sent_at: Option<DateTime<Utc>>,
    pub trace_id: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InvoiceDeliveryContext {
    pub invoice: InvoiceRecord,
    pub items: Vec<InvoiceItemRecord>,
    pub branch_code: String,
    pub branch_name: String,
    pub customer_code: String,
    pub customer_name: String,
    pub customer_email: Option<String>,
    pub customer_phone: String,
    pub billing_address: String,
}

fn parse_currency(raw: &str) -> Result<Currency, DbError> {
    match raw.trim().to_ascii_uppercase().as_str() {
        "IDR" => Ok(Currency::IDR),
        "USD" => Ok(Currency::USD),
        other => Err(DbError::Validation(format!(
            "unsupported currency: {other}"
        ))),
    }
}

pub struct BillingRepo;

impl BillingRepo {
    pub async fn create_billing_run(
        pool: &PgPool,
        run_date: NaiveDate,
        trace_id: &str,
    ) -> Result<BillingRunRecord, DbError> {
        let row = sqlx::query_as!(
            BillingRunRecord,
            r#"
            INSERT INTO billing_runs (run_date, trace_id, status)
            VALUES ($1, $2, 'running')
            RETURNING
                id,
                run_date,
                trace_id,
                status,
                eligible_count,
                created_count,
                skipped_duplicate_count,
                started_at,
                completed_at
            "#,
            run_date,
            trace_id,
        )
        .fetch_one(pool)
        .await?;
        Ok(row)
    }

    pub async fn complete_billing_run(
        pool: &PgPool,
        run_id: Uuid,
        status: &str,
        eligible_count: i32,
        created_count: i32,
        skipped_duplicate_count: i32,
    ) -> Result<BillingRunRecord, DbError> {
        let row = sqlx::query_as!(
            BillingRunRecord,
            r#"
            UPDATE billing_runs
            SET status = $2,
                eligible_count = $3,
                created_count = $4,
                skipped_duplicate_count = $5,
                completed_at = NOW()
            WHERE id = $1
            RETURNING
                id,
                run_date,
                trace_id,
                status,
                eligible_count,
                created_count,
                skipped_duplicate_count,
                started_at,
                completed_at
            "#,
            run_id,
            status,
            eligible_count,
            created_count,
            skipped_duplicate_count,
        )
        .fetch_one(pool)
        .await?;
        Ok(row)
    }

    /// Fetches a deterministic keyset-paginated chunk of active subscriptions
    /// along with their package pricing and attached add-ons.
    pub async fn fetch_active_billable_chunk(
        pool: &PgPool,
        after_subscription_id: Option<Uuid>,
        limit: i64,
    ) -> Result<Vec<SubscriptionBillableItem>, DbError> {
        let capped = limit.clamp(1, 5000);

        let rows = sqlx::query!(
            r#"
            SELECT
                s.id AS subscription_id,
                s.customer_id,
                s.billing_model,
                s.billing_cycle_type,
                s.effective_date,
                s.discount_amount,
                s.otc_billed,
                p.name AS package_name,
                p.currency,
                p.mrc_amount AS package_mrc,
                p.otc_amount AS package_otc
            FROM subscriptions s
            INNER JOIN service_packages p ON p.id = s.package_id
            WHERE s.status = 'active'
              AND ($1::uuid IS NULL OR s.id > $1)
            ORDER BY s.id ASC
            LIMIT $2
            "#,
            after_subscription_id,
            capped,
        )
        .fetch_all(pool)
        .await?;

        if rows.is_empty() {
            return Ok(Vec::new());
        }

        let sub_ids: Vec<Uuid> = rows.iter().map(|r| r.subscription_id).collect();
        let addon_rows = sqlx::query!(
            r#"
            SELECT
                sa.subscription_id,
                sa.addon_id,
                sa.quantity,
                a.name AS addon_name,
                a.currency,
                a.mrc_amount,
                a.otc_amount
            FROM subscription_addons sa
            INNER JOIN service_addons a ON a.id = sa.addon_id
            WHERE sa.subscription_id = ANY($1::uuid[])
            ORDER BY sa.subscription_id ASC, sa.created_at ASC
            "#,
            &sub_ids,
        )
        .fetch_all(pool)
        .await?;

        let mut addons_by_sub: HashMap<Uuid, Vec<BillableAddon>> = HashMap::new();
        for ar in addon_rows {
            let currency = parse_currency(&ar.currency)?;
            let mrc_unit = Money::new(ar.mrc_amount, currency)
                .map_err(|e| DbError::Validation(e.to_string()))?;
            let otc_unit = Money::new(ar.otc_amount, currency)
                .map_err(|e| DbError::Validation(e.to_string()))?;
            addons_by_sub
                .entry(ar.subscription_id)
                .or_default()
                .push(BillableAddon {
                    addon_id: ar.addon_id,
                    name: ar.addon_name,
                    quantity: ar.quantity,
                    mrc_unit,
                    otc_unit,
                });
        }

        let mut result = Vec::with_capacity(rows.len());
        for row in rows {
            let currency = parse_currency(&row.currency)?;
            let billing_model = BillingModel::parse(&row.billing_model)
                .map_err(|e| DbError::Validation(e.to_string()))?;
            let billing_cycle_type = BillingCycleType::parse(&row.billing_cycle_type)
                .map_err(|e| DbError::Validation(e.to_string()))?;
            let package_mrc = Money::new(row.package_mrc, currency)
                .map_err(|e| DbError::Validation(e.to_string()))?;
            let package_otc = Money::new(row.package_otc, currency)
                .map_err(|e| DbError::Validation(e.to_string()))?;
            let discount_amount = Money::new(row.discount_amount, currency)
                .map_err(|e| DbError::Validation(e.to_string()))?;

            result.push(SubscriptionBillableItem {
                subscription_id: row.subscription_id,
                customer_id: row.customer_id,
                currency,
                billing_model,
                billing_cycle_type,
                activation_date: row.effective_date.date_naive(),
                package_name: row.package_name,
                package_mrc,
                package_otc,
                discount_amount,
                addons: addons_by_sub
                    .remove(&row.subscription_id)
                    .unwrap_or_default(),
                include_otc: !row.otc_billed,
            });
        }

        Ok(result)
    }

    /// Atomically allocates `count` gapless sequential invoice numbers for `(branch_id, period_ym)`
    /// inside an active database transaction (row-locked, anti-race condition).
    pub async fn allocate_invoice_numbers_in_tx(
        tx: &mut Transaction<'_, Postgres>,
        branch_id: Uuid,
        branch_code: &str,
        period_ym: &str,
        count: i64,
    ) -> Result<Vec<String>, DbError> {
        if count <= 0 {
            return Ok(Vec::new());
        }

        let end_seq: i64 = sqlx::query_scalar!(
            r#"
            INSERT INTO invoice_sequences (branch_id, period_ym, last_seq)
            VALUES ($1, $2, $3)
            ON CONFLICT (branch_id, period_ym)
            DO UPDATE SET
                last_seq = invoice_sequences.last_seq + EXCLUDED.last_seq,
                updated_at = NOW()
            RETURNING last_seq
            "#,
            branch_id,
            period_ym,
            count,
        )
        .fetch_one(&mut **tx)
        .await?;

        let start_seq = end_seq - count + 1;
        let mut numbers = Vec::with_capacity(count as usize);
        for seq in start_seq..=end_seq {
            let formatted = format_sequential_invoice_number(branch_code, period_ym, seq)
                .map_err(|e| DbError::Validation(e.to_string()))?;
            numbers.push(formatted);
        }
        Ok(numbers)
    }

    /// Atomically inserts a chunk of invoice drafts with gapless per-branch sequential numbering,
    /// `ON CONFLICT (idempotency_key) DO NOTHING`, matching `invoice_items`, `otc_billed` updates,
    /// and optional `billing.invoice.issued` outbox events.
    pub async fn insert_invoices_batch(
        pool: &PgPool,
        billing_run_id: Uuid,
        drafts: &[InvoiceDraft],
        trace_id: &str,
        enqueue_outbox: bool,
    ) -> Result<BatchInsertSummary, DbError> {
        if drafts.is_empty() {
            return Ok(BatchInsertSummary {
                inserted_count: 0,
                skipped_duplicate_count: 0,
            });
        }

        let mut tx = pool.begin().await?;

        // Filter out already-existing idempotency keys BEFORE allocating sequential numbers
        // so retries never waste sequence slots or leave gaps.
        let all_keys: Vec<String> = drafts
            .iter()
            .map(|d| d.idempotency_key.as_str().to_string())
            .collect();
        let existing_keys: HashSet<String> = sqlx::query_scalar!(
            r#"
            SELECT idempotency_key
            FROM invoices
            WHERE idempotency_key = ANY($1::varchar[])
            "#,
            &all_keys,
        )
        .fetch_all(&mut *tx)
        .await?
        .into_iter()
        .collect();

        let new_drafts: Vec<&InvoiceDraft> = drafts
            .iter()
            .filter(|d| !existing_keys.contains(d.idempotency_key.as_str()))
            .collect();

        let pre_skipped = drafts.len().saturating_sub(new_drafts.len());
        if new_drafts.is_empty() {
            tx.commit().await?;
            return Ok(BatchInsertSummary {
                inserted_count: 0,
                skipped_duplicate_count: pre_skipped,
            });
        }

        // Resolve (branch_id, branch_code) for every new subscription in a single query
        let sub_ids: Vec<Uuid> = new_drafts.iter().map(|d| d.subscription_id).collect();
        let branch_rows = sqlx::query!(
            r#"
            SELECT
                s.id AS subscription_id,
                b.id AS branch_id,
                b.code AS branch_code
            FROM subscriptions s
            INNER JOIN customer_service_locations l ON l.id = s.service_location_id
            INNER JOIN branches b ON b.id = l.branch_id
            WHERE s.id = ANY($1::uuid[])
            "#,
            &sub_ids,
        )
        .fetch_all(&mut *tx)
        .await?;

        let branch_by_sub: HashMap<Uuid, (Uuid, String)> = branch_rows
            .into_iter()
            .map(|r| (r.subscription_id, (r.branch_id, r.branch_code)))
            .collect();

        // Group indices by (branch_id, period_ym) in deterministic sorted order to prevent deadlocks
        let mut groups: BTreeMap<(Uuid, String), (String, Vec<usize>)> = BTreeMap::new();
        for (idx, d) in new_drafts.iter().enumerate() {
            let (branch_id, branch_code) =
                branch_by_sub.get(&d.subscription_id).ok_or_else(|| {
                    DbError::Validation(format!(
                        "branch not found for subscription {}",
                        d.subscription_id
                    ))
                })?;
            let period_ym = d.issue_date.format("%Y%m").to_string();
            groups
                .entry((*branch_id, period_ym))
                .or_insert_with(|| (branch_code.clone(), Vec::new()))
                .1
                .push(idx);
        }

        let mut assigned_numbers: Vec<String> = vec![String::new(); new_drafts.len()];
        let mut assigned_branch_ids: Vec<Uuid> = vec![Uuid::nil(); new_drafts.len()];

        for ((branch_id, period_ym), (branch_code, indices)) in groups {
            let nums = Self::allocate_invoice_numbers_in_tx(
                &mut tx,
                branch_id,
                &branch_code,
                &period_ym,
                indices.len() as i64,
            )
            .await?;
            for (idx, num) in indices.into_iter().zip(nums) {
                assigned_numbers[idx] = num;
                assigned_branch_ids[idx] = branch_id;
            }
        }

        let n = new_drafts.len();
        let mut billing_run_ids = Vec::with_capacity(n);
        let mut subscription_ids = Vec::with_capacity(n);
        let mut customer_ids = Vec::with_capacity(n);
        let mut idempotency_keys = Vec::with_capacity(n);
        let mut billing_models = Vec::with_capacity(n);
        let mut billing_cycle_types = Vec::with_capacity(n);
        let mut period_starts = Vec::with_capacity(n);
        let mut period_ends = Vec::with_capacity(n);
        let mut issue_dates = Vec::with_capacity(n);
        let mut due_dates = Vec::with_capacity(n);
        let mut currencies = Vec::with_capacity(n);
        let mut subtotals = Vec::with_capacity(n);
        let mut discounts = Vec::with_capacity(n);
        let mut totals = Vec::with_capacity(n);
        let mut is_prorateds = Vec::with_capacity(n);
        let mut billable_days = Vec::with_capacity(n);
        let mut cycle_days = Vec::with_capacity(n);

        for d in &new_drafts {
            billing_run_ids.push(billing_run_id);
            subscription_ids.push(d.subscription_id);
            customer_ids.push(d.customer_id);
            idempotency_keys.push(d.idempotency_key.as_str().to_string());
            billing_models.push(d.billing_model.as_str().to_string());
            billing_cycle_types.push(d.billing_cycle_type.as_str().to_string());
            period_starts.push(d.period.start);
            period_ends.push(d.period.end);
            issue_dates.push(d.issue_date);
            due_dates.push(d.due_date);
            currencies.push(format!("{:?}", d.currency));
            subtotals.push(d.subtotal_amount.amount());
            discounts.push(d.discount_amount.amount());
            totals.push(d.total_amount.amount());
            is_prorateds.push(d.is_prorated);
            billable_days.push(d.billable_days as i32);
            cycle_days.push(d.period.cycle_days as i32);
        }

        let inserted_rows = sqlx::query!(
            r#"
            INSERT INTO invoices (
                invoice_number,
                billing_run_id,
                branch_id,
                subscription_id,
                customer_id,
                idempotency_key,
                billing_model,
                billing_cycle_type,
                period_start,
                period_end,
                issue_date,
                due_date,
                currency,
                subtotal_amount,
                discount_amount,
                total_amount,
                is_prorated,
                billable_days,
                cycle_days
            )
            SELECT * FROM UNNEST(
                $1::varchar[],
                $2::uuid[],
                $3::uuid[],
                $4::uuid[],
                $5::uuid[],
                $6::varchar[],
                $7::varchar[],
                $8::varchar[],
                $9::date[],
                $10::date[],
                $11::date[],
                $12::date[],
                $13::varchar[],
                $14::numeric(18,4)[],
                $15::numeric(18,4)[],
                $16::numeric(18,4)[],
                $17::bool[],
                $18::int4[],
                $19::int4[]
            )
            ON CONFLICT (idempotency_key) DO NOTHING
            RETURNING id, invoice_number, idempotency_key
            "#,
            &assigned_numbers,
            &billing_run_ids,
            &assigned_branch_ids,
            &subscription_ids,
            &customer_ids,
            &idempotency_keys,
            &billing_models,
            &billing_cycle_types,
            &period_starts,
            &period_ends,
            &issue_dates,
            &due_dates,
            &currencies,
            &subtotals,
            &discounts,
            &totals,
            &is_prorateds,
            &billable_days,
            &cycle_days,
        )
        .fetch_all(&mut *tx)
        .await?;

        let inserted_count = inserted_rows.len();
        let skipped_duplicate_count = drafts.len().saturating_sub(inserted_count);

        if inserted_count == 0 {
            tx.commit().await?;
            return Ok(BatchInsertSummary {
                inserted_count: 0,
                skipped_duplicate_count,
            });
        }

        let inserted_map: HashMap<String, (Uuid, String)> = inserted_rows
            .into_iter()
            .map(|r| (r.idempotency_key, (r.id, r.invoice_number)))
            .collect();

        let mut item_invoice_ids = Vec::new();
        let mut item_kinds = Vec::new();
        let mut item_descriptions = Vec::new();
        let mut item_quantities = Vec::new();
        let mut item_unit_amounts = Vec::new();
        let mut item_line_amounts = Vec::new();
        let mut item_is_prorateds = Vec::new();
        let mut otc_billed_sub_ids = Vec::new();

        let mut ob_aggregate_types = Vec::new();
        let mut ob_aggregate_ids = Vec::new();
        let mut ob_event_types = Vec::new();
        let mut ob_subjects = Vec::new();
        let mut ob_trace_ids = Vec::new();
        let mut ob_payloads = Vec::new();
        let mut ob_max_attempts = Vec::new();

        for d in &new_drafts {
            if let Some((invoice_id, invoice_number)) = inserted_map.get(d.idempotency_key.as_str())
            {
                if d.include_otc {
                    otc_billed_sub_ids.push(d.subscription_id);
                }

                for line in &d.items {
                    item_invoice_ids.push(*invoice_id);
                    item_kinds.push(line.kind.as_str().to_string());
                    item_descriptions.push(line.description.clone());
                    item_quantities.push(line.quantity);
                    item_unit_amounts.push(line.unit_amount.amount());
                    item_line_amounts.push(line.line_amount.amount());
                    item_is_prorateds.push(line.is_prorated);
                }

                if enqueue_outbox {
                    ob_aggregate_types.push("invoice".to_string());
                    ob_aggregate_ids.push(invoice_id.to_string());
                    ob_event_types.push("billing.invoice.issued".to_string());
                    ob_subjects.push("telcore.billing.invoice.issued".to_string());
                    ob_trace_ids.push(trace_id.to_string());
                    ob_payloads.push(json!({
                        "invoice_id": invoice_id,
                        "invoice_number": invoice_number,
                        "subscription_id": d.subscription_id,
                        "customer_id": d.customer_id,
                        "idempotency_key": d.idempotency_key.as_str(),
                        "period_start": d.period.start,
                        "period_end": d.period.end,
                        "due_date": d.due_date,
                        "total_amount": d.total_amount.amount().to_string(),
                        "currency": format!("{:?}", d.currency),
                    }));
                    ob_max_attempts.push(5_i32);
                }
            }
        }

        if !item_invoice_ids.is_empty() {
            sqlx::query!(
                r#"
                INSERT INTO invoice_items (
                    invoice_id,
                    item_kind,
                    description,
                    quantity,
                    unit_amount,
                    line_amount,
                    is_prorated
                )
                SELECT * FROM UNNEST(
                    $1::uuid[],
                    $2::varchar[],
                    $3::varchar[],
                    $4::int4[],
                    $5::numeric(18,4)[],
                    $6::numeric(18,4)[],
                    $7::bool[]
                )
                "#,
                &item_invoice_ids,
                &item_kinds,
                &item_descriptions,
                &item_quantities,
                &item_unit_amounts,
                &item_line_amounts,
                &item_is_prorateds,
            )
            .execute(&mut *tx)
            .await?;
        }

        if !otc_billed_sub_ids.is_empty() {
            sqlx::query!(
                r#"
                UPDATE subscriptions
                SET otc_billed = TRUE,
                    updated_at = NOW()
                WHERE id = ANY($1::uuid[])
                  AND otc_billed = FALSE
                "#,
                &otc_billed_sub_ids,
            )
            .execute(&mut *tx)
            .await?;
        }

        if enqueue_outbox && !ob_aggregate_ids.is_empty() {
            sqlx::query!(
                r#"
                INSERT INTO outbox_events (
                    aggregate_type,
                    aggregate_id,
                    event_type,
                    subject,
                    trace_id,
                    payload,
                    max_attempts
                )
                SELECT * FROM UNNEST(
                    $1::varchar[],
                    $2::varchar[],
                    $3::varchar[],
                    $4::varchar[],
                    $5::varchar[],
                    $6::jsonb[],
                    $7::int4[]
                )
                "#,
                &ob_aggregate_types,
                &ob_aggregate_ids,
                &ob_event_types,
                &ob_subjects,
                &ob_trace_ids,
                &ob_payloads,
                &ob_max_attempts,
            )
            .execute(&mut *tx)
            .await?;
        }

        // Auto-apply positive customer deposit balances to newly issued invoices.
        let inserted_customer_ids: Vec<Uuid> = {
            let mut set = HashSet::new();
            for d in &new_drafts {
                if inserted_map.contains_key(d.idempotency_key.as_str()) {
                    set.insert(d.customer_id);
                }
            }
            let mut ids: Vec<Uuid> = set.into_iter().collect();
            ids.sort();
            ids
        };

        if !inserted_customer_ids.is_empty() {
            let candidates = sqlx::query!(
                r#"
                SELECT DISTINCT ON (customer_id)
                    customer_id,
                    balance_after
                FROM customer_deposit_ledger
                WHERE customer_id = ANY($1::uuid[])
                ORDER BY customer_id, created_at DESC, id DESC
                "#,
                &inserted_customer_ids,
            )
            .fetch_all(&mut *tx)
            .await?;

            let mut positive_customer_ids: Vec<Uuid> = candidates
                .into_iter()
                .filter(|r| r.balance_after > Decimal::ZERO)
                .map(|r| r.customer_id)
                .collect();
            positive_customer_ids.sort();

            if !positive_customer_ids.is_empty() {
                // Lock customer rows in deterministic UUID order to prevent concurrent deposit races
                sqlx::query!(
                    r#"
                    SELECT id
                    FROM customers
                    WHERE id = ANY($1::uuid[])
                    ORDER BY id ASC
                    FOR UPDATE
                    "#,
                    &positive_customer_ids,
                )
                .fetch_all(&mut *tx)
                .await?;

                let locked_balances = sqlx::query!(
                    r#"
                    SELECT DISTINCT ON (customer_id)
                        customer_id,
                        balance_after,
                        currency
                    FROM customer_deposit_ledger
                    WHERE customer_id = ANY($1::uuid[])
                    ORDER BY customer_id, created_at DESC, id DESC
                    "#,
                    &positive_customer_ids,
                )
                .fetch_all(&mut *tx)
                .await?;

                let mut deposit_map: HashMap<Uuid, (Decimal, String)> = locked_balances
                    .into_iter()
                    .filter(|r| r.balance_after > Decimal::ZERO)
                    .map(|r| (r.customer_id, (r.balance_after, r.currency)))
                    .collect();

                for d in &new_drafts {
                    let Some((invoice_id, invoice_number)) =
                        inserted_map.get(d.idempotency_key.as_str())
                    else {
                        continue;
                    };
                    let inv_currency = format!("{:?}", d.currency);
                    let Some((available, dep_currency)) = deposit_map.get_mut(&d.customer_id)
                    else {
                        continue;
                    };
                    if *available <= Decimal::ZERO
                        || *dep_currency != inv_currency
                        || d.total_amount.amount() <= Decimal::ZERO
                    {
                        continue;
                    }

                    let offset = (*available).min(d.total_amount.amount());
                    let new_balance = *available - offset;
                    *available = new_balance;

                    let new_status = if offset >= d.total_amount.amount() {
                        "paid"
                    } else {
                        "partially_paid"
                    };

                    let pay_idem = format!("deposit-offset:{invoice_id}");
                    let pay_notes = format!("Auto-applied customer deposit to {invoice_number}");
                    let payment_id: Uuid = sqlx::query_scalar!(
                        r#"
                        INSERT INTO payments (
                            invoice_id,
                            customer_id,
                            channel,
                            amount,
                            applied_amount,
                            overpayment_amount,
                            currency,
                            status,
                            idempotency_key,
                            verification_notes
                        )
                        VALUES ($1, $2, 'customer_deposit', $3, $3, 0, $4, 'settled', $5, $6)
                        RETURNING id
                        "#,
                        invoice_id,
                        d.customer_id,
                        offset,
                        inv_currency,
                        pay_idem,
                        pay_notes,
                    )
                    .fetch_one(&mut *tx)
                    .await?;

                    let ledger_idem = format!("deposit-debit:{invoice_id}");
                    let ledger_notes = format!("Auto-offset invoice {invoice_number}");
                    sqlx::query!(
                        r#"
                        INSERT INTO customer_deposit_ledger (
                            customer_id,
                            invoice_id,
                            payment_id,
                            entry_type,
                            amount,
                            balance_after,
                            currency,
                            idempotency_key,
                            notes
                        )
                        VALUES ($1, $2, $3, 'debit_invoice_offset', $4, $5, $6, $7, $8)
                        "#,
                        d.customer_id,
                        invoice_id,
                        payment_id,
                        offset,
                        new_balance,
                        inv_currency,
                        ledger_idem,
                        ledger_notes,
                    )
                    .execute(&mut *tx)
                    .await?;

                    sqlx::query!(
                        r#"
                        UPDATE invoices
                        SET paid_amount = paid_amount + $2,
                            deposit_applied_amount = deposit_applied_amount + $2,
                            status = $3,
                            updated_at = NOW()
                        WHERE id = $1
                        "#,
                        invoice_id,
                        offset,
                        new_status,
                    )
                    .execute(&mut *tx)
                    .await?;

                    if new_status == "paid" {
                        let paid_payload = json!({
                            "invoice_id": invoice_id,
                            "invoice_number": invoice_number,
                            "customer_id": d.customer_id,
                            "payment_id": payment_id,
                            "channel": "customer_deposit",
                            "paid_amount": offset.to_string(),
                            "total_amount": d.total_amount.amount().to_string(),
                            "currency": inv_currency,
                        });
                        sqlx::query!(
                            r#"
                            INSERT INTO outbox_events (
                                aggregate_type,
                                aggregate_id,
                                event_type,
                                subject,
                                trace_id,
                                payload,
                                max_attempts
                            )
                            VALUES ('invoice', $1, 'invoice.paid', 'telcore.billing.invoice.paid', $2, $3, 5)
                            "#,
                            invoice_id.to_string(),
                            trace_id,
                            paid_payload,
                        )
                        .execute(&mut *tx)
                        .await?;
                    }
                }
            }
        }

        tx.commit().await?;

        Ok(BatchInsertSummary {
            inserted_count,
            skipped_duplicate_count,
        })
    }

    pub async fn list_invoices(pool: &PgPool, limit: i64) -> Result<Vec<InvoiceRecord>, DbError> {
        let clamped = limit.clamp(1, 200);
        let rows = sqlx::query_as!(
            InvoiceRecord,
            r#"
            SELECT
                id,
                invoice_number,
                billing_run_id,
                branch_id,
                subscription_id,
                customer_id,
                idempotency_key,
                billing_model,
                billing_cycle_type,
                period_start,
                period_end,
                issue_date,
                due_date,
                currency,
                subtotal_amount,
                discount_amount,
                total_amount,
                paid_amount,
                deposit_applied_amount,
                status,
                is_prorated,
                billable_days,
                cycle_days,
                pdf_storage_key,
                pdf_generated_at,
                created_at,
                updated_at
            FROM invoices
            ORDER BY issue_date DESC, created_at DESC
            LIMIT $1
            "#,
            clamped,
        )
        .fetch_all(pool)
        .await?;
        Ok(rows)
    }

    pub async fn list_invoices_for_subscription(
        pool: &PgPool,
        subscription_id: Uuid,
    ) -> Result<Vec<InvoiceRecord>, DbError> {
        let rows = sqlx::query_as!(
            InvoiceRecord,
            r#"
            SELECT
                id,
                invoice_number,
                billing_run_id,
                branch_id,
                subscription_id,
                customer_id,
                idempotency_key,
                billing_model,
                billing_cycle_type,
                period_start,
                period_end,
                issue_date,
                due_date,
                currency,
                subtotal_amount,
                discount_amount,
                total_amount,
                paid_amount,
                deposit_applied_amount,
                status,
                is_prorated,
                billable_days,
                cycle_days,
                pdf_storage_key,
                pdf_generated_at,
                created_at,
                updated_at
            FROM invoices
            WHERE subscription_id = $1
            ORDER BY period_start DESC, created_at DESC
            "#,
            subscription_id,
        )
        .fetch_all(pool)
        .await?;
        Ok(rows)
    }

    pub async fn list_invoice_items(
        pool: &PgPool,
        invoice_id: Uuid,
    ) -> Result<Vec<InvoiceItemRecord>, DbError> {
        let rows = sqlx::query_as!(
            InvoiceItemRecord,
            r#"
            SELECT
                id,
                invoice_id,
                item_kind,
                description,
                quantity,
                unit_amount,
                line_amount,
                is_prorated,
                created_at
            FROM invoice_items
            WHERE invoice_id = $1
            ORDER BY created_at ASC, id ASC
            "#,
            invoice_id,
        )
        .fetch_all(pool)
        .await?;
        Ok(rows)
    }

    pub async fn set_invoice_pdf_storage_key(
        pool: &PgPool,
        invoice_id: Uuid,
        storage_key: &str,
    ) -> Result<(), DbError> {
        sqlx::query!(
            r#"
            UPDATE invoices
            SET pdf_storage_key = $2,
                pdf_generated_at = NOW(),
                updated_at = NOW()
            WHERE id = $1
            "#,
            invoice_id,
            storage_key,
        )
        .execute(pool)
        .await?;
        Ok(())
    }

    pub async fn get_invoice_delivery_context(
        pool: &PgPool,
        invoice_id: Uuid,
    ) -> Result<Option<InvoiceDeliveryContext>, DbError> {
        let row = sqlx::query!(
            r#"
            SELECT
                i.id,
                i.invoice_number,
                i.billing_run_id,
                i.branch_id,
                i.subscription_id,
                i.customer_id,
                i.idempotency_key,
                i.billing_model,
                i.billing_cycle_type,
                i.period_start,
                i.period_end,
                i.issue_date,
                i.due_date,
                i.currency,
                i.subtotal_amount,
                i.discount_amount,
                i.total_amount,
                i.paid_amount,
                i.deposit_applied_amount,
                i.status,
                i.is_prorated,
                i.billable_days,
                i.cycle_days,
                i.pdf_storage_key,
                i.pdf_generated_at,
                i.created_at,
                i.updated_at,
                b.code AS branch_code,
                b.name AS branch_name,
                c.customer_code,
                c.full_name AS customer_name,
                c.email AS customer_email,
                c.phone AS customer_phone,
                c.billing_address
            FROM invoices i
            INNER JOIN customers c ON c.id = i.customer_id
            INNER JOIN subscriptions s ON s.id = i.subscription_id
            INNER JOIN customer_service_locations l ON l.id = s.service_location_id
            INNER JOIN branches b ON b.id = COALESCE(i.branch_id, l.branch_id)
            WHERE i.id = $1
            "#,
            invoice_id,
        )
        .fetch_optional(pool)
        .await?;

        let Some(r) = row else {
            return Ok(None);
        };

        let items = Self::list_invoice_items(pool, invoice_id).await?;
        Ok(Some(InvoiceDeliveryContext {
            invoice: InvoiceRecord {
                id: r.id,
                invoice_number: r.invoice_number,
                billing_run_id: r.billing_run_id,
                branch_id: r.branch_id,
                subscription_id: r.subscription_id,
                customer_id: r.customer_id,
                idempotency_key: r.idempotency_key,
                billing_model: r.billing_model,
                billing_cycle_type: r.billing_cycle_type,
                period_start: r.period_start,
                period_end: r.period_end,
                issue_date: r.issue_date,
                due_date: r.due_date,
                currency: r.currency,
                subtotal_amount: r.subtotal_amount,
                discount_amount: r.discount_amount,
                total_amount: r.total_amount,
                paid_amount: r.paid_amount,
                deposit_applied_amount: r.deposit_applied_amount,
                status: r.status,
                is_prorated: r.is_prorated,
                billable_days: r.billable_days,
                cycle_days: r.cycle_days,
                pdf_storage_key: r.pdf_storage_key,
                pdf_generated_at: r.pdf_generated_at,
                created_at: r.created_at,
                updated_at: r.updated_at,
            },
            items,
            branch_code: r.branch_code,
            branch_name: r.branch_name,
            customer_code: r.customer_code,
            customer_name: r.customer_name,
            customer_email: r.customer_email,
            customer_phone: r.customer_phone,
            billing_address: r.billing_address,
        }))
    }

    pub async fn ensure_invoice_notification(
        pool: &PgPool,
        invoice_id: Uuid,
        channel: &str,
        recipient: &str,
        idempotency_key: &str,
        trace_id: &str,
        max_attempts: i32,
    ) -> Result<InvoiceNotificationRecord, DbError> {
        let max_attempts = max_attempts.max(1);
        let inserted = sqlx::query_as!(
            InvoiceNotificationRecord,
            r#"
            INSERT INTO invoice_notifications (
                invoice_id,
                channel,
                recipient,
                idempotency_key,
                trace_id,
                max_attempts
            )
            VALUES ($1, $2, $3, $4, $5, $6)
            ON CONFLICT (idempotency_key) DO NOTHING
            RETURNING
                id,
                invoice_id,
                channel,
                recipient,
                idempotency_key,
                status,
                attempt_count,
                max_attempts,
                next_attempt_at,
                provider_message_id,
                last_error,
                sent_at,
                trace_id,
                created_at,
                updated_at
            "#,
            invoice_id,
            channel,
            recipient,
            idempotency_key,
            trace_id,
            max_attempts,
        )
        .fetch_optional(pool)
        .await?;

        if let Some(row) = inserted {
            return Ok(row);
        }

        let existing = sqlx::query_as!(
            InvoiceNotificationRecord,
            r#"
            SELECT
                id,
                invoice_id,
                channel,
                recipient,
                idempotency_key,
                status,
                attempt_count,
                max_attempts,
                next_attempt_at,
                provider_message_id,
                last_error,
                sent_at,
                trace_id,
                created_at,
                updated_at
            FROM invoice_notifications
            WHERE idempotency_key = $1
            "#,
            idempotency_key,
        )
        .fetch_one(pool)
        .await?;

        Ok(existing)
    }

    pub async fn mark_notification_sent(
        pool: &PgPool,
        notification_id: Uuid,
        provider_message_id: &str,
    ) -> Result<InvoiceNotificationRecord, DbError> {
        let row = sqlx::query_as!(
            InvoiceNotificationRecord,
            r#"
            UPDATE invoice_notifications
            SET status = 'sent',
                attempt_count = attempt_count + 1,
                provider_message_id = $2,
                last_error = NULL,
                sent_at = NOW(),
                updated_at = NOW()
            WHERE id = $1
            RETURNING
                id,
                invoice_id,
                channel,
                recipient,
                idempotency_key,
                status,
                attempt_count,
                max_attempts,
                next_attempt_at,
                provider_message_id,
                last_error,
                sent_at,
                trace_id,
                created_at,
                updated_at
            "#,
            notification_id,
            provider_message_id,
        )
        .fetch_one(pool)
        .await?;
        Ok(row)
    }

    pub async fn record_notification_failure(
        pool: &PgPool,
        notification_id: Uuid,
        error_message: &str,
        next_attempt_at: DateTime<Utc>,
        permanent_failure: bool,
    ) -> Result<InvoiceNotificationRecord, DbError> {
        let row = sqlx::query_as!(
            InvoiceNotificationRecord,
            r#"
            UPDATE invoice_notifications
            SET attempt_count = attempt_count + 1,
                status = CASE
                    WHEN $4::bool OR (attempt_count + 1) >= max_attempts THEN 'failed'
                    ELSE 'retrying'
                END,
                last_error = $2,
                next_attempt_at = $3,
                updated_at = NOW()
            WHERE id = $1
            RETURNING
                id,
                invoice_id,
                channel,
                recipient,
                idempotency_key,
                status,
                attempt_count,
                max_attempts,
                next_attempt_at,
                provider_message_id,
                last_error,
                sent_at,
                trace_id,
                created_at,
                updated_at
            "#,
            notification_id,
            error_message,
            next_attempt_at,
            permanent_failure,
        )
        .fetch_one(pool)
        .await?;
        Ok(row)
    }

    pub async fn claim_due_notifications(
        pool: &PgPool,
        now: DateTime<Utc>,
        lease_seconds: i64,
        limit: i64,
    ) -> Result<Vec<InvoiceNotificationRecord>, DbError> {
        let capped = limit.clamp(1, 500);
        let lease_until = now + chrono::Duration::seconds(lease_seconds.max(1));
        let rows = sqlx::query_as!(
            InvoiceNotificationRecord,
            r#"
            WITH due AS (
                SELECT id
                FROM invoice_notifications
                WHERE status IN ('pending', 'retrying')
                  AND next_attempt_at <= $1
                ORDER BY next_attempt_at ASC, created_at ASC
                LIMIT $2
                FOR UPDATE SKIP LOCKED
            )
            UPDATE invoice_notifications n
            SET next_attempt_at = $3,
                updated_at = NOW()
            FROM due
            WHERE n.id = due.id
            RETURNING
                n.id,
                n.invoice_id,
                n.channel,
                n.recipient,
                n.idempotency_key,
                n.status,
                n.attempt_count,
                n.max_attempts,
                n.next_attempt_at,
                n.provider_message_id,
                n.last_error,
                n.sent_at,
                n.trace_id,
                n.created_at,
                n.updated_at
            "#,
            now,
            capped,
            lease_until,
        )
        .fetch_all(pool)
        .await?;
        Ok(rows)
    }

    pub async fn list_invoice_notifications(
        pool: &PgPool,
        invoice_id: Uuid,
    ) -> Result<Vec<InvoiceNotificationRecord>, DbError> {
        let rows = sqlx::query_as!(
            InvoiceNotificationRecord,
            r#"
            SELECT
                id,
                invoice_id,
                channel,
                recipient,
                idempotency_key,
                status,
                attempt_count,
                max_attempts,
                next_attempt_at,
                provider_message_id,
                last_error,
                sent_at,
                trace_id,
                created_at,
                updated_at
            FROM invoice_notifications
            WHERE invoice_id = $1
            ORDER BY channel ASC, created_at ASC
            "#,
            invoice_id,
        )
        .fetch_all(pool)
        .await?;
        Ok(rows)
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
            std::slice::from_ref(&draft),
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

    #[sqlx::test(migrations = "./migrations")]
    async fn sequential_invoice_numbering_is_gapless_and_race_free_under_concurrency(pool: PgPool) {
        let branch_id: Uuid = sqlx::query_scalar(
            "INSERT INTO branches (code, name) VALUES ('SEQ', 'Sequence Branch') RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .expect("branch");

        // Rolled-back allocation must NOT leave a gap
        {
            let mut tx = pool.begin().await.expect("begin rollback tx");
            let rolled =
                BillingRepo::allocate_invoice_numbers_in_tx(&mut tx, branch_id, "SEQ", "202604", 3)
                    .await
                    .expect("allocate before rollback");
            assert_eq!(rolled.len(), 3);
            tx.rollback().await.expect("rollback");
        }

        // 10 concurrent transactions allocating 1 invoice number each
        let mut handles = Vec::new();
        for _ in 0..10 {
            let p = pool.clone();
            handles.push(tokio::spawn(async move {
                let mut tx = p.begin().await.expect("begin tx");
                let nums = BillingRepo::allocate_invoice_numbers_in_tx(
                    &mut tx, branch_id, "SEQ", "202604", 1,
                )
                .await
                .expect("allocate");
                tx.commit().await.expect("commit");
                nums
            }));
        }

        let mut all = Vec::new();
        for h in handles {
            all.extend(h.await.expect("join"));
        }
        all.sort();

        let expected: Vec<String> = (1..=10).map(|i| format!("INV-SEQ-202604-{i:06}")).collect();
        assert_eq!(all, expected, "sequence must be gapless and race-free");
    }
}
