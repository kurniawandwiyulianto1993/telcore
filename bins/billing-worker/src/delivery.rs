use crate::storage::ObjectStorage;
use chrono::{DateTime, Utc};
use futures::future::BoxFuture;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use telcore_core::{TaxRate, TraceId};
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

/// Handles an `invoice.issued` / `billing.invoice.issued` event:
/// generates the PDF invoice, uploads it to Object Storage, records `pdf_storage_key`,
/// and dispatches Email & WhatsApp notifications independently with retry logging.
#[allow(clippy::too_many_arguments)]
pub async fn handle_invoice_issued_event(
    _pool: &PgPool,
    _storage: &dyn ObjectStorage,
    _email_provider: &dyn EmailProvider,
    _whatsapp_provider: &dyn WhatsAppProvider,
    _invoice_id: Uuid,
    _trace_id: &TraceId,
    _tax_rate: TaxRate,
    _payment_instructions: &[String],
) -> Result<InvoiceDistributionOutcome, anyhow::Error> {
    todo!("implement handle_invoice_issued_event for Issue #8")
}

/// Retries due `pending`/`retrying` Email & WhatsApp notifications without blocking billing runs.
pub async fn retry_due_notifications(
    _pool: &PgPool,
    _storage: &dyn ObjectStorage,
    _email_provider: &dyn EmailProvider,
    _whatsapp_provider: &dyn WhatsAppProvider,
    _now: DateTime<Utc>,
    _batch_limit: i64,
) -> Result<NotificationRetrySummary, anyhow::Error> {
    todo!("implement retry_due_notifications for Issue #8")
}
