use billing_worker::delivery::{
    handle_invoice_issued_event, retry_due_notifications, LoggingEmailProvider,
    LoggingWhatsAppProvider,
};
use billing_worker::storage::LocalFsObjectStorage;
use billing_worker::{
    process_event_with_trace, run_billing_batch, BillingBatchConfig, BillingWorkerConfig,
};
use chrono::{NaiveDate, Utc};
use rust_decimal::Decimal;
use std::str::FromStr;
use telcore_core::TaxRate;
use telcore_db::{create_pool, health_check, DbConfig};
use telcore_events::{observability::init_json_tracing, JetStreamBus};
use uuid::Uuid;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let _ = dotenvy::dotenv();
    init_json_tracing("billing-worker");

    let config = BillingWorkerConfig::from_env()?;
    let db = create_pool(&DbConfig {
        database_url: config.database_url.clone(),
        max_connections: 10,
    })
    .await?;
    health_check(&db).await?;

    let bus = JetStreamBus::connect(&config.nats_url).await?;
    bus.ensure_stream(&config.stream_name, vec!["telcore.billing.>".to_string()])
        .await?;

    let batch_config = BillingBatchConfig {
        chunk_size: config.chunk_size,
        due_days: config.due_days,
        enqueue_outbox: true,
    };

    let pdf_dir =
        std::env::var("INVOICE_PDF_DIR").unwrap_or_else(|_| "/tmp/telcore-invoices".to_string());
    let storage = LocalFsObjectStorage::new(pdf_dir);
    let email_provider = LoggingEmailProvider;
    let wa_provider = LoggingWhatsAppProvider;

    let ppn_fraction = std::env::var("BILLING_PPN_RATE")
        .ok()
        .and_then(|v| Decimal::from_str(&v).ok())
        .unwrap_or_else(|| Decimal::new(11, 2));
    let tax_rate = TaxRate::from_fraction(ppn_fraction)?;
    let payment_instructions =
        vec!["Transfer Virtual Account / QRIS melalui portal pelanggan Telcore".to_string()];

    let mut retry_tick = tokio::time::interval(std::time::Duration::from_secs(15));

    tracing::info!(
        stream = %config.stream_name,
        durable = %config.durable_name,
        chunk_size = config.chunk_size,
        due_days = config.due_days,
        "billing-worker started"
    );

    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {
                tracing::info!("billing-worker shutting down");
                break;
            }
            _ = retry_tick.tick() => {
                if let Err(err) = retry_due_notifications(
                    &db,
                    &storage,
                    &email_provider,
                    &wa_provider,
                    Utc::now(),
                    100,
                )
                .await
                {
                    tracing::error!(error = %err, "billing-worker notification retry tick failed");
                }
            }
            next = bus.fetch_next::<serde_json::Value>(
                &config.stream_name,
                &config.durable_name,
                "telcore.billing.>",
            ) => {
                match next {
                    Ok(Some(envelope)) => {
                        let trace_id = process_event_with_trace(&envelope);
                        match envelope.event_type.as_str() {
                            "billing.cycle.triggered" => {
                                let run_date = envelope
                                    .payload
                                    .get("run_date")
                                    .and_then(|v| v.as_str())
                                    .and_then(|s| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok())
                                    .unwrap_or_else(|| Utc::now().date_naive());

                                if let Err(err) = run_billing_batch(&db, run_date, &trace_id, &batch_config).await {
                                    tracing::error!(
                                        trace_id = %trace_id,
                                        run_date = %run_date,
                                        error = %err,
                                        "billing-worker failed batch run"
                                    );
                                }
                            }
                            "invoice.issued" | "billing.invoice.issued" => {
                                if let Some(inv_id) = envelope
                                    .payload
                                    .get("invoice_id")
                                    .and_then(|v| v.as_str())
                                    .and_then(|s| Uuid::parse_str(s).ok())
                                {
                                    if let Err(err) = handle_invoice_issued_event(
                                        &db,
                                        &storage,
                                        &email_provider,
                                        &wa_provider,
                                        inv_id,
                                        &trace_id,
                                        tax_rate,
                                        &payment_instructions,
                                    )
                                    .await
                                    {
                                        tracing::error!(
                                            trace_id = %trace_id,
                                            invoice_id = %inv_id,
                                            error = %err,
                                            "billing-worker failed invoice PDF/notification dispatch"
                                        );
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                    Ok(None) => {}
                    Err(err) => {
                        tracing::error!(error = %err, "billing-worker failed fetching event");
                        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                    }
                }
            }
        }
    }

    Ok(())
}
