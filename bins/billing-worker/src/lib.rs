pub mod delivery;
pub mod storage;

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use std::time::Instant;
use telcore_core::{calculate_invoice_draft, resolve_billing_period, TraceId};
use telcore_db::billing::BillingRepo;
use telcore_events::EventEnvelope;
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct BillingWorkerConfig {
    pub database_url: String,
    pub nats_url: String,
    pub stream_name: String,
    pub durable_name: String,
    pub chunk_size: usize,
    pub due_days: u32,
}

impl BillingWorkerConfig {
    pub fn from_env() -> Result<Self, anyhow::Error> {
        let database_url = std::env::var("DATABASE_URL")
            .unwrap_or_else(|_| "postgres://telcore:telcore@127.0.0.1:5432/telcore".to_string());
        let nats_url =
            std::env::var("NATS_URL").unwrap_or_else(|_| "nats://127.0.0.1:4222".to_string());
        let stream_name =
            std::env::var("BILLING_NATS_STREAM").unwrap_or_else(|_| "TELCORE_BILLING".to_string());
        let durable_name =
            std::env::var("BILLING_NATS_DURABLE").unwrap_or_else(|_| "billing_worker".to_string());
        let chunk_size = std::env::var("BILLING_BATCH_CHUNK_SIZE")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(1000);
        let due_days = std::env::var("BILLING_INVOICE_DUE_DAYS")
            .ok()
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(14);

        Ok(Self {
            database_url,
            nats_url,
            stream_name,
            durable_name,
            chunk_size,
            due_days,
        })
    }
}

#[derive(Debug, Clone, Copy)]
pub struct BillingBatchConfig {
    pub chunk_size: usize,
    pub due_days: u32,
    pub enqueue_outbox: bool,
}

impl Default for BillingBatchConfig {
    fn default() -> Self {
        Self {
            chunk_size: 1000,
            due_days: 14,
            enqueue_outbox: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BillingBatchReport {
    pub billing_run_id: Uuid,
    pub run_date: NaiveDate,
    pub eligible_count: usize,
    pub created_count: usize,
    pub skipped_duplicate_count: usize,
    pub elapsed_ms: u128,
}

/// Processes a billing event within a tracing span correlated to its `trace_id`.
pub fn process_event_with_trace<T>(envelope: &EventEnvelope<T>) -> TraceId {
    let span = tracing::info_span!(
        "billing_worker_event",
        trace_id = %envelope.trace_id,
        event_id = %envelope.event_id,
        event_type = %envelope.event_type,
        idempotency_key = %envelope.idempotency_key,
    );
    let _guard = span.enter();
    metrics::counter!(
        "telcore_billing_worker_events_total",
        "event_type" => envelope.event_type.clone()
    )
    .increment(1);
    tracing::info!("billing-worker correlated event");
    envelope.trace_id.clone()
}

/// Executes an idempotent scheduled billing batch run for `run_date` across all active subscriptions.
pub async fn run_billing_batch(
    pool: &PgPool,
    run_date: NaiveDate,
    trace_id: &TraceId,
    config: &BillingBatchConfig,
) -> Result<BillingBatchReport, anyhow::Error> {
    let started = Instant::now();
    let chunk_size = config.chunk_size.clamp(1, 5000) as i64;
    let run = BillingRepo::create_billing_run(pool, run_date, trace_id.as_str()).await?;

    let mut after_id: Option<Uuid> = None;
    let mut eligible_count: usize = 0;
    let mut created_count: usize = 0;
    let mut skipped_duplicate_count: usize = 0;

    let batch_result: Result<(), anyhow::Error> = async {
        loop {
            let chunk =
                BillingRepo::fetch_active_billable_chunk(pool, after_id, chunk_size).await?;
            if chunk.is_empty() {
                break;
            }
            after_id = chunk.last().map(|item| item.subscription_id);

            let mut drafts = Vec::with_capacity(chunk.len());
            for item in &chunk {
                let Some(period) = resolve_billing_period(
                    item.billing_model,
                    item.billing_cycle_type,
                    item.activation_date,
                    run_date,
                )?
                else {
                    continue;
                };

                let draft = calculate_invoice_draft(item, period, run_date, config.due_days)?;
                drafts.push(draft);
            }

            eligible_count += drafts.len();

            if !drafts.is_empty() {
                let summary = BillingRepo::insert_invoices_batch(
                    pool,
                    run.id,
                    &drafts,
                    trace_id.as_str(),
                    config.enqueue_outbox,
                )
                .await?;
                created_count += summary.inserted_count;
                skipped_duplicate_count += summary.skipped_duplicate_count;
            }
        }
        Ok(())
    }
    .await;

    if let Err(err) = batch_result {
        let _ = BillingRepo::complete_billing_run(
            pool,
            run.id,
            "failed",
            eligible_count as i32,
            created_count as i32,
            skipped_duplicate_count as i32,
        )
        .await;
        return Err(err);
    }

    BillingRepo::complete_billing_run(
        pool,
        run.id,
        "completed",
        eligible_count as i32,
        created_count as i32,
        skipped_duplicate_count as i32,
    )
    .await?;

    let elapsed = started.elapsed();
    metrics::counter!("telcore_billing_invoices_created_total").increment(created_count as u64);
    metrics::counter!("telcore_billing_invoices_skipped_total")
        .increment(skipped_duplicate_count as u64);
    metrics::histogram!("telcore_billing_batch_duration_seconds").record(elapsed.as_secs_f64());

    tracing::info!(
        trace_id = %trace_id,
        billing_run_id = %run.id,
        run_date = %run_date,
        eligible_count,
        created_count,
        skipped_duplicate_count,
        elapsed_ms = elapsed.as_millis() as u64,
        "billing batch completed"
    );

    Ok(BillingBatchReport {
        billing_run_id: run.id,
        run_date,
        eligible_count,
        created_count,
        skipped_duplicate_count,
        elapsed_ms: elapsed.as_millis(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use telcore_core::IdempotencyKey;

    #[test]
    fn billing_worker_correlates_event_trace_id() {
        let trace_id = TraceId::parse("trace-billing-001").expect("trace");
        let idem = IdempotencyKey::parse("billing-idem-001").expect("idem");
        let env = EventEnvelope::new("billing.cycle.triggered", trace_id.clone(), idem, "ok");

        let correlated = process_event_with_trace(&env);
        assert_eq!(correlated, trace_id);
    }

    #[sqlx::test(migrations = "../../crates/db/migrations")]
    async fn billing_batch_retry_same_period_produces_zero_duplicates(pool: PgPool) {
        let branch_id: Uuid = sqlx::query_scalar(
            "INSERT INTO branches (code, name) VALUES ('BR-BW-01', 'Batch Branch') RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .expect("branch");

        let customer_id: Uuid = sqlx::query_scalar(
            r#"
            INSERT INTO customers (customer_code, customer_type, full_name, nik, email, phone, billing_address)
            VALUES ('CUST-BW-01', 'residential', 'Siti Batch', '3174011203900099', 'siti@example.com', '081200001111', 'Jl. Batch 1')
            RETURNING id
            "#,
        )
        .fetch_one(&pool)
        .await
        .expect("customer");

        let location_id: Uuid = sqlx::query_scalar(
            r#"
            INSERT INTO customer_service_locations (customer_id, branch_id, site_label, installation_address)
            VALUES ($1, $2, 'Utama', 'Jl. Batch 1')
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
            VALUES ('PKG-BW-50', 'Home 50Mbps', 50, 25, 'IDR', 150000.0000, 300000.0000, 'bronze', 'prof-50m')
            RETURNING id
            "#,
        )
        .fetch_one(&pool)
        .await
        .expect("package");

        let addon_id: Uuid = sqlx::query_scalar(
            r#"
            INSERT INTO service_addons (code, name, addon_kind, currency, otc_amount, mrc_amount)
            VALUES ('ADD-BW-IP', 'Static IP', 'static_public_ip', 'IDR', 0.0000, 75000.0000)
            RETURNING id
            "#,
        )
        .fetch_one(&pool)
        .await
        .expect("addon");

        // Sub 1: Prepaid CalendarFirst activated 2026-03-01
        let sub1_id: Uuid = sqlx::query_scalar(
            r#"
            INSERT INTO subscriptions (
                subscription_code, customer_id, service_location_id, package_id,
                status, discount_amount, effective_date, billing_model, billing_cycle_type, billing_day
            )
            VALUES ('SUB-BW-01', $1, $2, $3, 'active', 0.0000, '2026-03-01T00:00:00Z', 'prepaid', 'calendar_first', 1)
            RETURNING id
            "#,
        )
        .bind(customer_id)
        .bind(location_id)
        .bind(pkg_id)
        .fetch_one(&pool)
        .await
        .expect("sub 1");

        sqlx::query(
            "INSERT INTO subscription_addons (subscription_id, addon_id, quantity) VALUES ($1, $2, 1)",
        )
        .bind(sub1_id)
        .bind(addon_id)
        .execute(&pool)
        .await
        .expect("sub1 addon");

        // Sub 2: Postpaid CalendarFirst activated 2026-02-15 (14/28 days in Feb 2026 -> 50% prorata)
        sqlx::query(
            r#"
            INSERT INTO subscriptions (
                subscription_code, customer_id, service_location_id, package_id,
                status, discount_amount, effective_date, billing_model, billing_cycle_type, billing_day
            )
            VALUES ('SUB-BW-02', $1, $2, $3, 'active', 0.0000, '2026-02-15T00:00:00Z', 'postpaid', 'calendar_first', 1)
            "#,
        )
        .bind(customer_id)
        .bind(location_id)
        .bind(pkg_id)
        .execute(&pool)
        .await
        .expect("sub 2");

        // Sub 3: Prepaid Anniversary activated 2026-02-01
        sqlx::query(
            r#"
            INSERT INTO subscriptions (
                subscription_code, customer_id, service_location_id, package_id,
                status, discount_amount, effective_date, billing_model, billing_cycle_type, billing_day
            )
            VALUES ('SUB-BW-03', $1, $2, $3, 'active', 0.0000, '2026-02-01T00:00:00Z', 'prepaid', 'anniversary', 1)
            "#,
        )
        .bind(customer_id)
        .bind(location_id)
        .bind(pkg_id)
        .execute(&pool)
        .await
        .expect("sub 3");

        let run_date = NaiveDate::from_ymd_opt(2026, 3, 1).expect("date");
        let trace1 = TraceId::parse("trace-batch-run-1").expect("trace");
        let cfg = BillingBatchConfig::default();

        let report1 = run_billing_batch(&pool, run_date, &trace1, &cfg)
            .await
            .expect("first batch run");
        assert_eq!(report1.eligible_count, 3);
        assert_eq!(report1.created_count, 3);
        assert_eq!(report1.skipped_duplicate_count, 0);

        // Retry exact same period -> 0 duplicate invoices!
        let trace2 = TraceId::parse("trace-batch-run-2").expect("trace");
        let report2 = run_billing_batch(&pool, run_date, &trace2, &cfg)
            .await
            .expect("second batch run");
        assert_eq!(report2.eligible_count, 3);
        assert_eq!(report2.created_count, 0);
        assert_eq!(report2.skipped_duplicate_count, 3);

        let total_invoices: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM invoices")
            .fetch_one(&pool)
            .await
            .expect("count invoices");
        assert_eq!(total_invoices, 3);

        let outbox_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM outbox_events WHERE event_type = 'billing.invoice.issued'",
        )
        .fetch_one(&pool)
        .await
        .expect("count outbox");
        assert_eq!(outbox_count, 3);
    }

    #[sqlx::test(migrations = "../../crates/db/migrations")]
    async fn load_test_generates_10000_invoices_under_5_minutes_and_retry_creates_zero_duplicates(
        pool: PgPool,
    ) {
        let branch_id: Uuid = sqlx::query_scalar(
            "INSERT INTO branches (code, name) VALUES ('BR-LOAD-01', 'Load Branch') RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .expect("branch");

        let customer_id: Uuid = sqlx::query_scalar(
            r#"
            INSERT INTO customers (customer_code, customer_type, full_name, nik, email, phone, billing_address)
            VALUES ('CUST-LOAD-01', 'corporate', 'PT Load Test', NULL, 'load@example.com', '081299990000', 'Jl. Load 1')
            RETURNING id
            "#,
        )
        .fetch_one(&pool)
        .await
        .expect("customer");

        let location_id: Uuid = sqlx::query_scalar(
            r#"
            INSERT INTO customer_service_locations (customer_id, branch_id, site_label, installation_address)
            VALUES ($1, $2, 'DC-1', 'Jl. Load 1')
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
            VALUES ('PKG-LOAD-100', 'Bulk 100Mbps', 100, 100, 'IDR', 0.0000, 350000.0000, 'gold', 'prof-load-100m')
            RETURNING id
            "#,
        )
        .fetch_one(&pool)
        .await
        .expect("pkg");

        // Fast set-based seed of 10,000 active subscriptions
        sqlx::query(
            r#"
            INSERT INTO subscriptions (
                subscription_code, customer_id, service_location_id, package_id,
                status, discount_amount, effective_date, billing_model, billing_cycle_type, billing_day
            )
            SELECT
                'SUB-LOAD-' || LPAD(g::text, 5, '0'),
                $1,
                $2,
                $3,
                'active',
                0.0000,
                '2026-03-01T00:00:00Z',
                CASE WHEN g % 2 = 0 THEN 'prepaid' ELSE 'postpaid' END,
                'calendar_first',
                1
            FROM generate_series(1, 10000) AS g
            "#,
        )
        .bind(customer_id)
        .bind(location_id)
        .bind(pkg_id)
        .execute(&pool)
        .await
        .expect("seed 10k subscriptions");

        let run_date = NaiveDate::from_ymd_opt(2026, 4, 1).expect("run date");
        let trace1 = TraceId::parse("trace-load-10k-1").expect("trace");
        let cfg = BillingBatchConfig {
            chunk_size: 1000,
            due_days: 14,
            enqueue_outbox: true,
        };

        let report1 = run_billing_batch(&pool, run_date, &trace1, &cfg)
            .await
            .expect("10k batch run");
        assert_eq!(report1.eligible_count, 10_000);
        assert_eq!(report1.created_count, 10_000);
        assert_eq!(report1.skipped_duplicate_count, 0);
        assert!(
            Duration::from_millis(report1.elapsed_ms as u64) < Duration::from_secs(300),
            "10,000 invoices must complete in under 5 minutes (300s), took {}ms",
            report1.elapsed_ms
        );

        // Retry batch -> 0 duplicates
        let trace2 = TraceId::parse("trace-load-10k-2").expect("trace");
        let report2 = run_billing_batch(&pool, run_date, &trace2, &cfg)
            .await
            .expect("10k retry run");
        assert_eq!(report2.created_count, 0);
        assert_eq!(report2.skipped_duplicate_count, 10_000);
    }

    #[sqlx::test(migrations = "../../crates/db/migrations")]
    async fn invoice_issued_via_jetstream_generates_pdf_and_retries_transient_email_wa_failures(
        pool: PgPool,
    ) {
        use crate::delivery::{
            handle_invoice_issued_event, retry_due_notifications, DeliveryError, EmailMessage,
            EmailProvider, WhatsAppMessage, WhatsAppProvider,
        };
        use crate::storage::{LocalFsObjectStorage, ObjectStorage};
        use chrono::Utc;
        use futures::future::BoxFuture;
        use rust_decimal::Decimal;
        use std::str::FromStr;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        use telcore_core::TaxRate;
        use telcore_events::JetStreamBus;

        struct FlakyEmailProvider {
            attempts: Arc<AtomicUsize>,
        }
        impl EmailProvider for FlakyEmailProvider {
            fn send_email<'a>(
                &'a self,
                msg: &'a EmailMessage,
            ) -> BoxFuture<'a, Result<String, DeliveryError>> {
                Box::pin(async move {
                    let n = self.attempts.fetch_add(1, Ordering::SeqCst) + 1;
                    assert!(
                        msg.attachment_pdf.starts_with(b"%PDF-1.4"),
                        "email must attach valid PDF"
                    );
                    if n == 1 {
                        Err(DeliveryError::Transient(
                            "SMTP 421 temporary timeout".to_string(),
                        ))
                    } else {
                        Ok(format!("smtp-msg-{n}"))
                    }
                })
            }
        }

        struct OkWhatsAppProvider {
            attempts: Arc<AtomicUsize>,
        }
        impl WhatsAppProvider for OkWhatsAppProvider {
            fn send_whatsapp<'a>(
                &'a self,
                msg: &'a WhatsAppMessage,
            ) -> BoxFuture<'a, Result<String, DeliveryError>> {
                Box::pin(async move {
                    let n = self.attempts.fetch_add(1, Ordering::SeqCst) + 1;
                    assert!(!msg.pdf_storage_key.is_empty());
                    Ok(format!("wa-msg-{n}"))
                })
            }
        }

        let branch_id: Uuid = sqlx::query_scalar(
            "INSERT INTO branches (code, name) VALUES ('JKT', 'Jakarta Pusat') RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .expect("branch");

        let customer_id: Uuid = sqlx::query_scalar(
            r#"
            INSERT INTO customers (customer_code, customer_type, full_name, nik, email, phone, billing_address)
            VALUES ('CUST-PDF-01', 'residential', 'Rina Distribusi', '3174011203900077', 'rina@example.com', '081277778888', 'Jl. Sudirman No. 7')
            RETURNING id
            "#,
        )
        .fetch_one(&pool)
        .await
        .expect("customer");

        let location_id: Uuid = sqlx::query_scalar(
            r#"
            INSERT INTO customer_service_locations (customer_id, branch_id, site_label, installation_address)
            VALUES ($1, $2, 'Rumah Rina', 'Jl. Sudirman No. 7')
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
            VALUES ('PKG-PDF-100', 'Fiber 100Mbps', 100, 50, 'IDR', 0.0000, 300000.0000, 'gold', 'prof-100m')
            RETURNING id
            "#,
        )
        .fetch_one(&pool)
        .await
        .expect("package");

        let addon_id: Uuid = sqlx::query_scalar(
            r#"
            INSERT INTO service_addons (code, name, addon_kind, currency, otc_amount, mrc_amount)
            VALUES ('ADD-PDF-IP', 'Static Public IP', 'static_public_ip', 'IDR', 0.0000, 100000.0000)
            RETURNING id
            "#,
        )
        .fetch_one(&pool)
        .await
        .expect("addon");

        // Postpaid CalendarFirst activated Feb 15, 2026 -> 14/28 days in Feb 2026 (50% prorata)
        let sub_id: Uuid = sqlx::query_scalar(
            r#"
            INSERT INTO subscriptions (
                subscription_code, customer_id, service_location_id, package_id,
                status, discount_amount, effective_date, billing_model, billing_cycle_type, billing_day
            )
            VALUES ('SUB-PDF-01', $1, $2, $3, 'active', 0.0000, '2026-02-15T00:00:00Z', 'postpaid', 'calendar_first', 1)
            RETURNING id
            "#,
        )
        .bind(customer_id)
        .bind(location_id)
        .bind(pkg_id)
        .fetch_one(&pool)
        .await
        .expect("sub");

        sqlx::query(
            "INSERT INTO subscription_addons (subscription_id, addon_id, quantity) VALUES ($1, $2, 1)",
        )
        .bind(sub_id)
        .bind(addon_id)
        .execute(&pool)
        .await
        .expect("sub addon");

        // 1. Run billing batch (must succeed with sequential invoice number INV-JKT-202603-000001)
        let run_date = NaiveDate::from_ymd_opt(2026, 3, 1).expect("date");
        let trace_id = TraceId::parse("trace-pdf-dist-001").expect("trace");
        let report = run_billing_batch(&pool, run_date, &trace_id, &BillingBatchConfig::default())
            .await
            .expect("billing batch");
        assert_eq!(report.created_count, 1);

        let invoices = BillingRepo::list_invoices_for_subscription(&pool, sub_id)
            .await
            .expect("list invoices");
        assert_eq!(invoices.len(), 1);
        let inv = &invoices[0];
        assert_eq!(inv.invoice_number, "INV-JKT-202603-000001");

        // 2. Publish and consume `billing.invoice.issued` over real NATS JetStream
        let nats_url =
            std::env::var("NATS_URL").unwrap_or_else(|_| "nats://127.0.0.1:4222".to_string());
        let bus = JetStreamBus::connect(&nats_url)
            .await
            .expect("connect nats");
        let stream_name = format!(
            "TELCORE_BILLING_PDF_TEST_{}",
            &Uuid::new_v4().simple().to_string()[..8]
        );
        let subject = format!(
            "telcore.billing.pdf.{}.invoice.issued",
            stream_name.to_lowercase()
        );
        bus.ensure_stream(&stream_name, vec![subject.clone()])
            .await
            .expect("ensure stream");

        let idem = IdempotencyKey::parse(&format!("evt-inv-{}", inv.id)).expect("idem");
        let envelope = EventEnvelope::new(
            "invoice.issued",
            trace_id.clone(),
            idem,
            serde_json::json!({ "invoice_id": inv.id }),
        );
        bus.publish(&subject, &envelope)
            .await
            .expect("publish invoice.issued");

        let consumed = bus
            .fetch_next::<serde_json::Value>(&stream_name, "pdf_dist_consumer", &subject)
            .await
            .expect("fetch next")
            .expect("event present");
        let event_invoice_id = Uuid::parse_str(
            consumed.payload["invoice_id"]
                .as_str()
                .expect("invoice_id string"),
        )
        .expect("valid uuid");
        assert_eq!(event_invoice_id, inv.id);

        // 3. Handle invoice.issued -> PDF stored, WhatsApp sent, Email fails transiently & enters retrying
        let tmp_dir = std::env::temp_dir().join(format!("telcore-pdf-test-{}", Uuid::new_v4()));
        let storage = LocalFsObjectStorage::new(&tmp_dir);
        let email_attempts = Arc::new(AtomicUsize::new(0));
        let wa_attempts = Arc::new(AtomicUsize::new(0));
        let email_provider = FlakyEmailProvider {
            attempts: Arc::clone(&email_attempts),
        };
        let wa_provider = OkWhatsAppProvider {
            attempts: Arc::clone(&wa_attempts),
        };
        let ppn_11 = TaxRate::from_fraction(Decimal::from_str("0.11").expect("0.11")).expect("ppn");
        let instructions = vec!["BCA Virtual Account: 880100000099".to_string()];

        let outcome = handle_invoice_issued_event(
            &pool,
            &storage,
            &email_provider,
            &wa_provider,
            event_invoice_id,
            &consumed.trace_id,
            ppn_11,
            &instructions,
        )
        .await
        .expect("handle invoice issued");

        assert_eq!(outcome.email_status.as_deref(), Some("retrying"));
        assert_eq!(outcome.whatsapp_status.as_deref(), Some("sent"));

        // Verify stored PDF contains invoice number, prorata, add-on, PPN, payment instructions
        let pdf_bytes = storage
            .get_object(&outcome.pdf_storage_key)
            .await
            .expect("read stored pdf");
        let pdf_text = String::from_utf8_lossy(&pdf_bytes);
        assert!(pdf_bytes.starts_with(
            b"%PDF-1.4
"
        ));
        assert!(pdf_text.contains("INV-JKT-202603-000001"));
        assert!(pdf_text.contains("Prorata: 14/28 hari"));
        assert!(pdf_text.contains("Static Public IP"));
        assert!(pdf_text.contains("22000.0000")); // 11% PPN on 200,000 DPP (150k pkg + 50k addon)
        assert!(pdf_text.contains("222000.0000")); // Grand total
        assert!(pdf_text.contains("BCA Virtual Account: 880100000099"));

        // 4. Retry due notifications -> Email recovers on attempt 2 and transitions to sent
        let retry_summary = retry_due_notifications(
            &pool,
            &storage,
            &email_provider,
            &wa_provider,
            Utc::now() + chrono::Duration::minutes(10),
            50,
        )
        .await
        .expect("retry due");
        assert_eq!(retry_summary.processed, 1);
        assert_eq!(retry_summary.sent, 1);
        assert_eq!(email_attempts.load(Ordering::SeqCst), 2);
        assert_eq!(wa_attempts.load(Ordering::SeqCst), 1);

        let logs = BillingRepo::list_invoice_notifications(&pool, inv.id)
            .await
            .expect("list logs");
        assert_eq!(logs.len(), 2);
        assert!(logs.iter().all(|l| l.status == "sent"));

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }
}
