use crate::storage::ObjectStorage;
use chrono::{DateTime, Duration, Utc};
use futures::future::BoxFuture;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use telcore_core::{
    invoice_pdf_storage_key, render_invoice_pdf, BillingPeriod, Currency, InvoicePdfDocument,
    InvoicePdfLineItem, Money, OutboxRetryPolicy, TaxRate, TraceId,
};
use telcore_db::billing::{BillingRepo, InvoiceDeliveryContext};
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Error)]
pub enum DeliveryError {
    #[error("transient provider failure: {0}")]
    Transient(String),
    #[error("permanent provider failure: {0}")]
    Permanent(String),
}

#[derive(Debug, Clone)]
pub struct EmailMessage {
    pub to: String,
    pub subject: String,
    pub body_text: String,
    pub attachment_filename: String,
    pub attachment_pdf: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct WhatsAppMessage {
    pub phone: String,
    pub body_text: String,
    pub pdf_storage_key: String,
}

pub trait EmailProvider: Send + Sync {
    fn send_email<'a>(
        &'a self,
        msg: &'a EmailMessage,
    ) -> BoxFuture<'a, Result<String, DeliveryError>>;
}

pub trait WhatsAppProvider: Send + Sync {
    fn send_whatsapp<'a>(
        &'a self,
        msg: &'a WhatsAppMessage,
    ) -> BoxFuture<'a, Result<String, DeliveryError>>;
}

/// Default structured-logging Email gateway adapter when external SMTP/API is not configured.
#[derive(Debug, Default)]
pub struct LoggingEmailProvider;

impl EmailProvider for LoggingEmailProvider {
    fn send_email<'a>(
        &'a self,
        msg: &'a EmailMessage,
    ) -> BoxFuture<'a, Result<String, DeliveryError>> {
        Box::pin(async move {
            let msg_id = format!("log-email-{}", Uuid::new_v4());
            tracing::info!(
                to = %msg.to,
                subject = %msg.subject,
                attachment = %msg.attachment_filename,
                pdf_bytes = msg.attachment_pdf.len(),
                provider_message_id = %msg_id,
                "dispatched invoice email"
            );
            Ok(msg_id)
        })
    }
}

/// Default structured-logging WhatsApp gateway adapter when external WA Gateway is not configured.
#[derive(Debug, Default)]
pub struct LoggingWhatsAppProvider;

impl WhatsAppProvider for LoggingWhatsAppProvider {
    fn send_whatsapp<'a>(
        &'a self,
        msg: &'a WhatsAppMessage,
    ) -> BoxFuture<'a, Result<String, DeliveryError>> {
        Box::pin(async move {
            let msg_id = format!("log-wa-{}", Uuid::new_v4());
            tracing::info!(
                phone = %msg.phone,
                pdf_storage_key = %msg.pdf_storage_key,
                provider_message_id = %msg_id,
                "dispatched invoice whatsapp notification"
            );
            Ok(msg_id)
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InvoiceDistributionOutcome {
    pub invoice_id: Uuid,
    pub pdf_storage_key: String,
    pub email_status: Option<String>,
    pub whatsapp_status: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationRetrySummary {
    pub processed: usize,
    pub sent: usize,
    pub rescheduled: usize,
    pub failed: usize,
}

fn parse_currency(raw: &str) -> Result<Currency, anyhow::Error> {
    match raw.trim().to_ascii_uppercase().as_str() {
        "IDR" => Ok(Currency::IDR),
        "USD" => Ok(Currency::USD),
        other => anyhow::bail!("unsupported invoice currency: {other}"),
    }
}

fn build_pdf_document(
    ctx: &InvoiceDeliveryContext,
    tax_rate: TaxRate,
    payment_instructions: &[String],
) -> Result<InvoicePdfDocument, anyhow::Error> {
    let currency = parse_currency(&ctx.invoice.currency)?;
    let items = ctx
        .items
        .iter()
        .map(|it| {
            Ok(InvoicePdfLineItem {
                description: it.description.clone(),
                quantity: it.quantity,
                unit_amount: Money::new(it.unit_amount, currency)?,
                line_amount: Money::new(it.line_amount, currency)?,
                is_prorated: it.is_prorated,
            })
        })
        .collect::<Result<Vec<_>, anyhow::Error>>()?;

    Ok(InvoicePdfDocument {
        invoice_number: ctx.invoice.invoice_number.clone(),
        branch_code: ctx.branch_code.clone(),
        branch_name: ctx.branch_name.clone(),
        customer_name: ctx.customer_name.clone(),
        customer_code: ctx.customer_code.clone(),
        billing_address: ctx.billing_address.clone(),
        period: BillingPeriod {
            start: ctx.invoice.period_start,
            end: ctx.invoice.period_end,
            cycle_days: ctx.invoice.cycle_days as u32,
        },
        issue_date: ctx.invoice.issue_date,
        due_date: ctx.invoice.due_date,
        is_prorated: ctx.invoice.is_prorated,
        billable_days: ctx.invoice.billable_days as u32,
        subtotal_amount: Money::new(ctx.invoice.subtotal_amount, currency)?,
        discount_amount: Money::new(ctx.invoice.discount_amount, currency)?,
        dpp_amount: Money::new(ctx.invoice.total_amount, currency)?,
        tax_rate,
        payment_instructions: payment_instructions.to_vec(),
        items,
    })
}

fn build_email_message(ctx: &InvoiceDeliveryContext, to: &str, pdf_bytes: Vec<u8>) -> EmailMessage {
    EmailMessage {
        to: to.to_string(),
        subject: format!("Tagihan Telcore {}", ctx.invoice.invoice_number),
        body_text: format!(
            "Yth. {}, terlampir tagihan {} periode {} s/d {} (jatuh tempo {}).",
            ctx.customer_name,
            ctx.invoice.invoice_number,
            ctx.invoice.period_start,
            ctx.invoice.period_end,
            ctx.invoice.due_date
        ),
        attachment_filename: format!("{}.pdf", ctx.invoice.invoice_number),
        attachment_pdf: pdf_bytes,
    }
}

fn build_whatsapp_message(ctx: &InvoiceDeliveryContext, storage_key: &str) -> WhatsAppMessage {
    WhatsAppMessage {
        phone: ctx.customer_phone.clone(),
        body_text: format!(
            "Halo {}, tagihan Telcore {} periode {} s/d {} telah terbit. Jatuh tempo: {}.",
            ctx.customer_name,
            ctx.invoice.invoice_number,
            ctx.invoice.period_start,
            ctx.invoice.period_end,
            ctx.invoice.due_date
        ),
        pdf_storage_key: storage_key.to_string(),
    }
}

async fn attempt_email_delivery(
    pool: &PgPool,
    email_provider: &dyn EmailProvider,
    notif_id: Uuid,
    current_attempts: i32,
    msg: &EmailMessage,
) -> Result<String, anyhow::Error> {
    let policy = OutboxRetryPolicy::default();
    match email_provider.send_email(msg).await {
        Ok(provider_msg_id) => {
            let updated =
                BillingRepo::mark_notification_sent(pool, notif_id, &provider_msg_id).await?;
            metrics::counter!("telcore_billing_notifications_total", "channel" => "email", "status" => "sent").increment(1);
            Ok(updated.status)
        }
        Err(err) => {
            let permanent = matches!(err, DeliveryError::Permanent(_));
            let next_at = Utc::now() + policy.backoff_delay(current_attempts + 1);
            let updated = BillingRepo::record_notification_failure(
                pool,
                notif_id,
                &err.to_string(),
                next_at,
                permanent,
            )
            .await?;
            metrics::counter!("telcore_billing_notifications_total", "channel" => "email", "status" => updated.status.clone()).increment(1);
            Ok(updated.status)
        }
    }
}

async fn attempt_whatsapp_delivery(
    pool: &PgPool,
    whatsapp_provider: &dyn WhatsAppProvider,
    notif_id: Uuid,
    current_attempts: i32,
    msg: &WhatsAppMessage,
) -> Result<String, anyhow::Error> {
    let policy = OutboxRetryPolicy::default();
    match whatsapp_provider.send_whatsapp(msg).await {
        Ok(provider_msg_id) => {
            let updated =
                BillingRepo::mark_notification_sent(pool, notif_id, &provider_msg_id).await?;
            metrics::counter!("telcore_billing_notifications_total", "channel" => "whatsapp", "status" => "sent").increment(1);
            Ok(updated.status)
        }
        Err(err) => {
            let permanent = matches!(err, DeliveryError::Permanent(_));
            let next_at = Utc::now() + policy.backoff_delay(current_attempts + 1);
            let updated = BillingRepo::record_notification_failure(
                pool,
                notif_id,
                &err.to_string(),
                next_at,
                permanent,
            )
            .await?;
            metrics::counter!("telcore_billing_notifications_total", "channel" => "whatsapp", "status" => updated.status.clone()).increment(1);
            Ok(updated.status)
        }
    }
}

/// Handles an `invoice.issued` / `billing.invoice.issued` event:
/// generates the PDF invoice, uploads it to Object Storage, records `pdf_storage_key`,
/// and dispatches Email & WhatsApp notifications independently with retry logging.
#[allow(clippy::too_many_arguments)]
pub async fn handle_invoice_issued_event(
    pool: &PgPool,
    storage: &dyn ObjectStorage,
    email_provider: &dyn EmailProvider,
    whatsapp_provider: &dyn WhatsAppProvider,
    invoice_id: Uuid,
    trace_id: &TraceId,
    tax_rate: TaxRate,
    payment_instructions: &[String],
) -> Result<InvoiceDistributionOutcome, anyhow::Error> {
    let ctx = BillingRepo::get_invoice_delivery_context(pool, invoice_id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("invoice not found for delivery: {invoice_id}"))?;

    let pdf_doc = build_pdf_document(&ctx, tax_rate, payment_instructions)?;
    let pdf_bytes = render_invoice_pdf(&pdf_doc)?;
    let storage_key = invoice_pdf_storage_key(
        &ctx.branch_code,
        ctx.invoice.issue_date,
        &ctx.invoice.invoice_number,
    )?;

    storage
        .put_object(&storage_key, "application/pdf", &pdf_bytes)
        .await?;
    BillingRepo::set_invoice_pdf_storage_key(pool, invoice_id, &storage_key).await?;

    let email_status = if let Some(email) = ctx
        .customer_email
        .as_deref()
        .map(str::trim)
        .filter(|e| !e.is_empty())
    {
        let notif = BillingRepo::ensure_invoice_notification(
            pool,
            invoice_id,
            "email",
            email,
            &format!("notif:{invoice_id}:email"),
            trace_id.as_str(),
            5,
        )
        .await?;
        if notif.status == "sent" {
            Some("sent".to_string())
        } else {
            let msg = build_email_message(&ctx, email, pdf_bytes.clone());
            Some(
                attempt_email_delivery(pool, email_provider, notif.id, notif.attempt_count, &msg)
                    .await?,
            )
        }
    } else {
        None
    };

    let whatsapp_status = if !ctx.customer_phone.trim().is_empty() {
        let notif = BillingRepo::ensure_invoice_notification(
            pool,
            invoice_id,
            "whatsapp",
            ctx.customer_phone.trim(),
            &format!("notif:{invoice_id}:whatsapp"),
            trace_id.as_str(),
            5,
        )
        .await?;
        if notif.status == "sent" {
            Some("sent".to_string())
        } else {
            let msg = build_whatsapp_message(&ctx, &storage_key);
            Some(
                attempt_whatsapp_delivery(
                    pool,
                    whatsapp_provider,
                    notif.id,
                    notif.attempt_count,
                    &msg,
                )
                .await?,
            )
        }
    } else {
        None
    };

    tracing::info!(
        trace_id = %trace_id,
        invoice_id = %invoice_id,
        invoice_number = %ctx.invoice.invoice_number,
        pdf_storage_key = %storage_key,
        email_status = ?email_status,
        whatsapp_status = ?whatsapp_status,
        "processed invoice.issued PDF generation and distribution"
    );

    Ok(InvoiceDistributionOutcome {
        invoice_id,
        pdf_storage_key: storage_key,
        email_status,
        whatsapp_status,
    })
}

/// Retries due `pending`/`retrying` Email & WhatsApp notifications without blocking billing runs.
pub async fn retry_due_notifications(
    pool: &PgPool,
    storage: &dyn ObjectStorage,
    email_provider: &dyn EmailProvider,
    whatsapp_provider: &dyn WhatsAppProvider,
    now: DateTime<Utc>,
    batch_limit: i64,
) -> Result<NotificationRetrySummary, anyhow::Error> {
    let claimed = BillingRepo::claim_due_notifications(pool, now, 30, batch_limit).await?;
    let mut summary = NotificationRetrySummary::default();

    for notif in claimed {
        summary.processed += 1;
        let Some(ctx) = BillingRepo::get_invoice_delivery_context(pool, notif.invoice_id).await?
        else {
            let _ = BillingRepo::record_notification_failure(
                pool,
                notif.id,
                "invoice context missing",
                now + Duration::minutes(5),
                true,
            )
            .await;
            summary.failed += 1;
            continue;
        };

        let storage_key = ctx.invoice.pdf_storage_key.clone().unwrap_or_else(|| {
            invoice_pdf_storage_key(
                &ctx.branch_code,
                ctx.invoice.issue_date,
                &ctx.invoice.invoice_number,
            )
            .unwrap_or_default()
        });

        let final_status = match notif.channel.as_str() {
            "email" => {
                let pdf_bytes = storage.get_object(&storage_key).await?;
                let msg = build_email_message(&ctx, &notif.recipient, pdf_bytes);
                attempt_email_delivery(pool, email_provider, notif.id, notif.attempt_count, &msg)
                    .await?
            }
            "whatsapp" => {
                let msg = build_whatsapp_message(&ctx, &storage_key);
                attempt_whatsapp_delivery(
                    pool,
                    whatsapp_provider,
                    notif.id,
                    notif.attempt_count,
                    &msg,
                )
                .await?
            }
            other => {
                let _ = BillingRepo::record_notification_failure(
                    pool,
                    notif.id,
                    &format!("unsupported channel: {other}"),
                    now,
                    true,
                )
                .await;
                "failed".to_string()
            }
        };

        match final_status.as_str() {
            "sent" => summary.sent += 1,
            "retrying" => summary.rescheduled += 1,
            _ => summary.failed += 1,
        }
    }

    Ok(summary)
}
