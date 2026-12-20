// Bounded-context module tree
pub mod accounting;
pub mod billing;
pub mod crm;
pub mod field_service;
pub mod hr;
pub mod inventory;
pub mod oss;
pub mod platform;
pub mod ticketing;

#[cfg(any(test, feature = "test-util"))]
pub mod test_fixtures;

// Backward-compatible module paths for downstream crates
pub use billing::{adjustments_tax, catalog, dunning, payments};
pub use crm::{crm_pipeline, customer_portal, customers};
pub use inventory::{advanced as inventory_advanced, procurement};
pub use oss::{monitoring_outage, network, olt, provisioning, radius};
pub use platform::{
    analytics, audit, auth, branches, enterprise as platform_enterprise, mfa_sso, outbox, secrets,
};

/// Backward-compatible re-export module combining GL/AP/Assets (`accounting::gl_ap_assets`) and HR (`hr`).
pub mod accounting_hr {
    pub use crate::accounting::gl_ap_assets::*;
    pub use crate::hr::*;
}

/// Backward-compatible re-export module combining B2B CRM (`crm::b2b_crm`) and B2B Finance (`billing::b2b_finance`).
pub mod b2b_billing {
    pub use crate::billing::b2b_finance::*;
    pub use crate::crm::b2b_crm::*;
}

/// Backward-compatible re-export module combining Carrier OSS (`oss::carrier`), Auto-Dispatch (`field_service::dispatch_offline`), and KB/CSAT (`ticketing::kb_csat`).
pub mod ops_advanced {
    pub use crate::field_service::dispatch_offline::*;
    pub use crate::oss::carrier::*;
    pub use crate::ticketing::kb_csat::*;
}

// Root-level convenience re-exports
pub use billing::dunning::{
    auto_resume_subscription_in_tx, create_promise_to_pay, get_dunning_policy,
    list_dunning_executions, list_dunning_policies, list_promise_to_pay, run_dunning_cycle,
    trigger_auto_resume_on_payment_settled, upsert_dunning_policy, AutoResumeOutcome,
    CreatePromiseToPayInput, DunningCycleSummary, DunningExecutionRecord, DunningPolicyRecord,
    PromiseToPayRecord, RunDunningCycleInput, UpsertDunningPolicyInput,
};
pub use crm::crm_pipeline::{
    calculate_subscription_early_termination, check_odp_coverage, convert_lead_to_subscription,
    create_lead, generate_baa_certificate, list_baa_certificates, list_leads, list_service_changes,
    submit_service_change, transition_lead, ActivationCertificateRecord, ConvertLeadInput,
    CreateLeadInput, CrmLeadRecord, GenerateBaaInput, LeadConversionOutcome, OdpCoverageCandidate,
    ServiceChangeRecord, SubmitServiceChangeInput, TransitionLeadInput,
};
pub use field_service::{
    accept_work_order, checkin_work_order, complete_incident_ont_replacement,
    complete_psb_work_order, create_work_order, list_work_orders, CheckinWorkOrderInput,
    CompleteIncidentReplacementInput, CompletePsbWorkOrderInput, CreateWorkOrderInput,
    IncidentReplacementOutcome, MaterialUsageInput, PsbCompletionOutcome, WorkOrderRecord,
};
pub use inventory::procurement::{
    create_purchase_order_from_pr, create_purchase_request, list_dismantle_orders,
    list_goods_receipts, list_purchase_orders, list_purchase_requests, record_goods_receipt,
    transition_dismantle_order, transition_purchase_request, CpeDismantleOrderRecord,
    CreatePurchaseOrderInput, CreatePurchaseRequestInput, GoodsReceiptOutcome, GoodsReceiptRecord,
    GoodsReceiptSerialInput, PurchaseOrderRecord, PurchaseRequestRecord, RecordGoodsReceiptInput,
    TransitionDismantleOrderInput, TransitionPurchaseRequestInput,
};
pub use inventory::{
    consume_consumable_stock, create_inventory_item, create_warehouse, list_inventory_items,
    list_serialized_device_history, list_serialized_devices, list_stock_balances,
    list_stock_ledger, list_warehouses, receive_consumable_stock, register_serialized_device,
    transfer_consumable_stock, transition_serialized_device, ConsumeStockInput,
    CreateInventoryItemInput, CreateWarehouseInput, InventoryItemRecord, ReceiveStockInput,
    RegisterSerializedDeviceInput, SerializedDeviceHistoryRecord, SerializedDeviceRecord,
    StockBalanceRecord, StockLedgerRecord, TransferStockInput, TransitionSerializedDeviceInput,
    WarehouseRecord,
};
pub use platform::analytics::{
    get_executive_kpis, BranchKpiBreakdown, ExecutiveKpiQuery, ExecutiveKpiReport,
    SegmentKpiBreakdown,
};
pub use platform::mfa_sso::{
    add_oidc_role_mapping, authenticate_oidc_user, confirm_totp_enrollment, create_oidc_provider,
    disable_totp_and_revoke_sessions, enroll_totp, is_totp_enabled, list_oidc_providers,
    verify_user_totp_or_recovery, CreateOidcProviderInput, CreateOidcRoleMappingInput,
    MfaVerificationMethod, OidcLoginOutcome, OidcProviderRecord, OidcRoleMappingRecord,
    TotpEnrollmentOutcome,
};
pub use ticketing::{
    add_ticket_attachment, add_ticket_comment, create_ticket, evaluate_and_record_ticket_sla,
    get_ticket, list_sla_policies, list_ticket_attachments, list_ticket_comments, list_tickets,
    transition_ticket, upsert_sla_holiday, upsert_sla_policy, AddTicketAttachmentInput,
    AddTicketCommentInput, CreateTicketInput, SlaHolidayRecord, SlaPolicyRecord,
    TicketAttachmentRecord, TicketCommentRecord, TicketRecord, TicketSlaEvaluation,
    TransitionTicketInput, UpsertSlaPolicyInput,
};

use rust_decimal::Decimal;
use sqlx::{migrate::Migrator, postgres::PgPoolOptions, PgPool};
use thiserror::Error;

pub static MIGRATOR: Migrator = sqlx::migrate!("./migrations");

#[derive(Debug, Clone)]
pub struct DbConfig {
    pub database_url: String,
    pub max_connections: u32,
}

impl DbConfig {
    pub fn from_env() -> Result<Self, DbError> {
        let database_url =
            std::env::var("DATABASE_URL").map_err(|_| DbError::MissingEnv("DATABASE_URL"))?;
        let max_connections = match std::env::var("DATABASE_MAX_CONNECTIONS") {
            Ok(raw) => raw.parse::<u32>().map_err(|_| DbError::InvalidConfig {
                key: "DATABASE_MAX_CONNECTIONS",
                value: raw,
            })?,
            Err(_) => 10,
        };
        Ok(Self {
            database_url,
            max_connections,
        })
    }
}

#[derive(Debug, Error)]
pub enum DbError {
    #[error("missing required environment variable: {0}")]
    MissingEnv(&'static str),
    #[error("invalid configuration value for {key}: {value}")]
    InvalidConfig { key: &'static str, value: String },
    #[error("conflict: {0}")]
    Conflict(String),
    #[error("validation error: {0}")]
    Validation(String),
    #[error("secret store error: {0}")]
    Secret(#[from] telcore_core::SecretError),
    #[error("database error: {0}")]
    Sqlx(#[from] sqlx::Error),
    #[error("migration error: {0}")]
    Migrate(#[from] sqlx::migrate::MigrateError),
}

pub async fn create_pool(config: &DbConfig) -> Result<PgPool, DbError> {
    let pool = PgPoolOptions::new()
        .max_connections(config.max_connections)
        .connect(&config.database_url)
        .await?;
    Ok(pool)
}

pub async fn run_migrations(pool: &PgPool) -> Result<(), DbError> {
    MIGRATOR.run(pool).await?;
    Ok(())
}

/// Compile-time checked health probe against PostgreSQL.
pub async fn health_check(pool: &PgPool) -> Result<(), DbError> {
    let ok: i32 = sqlx::query_scalar!(r#"SELECT 1::int4 AS "ok!""#)
        .fetch_one(pool)
        .await?;
    if ok != 1 {
        return Err(DbError::Sqlx(sqlx::Error::RowNotFound));
    }
    Ok(())
}

/// Compile-time checked round-trip verification for `NUMERIC(18,4)` monetary values.
pub async fn verify_numeric_roundtrip(pool: &PgPool, amount: Decimal) -> Result<Decimal, DbError> {
    let value: Decimal = sqlx::query_scalar!(r#"SELECT ($1::numeric(18,4)) AS "amount!""#, amount)
        .fetch_one(pool)
        .await?;
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    #[sqlx::test(migrations = "./migrations")]
    async fn health_check_succeeds_against_real_postgres(pool: PgPool) {
        health_check(&pool)
            .await
            .expect("health_check should succeed against live PostgreSQL");
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn numeric_18_4_roundtrip_preserves_exact_decimal_precision(pool: PgPool) {
        let samples = [
            "0.0001",
            "277500.0000",
            "-150000.2500",
            "99999999999999.9999",
        ];

        for raw in samples {
            let expected = Decimal::from_str(raw).expect("valid decimal");
            let actual = verify_numeric_roundtrip(&pool, expected)
                .await
                .expect("roundtrip query should succeed");
            assert_eq!(actual, expected);
            assert_eq!(actual.to_string(), raw);
        }
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn run_migrations_is_idempotent(pool: PgPool) {
        run_migrations(&pool)
            .await
            .expect("re-running migrations should be idempotent");
    }
}
