mod accounting_hr;
mod analytics;
mod b2b_billing;
mod crm_pipeline;
mod customer_portal;
mod dunning;
mod field_service;
mod inventory;
mod inventory_advanced;
mod mfa_sso;
mod monitoring_outage;
mod network;
mod olt;
mod ops_advanced;
pub mod outbox_dispatcher;
mod platform_enterprise;
mod procurement;
mod provisioning;
mod radius;
mod ticketing;

use axum::{
    body::Bytes,
    extract::{MatchedPath, Path, Query, Request, State},
    http::{header, HeaderMap, HeaderName, HeaderValue, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
    Extension, Json, Router,
};
use chrono::{DateTime, Duration, NaiveDate, Utc};
use metrics_exporter_prometheus::PrometheusHandle;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use telcore_core::{
    calculate_invoice_draft, calculate_sla_restitution, export_accounting_xlsx,
    export_ar_aging_csv, export_journals_csv, generate_refresh_token, hash_refresh_token,
    requires_mandatory_2fa, resolve_billing_period, validate_customer_identity,
    validate_storage_key, verify_password, verify_webhook_signature, AddonKind, AdjustmentType,
    AuthContext, AuthzError, BranchCode, CatalogCode, ContactPerson, Currency, CustomerCode,
    CustomerType, DppMode, JwtService, LoginRateLimiter, MasterKey, PaymentChannel,
    RateLimitDecision, SecretString, SlaRestitutionInput, SlaTier, SubscriptionStatus, TaxMode,
    TraceId, TRACE_ID_HEADER,
};
use telcore_db::{
    accounting::{AccountingRepo, ArAgingFilter},
    adjustments_tax::{
        AdjustmentRepo, CreateAdjustmentInput, DecideAdjustmentInput, TaxConfigRepo,
        UpsertTaxConfigInput,
    },
    audit::{AuditLogFilter, AuditRepo, NewAuditLog},
    auth::{AuthRepo, RefreshRotationOutcome},
    billing::BillingRepo,
    branches::{BranchRepo, CreateBranchInput, UpdateBranchInput},
    catalog::{
        CatalogRepo, CreateAddonInput, CreatePackageInput, CreateSubscriptionInput,
        TransitionSubscriptionInput, UpdatePackageInput,
    },
    customers::{
        CreateCustomerInput, CustomerRepo, CustomerSearchFilter, NewCustomerDocumentInput,
        NewServiceLocationInput, UpdateCustomerInput,
    },
    outbox::{NewOutboxEvent, OutboxRepo},
    payments::{
        CreateManualPaymentInput, CreatePaymentChannelInput, CustomerDepositLedgerRecord,
        GatewayWebhookSettlementInput, PaymentRepo, VerifyManualPaymentInput,
    },
    radius::RadiusPools,
    DbError,
};
use telcore_events::JetStreamBus;
use tracing::Instrument;
use uuid::Uuid;

const REFRESH_TOKEN_TTL_DAYS: i64 = 7;

#[derive(Clone)]
pub struct AppState {
    pub db: Option<PgPool>,
    pub events: Option<JetStreamBus>,
    pub metrics: PrometheusHandle,
    pub jwt: Option<JwtService>,
    pub rate_limiter: Arc<Mutex<LoginRateLimiter>>,
    pub payment_webhook_secret: Option<SecretString>,
    pub radius_db: Option<RadiusPools>,
    pub master_key: MasterKey,
}

impl AppState {
    pub fn with_default_limiter(
        db: Option<PgPool>,
        events: Option<JetStreamBus>,
        metrics: PrometheusHandle,
        jwt: Option<JwtService>,
    ) -> Self {
        Self {
            db,
            events,
            metrics,
            jwt,
            rate_limiter: Arc::new(Mutex::new(LoginRateLimiter::new(5, Duration::minutes(15)))),
            payment_webhook_secret: None,
            radius_db: None,
            master_key: MasterKey::from_bytes([0x42; 32]),
        }
    }

    pub fn with_payment_webhook_secret(mut self, secret: SecretString) -> Self {
        self.payment_webhook_secret = Some(secret);
        self
    }

    pub fn with_radius_db(mut self, radius_db: RadiusPools) -> Self {
        self.radius_db = Some(radius_db);
        self
    }

    pub fn with_master_key(mut self, master_key: MasterKey) -> Self {
        self.master_key = master_key;
        self
    }
}

#[derive(Debug, Clone)]
pub struct ApiConfig {
    pub bind_addr: String,
    pub database_url: String,
    pub nats_url: String,
    pub jwt_secret: SecretString,
    pub jwt_ttl_seconds: i64,
    pub payment_webhook_secret: Option<SecretString>,
}

impl ApiConfig {
    pub fn from_lookup<F>(lookup: F) -> Result<Self, anyhow::Error>
    where
        F: Fn(&str) -> Option<String>,
    {
        let env_mode = lookup("TELCORE_ENV")
            .unwrap_or_else(|| "development".to_string())
            .trim()
            .to_ascii_lowercase();
        let is_production = matches!(env_mode.as_str(), "production" | "prod");

        let bind_addr = lookup("API_BIND_ADDR").unwrap_or_else(|| "0.0.0.0:8080".to_string());
        let database_url = lookup("DATABASE_URL")
            .unwrap_or_else(|| "postgres://telcore:telcore@127.0.0.1:5432/telcore".to_string());
        let nats_url = lookup("NATS_URL").unwrap_or_else(|| "nats://127.0.0.1:4222".to_string());

        let raw_jwt_secret = match lookup("JWT_SECRET").filter(|s| !s.trim().is_empty()) {
            Some(secret) => secret,
            None if is_production => {
                anyhow::bail!("JWT_SECRET must be set when TELCORE_ENV is production");
            }
            None => "telcore-dev-jwt-secret-change-in-production".to_string(),
        };
        let jwt_secret = SecretString::new(raw_jwt_secret)?;
        let jwt_ttl_seconds = lookup("JWT_TTL_SECONDS")
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(900);
        let payment_webhook_secret =
            match lookup("PAYMENT_WEBHOOK_SECRET").filter(|s| !s.trim().is_empty()) {
                Some(secret) => Some(SecretString::new(secret)?),
                None if is_production => None,
                None => Some(SecretString::new(
                    "telcore-dev-webhook-secret-change-in-production".to_string(),
                )?),
            };
        Ok(Self {
            bind_addr,
            database_url,
            nats_url,
            jwt_secret,
            jwt_ttl_seconds,
            payment_webhook_secret,
        })
    }

    pub fn from_env() -> Result<Self, anyhow::Error> {
        Self::from_lookup(|key| std::env::var(key).ok())
    }
}

#[derive(Debug, Serialize)]
struct HealthResponse {
    status: &'static str,
    service: &'static str,
    checks: HealthChecks,
}

#[derive(Debug, Serialize)]
struct HealthChecks {
    postgres: &'static str,
    nats: &'static str,
}

#[derive(Debug, Serialize)]
struct ErrorBody {
    error: String,
}

#[derive(Debug, Deserialize)]
pub struct LoginRequest {
    pub identifier: String,
    pub password: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct TokenResponse {
    pub token_type: String,
    pub access_token: String,
    pub refresh_token: String,
    pub expires_in: i64,
    #[serde(default)]
    pub mfa_enrollment_required: bool,
}

#[derive(Debug, Deserialize)]
pub struct RefreshRequest {
    pub refresh_token: String,
}

#[derive(Debug, Serialize)]
struct ForceLogoutResponse {
    revoked_sessions: u64,
}

#[derive(Debug, Deserialize)]
pub struct CreateBranchRequest {
    pub code: String,
    pub name: String,
    pub region: Option<String>,
    pub address: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct UpdateBranchRequest {
    pub code: Option<String>,
    pub name: Option<String>,
    pub region: Option<Option<String>>,
    pub address: Option<Option<String>>,
    pub is_active: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub struct ListBranchesQuery {
    pub active: Option<bool>,
}

pub fn build_router(state: AppState) -> Router {
    let auth_protected_routes = Router::new()
        .route("/api/v1/auth/me", get(me_handler))
        .route("/api/v1/auth/logout", post(logout_handler))
        .route(
            "/api/v1/auth/users/{id}/force-logout",
            post(force_logout_handler),
        )
        .route(
            "/api/v1/auth/2fa/enroll",
            post(mfa_sso::enroll_totp_handler),
        )
        .route(
            "/api/v1/auth/2fa/confirm",
            post(mfa_sso::confirm_totp_handler),
        )
        .route(
            "/api/v1/auth/2fa/disable",
            post(mfa_sso::disable_totp_handler),
        )
        .route(
            "/api/v1/auth/sso/providers",
            get(mfa_sso::list_oidc_providers_handler).post(mfa_sso::create_oidc_provider_handler),
        )
        .route(
            "/api/v1/auth/sso/mappings",
            post(mfa_sso::create_oidc_mapping_handler),
        )
        .route("/api/v1/audit-logs", get(list_audit_logs_handler))
        .route("/api/v1/admin/outbox/dlq", get(list_outbox_dlq_handler))
        .route(
            "/api/v1/admin/outbox/dlq/{id}/requeue",
            post(requeue_outbox_dlq_handler),
        )
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            rbac_authorization_middleware,
        ));

    let branch_routes = Router::new()
        .route(
            "/api/v1/branches",
            post(create_branch_handler).get(list_branches_handler),
        )
        .route(
            "/api/v1/branches/{id}",
            get(get_branch_handler)
                .patch(update_branch_handler)
                .delete(delete_branch_handler),
        )
        .route(
            "/api/v1/branches/{id}/activate",
            post(activate_branch_handler),
        )
        .route(
            "/api/v1/branches/{id}/deactivate",
            post(deactivate_branch_handler),
        )
        .route(
            "/api/v1/customers",
            post(create_customer_handler).get(list_customers_handler),
        )
        .route(
            "/api/v1/customers/{id}",
            get(get_customer_handler).patch(update_customer_handler),
        )
        .route(
            "/api/v1/customers/{id}/service-locations",
            post(add_customer_service_location_handler),
        )
        .route(
            "/api/v1/customers/{id}/documents",
            post(add_customer_document_handler),
        )
        .route(
            "/api/v1/packages",
            post(create_package_handler).get(list_packages_handler),
        )
        .route(
            "/api/v1/packages/{id}",
            axum::routing::patch(update_package_handler),
        )
        .route(
            "/api/v1/addons",
            post(create_addon_handler).get(list_addons_handler),
        )
        .route("/api/v1/subscriptions", post(create_subscription_handler))
        .route("/api/v1/subscriptions/{id}", get(get_subscription_handler))
        .route(
            "/api/v1/subscriptions/{id}/transition",
            post(transition_subscription_handler),
        )
        .route(
            "/api/v1/invoices/{id}/payment-channels",
            post(create_payment_channel_handler),
        )
        .route(
            "/api/v1/invoices/{id}/manual-payments",
            post(create_manual_payment_handler),
        )
        .route(
            "/api/v1/payments/{id}/verify",
            post(verify_manual_payment_handler),
        )
        .route(
            "/api/v1/customers/{id}/deposit",
            get(get_customer_deposit_handler),
        )
        .route(
            "/api/v1/tax-configs/active",
            get(get_active_tax_config_handler),
        )
        .route("/api/v1/tax-configs", post(upsert_tax_config_handler))
        .route(
            "/api/v1/invoices/{id}/adjustments",
            post(create_billing_adjustment_handler),
        )
        .route(
            "/api/v1/invoices/{id}/receivable",
            get(get_invoice_receivable_handler),
        )
        .route(
            "/api/v1/adjustments/{id}/decision",
            post(decide_billing_adjustment_handler),
        )
        .route("/api/v1/tax/coretax-export", get(export_coretax_handler))
        .route("/api/v1/billing/runs", post(run_billing_handler))
        .route("/api/v1/invoices", get(list_invoices_handler))
        .route("/api/v1/accounting/coa", get(list_coa_handler))
        .route("/api/v1/accounting/journals", get(list_journals_handler))
        .route(
            "/api/v1/accounting/reconciliation",
            get(ar_reconciliation_handler),
        )
        .route("/api/v1/accounting/ar-aging", get(ar_aging_handler))
        .route("/api/v1/accounting/export", get(export_accounting_handler))
        .route(
            "/api/v1/network/pops",
            get(network::list_pops_handler).post(network::create_pop_handler),
        )
        .route(
            "/api/v1/network/devices",
            get(network::list_devices_handler).post(network::create_device_handler),
        )
        .route(
            "/api/v1/network/pon-ports",
            get(network::list_pon_ports_handler).post(network::create_pon_port_handler),
        )
        .route(
            "/api/v1/network/odcs",
            get(network::list_odcs_handler).post(network::create_odc_handler),
        )
        .route(
            "/api/v1/network/odps",
            get(network::list_odps_handler).post(network::create_odp_handler),
        )
        .route(
            "/api/v1/network/odp-assignments",
            get(network::list_odp_assignments_handler).post(network::assign_odp_port_handler),
        )
        .route(
            "/api/v1/network/odp-assignments/{id}/release",
            post(network::release_odp_assignment_handler),
        )
        .route(
            "/api/v1/ipam/prefixes",
            get(network::list_ipam_prefixes_handler).post(network::create_ipam_prefix_handler),
        )
        .route(
            "/api/v1/ipam/allocations",
            get(network::list_ipam_allocations_handler).post(network::allocate_ipam_handler),
        )
        .route(
            "/api/v1/ipam/allocations/{id}/release",
            post(network::release_ipam_allocation_handler),
        )
        .route(
            "/api/v1/radius/accounts",
            get(radius::list_radius_accounts_handler).post(radius::upsert_radius_account_handler),
        )
        .route(
            "/api/v1/radius/accounts/{subscription_id}/sync",
            post(radius::sync_radius_account_handler),
        )
        .route(
            "/api/v1/radius/sessions",
            get(radius::list_radius_sessions_handler),
        )
        .route(
            "/api/v1/radius/usage/{username}",
            get(radius::get_radius_usage_handler),
        )
        .route(
            "/api/v1/network/nas-coa-configs",
            get(provisioning::list_nas_coa_configs_handler)
                .post(provisioning::upsert_nas_coa_config_handler),
        )
        .route(
            "/api/v1/network/provisioning-jobs",
            get(provisioning::list_provisioning_jobs_handler)
                .post(provisioning::enqueue_provisioning_job_handler),
        )
        .route(
            "/api/v1/network/provisioning-jobs/{id}/retry",
            post(provisioning::manual_retry_provisioning_job_handler),
        )
        .route(
            "/api/v1/dunning/policies",
            get(dunning::list_dunning_policies_handler)
                .post(dunning::upsert_dunning_policy_handler),
        )
        .route(
            "/api/v1/dunning/promise-to-pay",
            get(dunning::list_promise_to_pay_handler).post(dunning::create_promise_to_pay_handler),
        )
        .route(
            "/api/v1/dunning/run",
            post(dunning::run_dunning_cycle_handler),
        )
        .route(
            "/api/v1/dunning/auto-resume/{subscription_id}",
            post(dunning::auto_resume_subscription_handler),
        )
        .route(
            "/api/v1/dunning/executions",
            get(dunning::list_dunning_executions_handler),
        )
        .route(
            "/api/v1/crm/coverage/odp",
            get(crm_pipeline::check_odp_coverage_handler),
        )
        .route(
            "/api/v1/crm/leads",
            get(crm_pipeline::list_leads_handler).post(crm_pipeline::create_lead_handler),
        )
        .route(
            "/api/v1/crm/leads/{id}/transition",
            post(crm_pipeline::transition_lead_handler),
        )
        .route(
            "/api/v1/crm/leads/{id}/convert",
            post(crm_pipeline::convert_lead_handler),
        )
        .route(
            "/api/v1/crm/service-changes",
            get(crm_pipeline::list_service_changes_handler)
                .post(crm_pipeline::submit_service_change_handler),
        )
        .route(
            "/api/v1/crm/subscriptions/{subscription_id}/early-termination-penalty",
            get(crm_pipeline::early_termination_penalty_handler),
        )
        .route(
            "/api/v1/crm/baa",
            get(crm_pipeline::list_baa_handler).post(crm_pipeline::generate_baa_handler),
        )
        .route(
            "/api/v1/inventory/warehouses",
            get(inventory::list_warehouses_handler).post(inventory::create_warehouse_handler),
        )
        .route(
            "/api/v1/inventory/items",
            get(inventory::list_items_handler).post(inventory::create_item_handler),
        )
        .route(
            "/api/v1/inventory/balances",
            get(inventory::list_balances_handler),
        )
        .route(
            "/api/v1/inventory/ledger",
            get(inventory::list_ledger_handler),
        )
        .route(
            "/api/v1/inventory/stock/receive",
            post(inventory::receive_stock_handler),
        )
        .route(
            "/api/v1/inventory/stock/transfer",
            post(inventory::transfer_stock_handler),
        )
        .route(
            "/api/v1/inventory/stock/consume",
            post(inventory::consume_stock_handler),
        )
        .route(
            "/api/v1/inventory/devices",
            get(inventory::list_devices_handler).post(inventory::register_device_handler),
        )
        .route(
            "/api/v1/inventory/devices/{id}/transition",
            post(inventory::transition_device_handler),
        )
        .route(
            "/api/v1/inventory/devices/{id}/history",
            get(inventory::list_device_history_handler),
        )
        .route(
            "/api/v1/procurement/purchase-requests",
            get(procurement::list_purchase_requests_handler)
                .post(procurement::create_purchase_request_handler),
        )
        .route(
            "/api/v1/procurement/purchase-requests/{id}/transition",
            post(procurement::transition_purchase_request_handler),
        )
        .route(
            "/api/v1/procurement/purchase-orders",
            get(procurement::list_purchase_orders_handler)
                .post(procurement::create_purchase_order_handler),
        )
        .route(
            "/api/v1/procurement/goods-receipts",
            get(procurement::list_goods_receipts_handler)
                .post(procurement::record_goods_receipt_handler),
        )
        .route(
            "/api/v1/inventory/dismantle-orders",
            get(procurement::list_dismantle_orders_handler),
        )
        .route(
            "/api/v1/inventory/dismantle-orders/{id}/transition",
            post(procurement::transition_dismantle_order_handler),
        )
        .route(
            "/api/v1/procurement/vendor-bills",
            post(inventory_advanced::submit_vendor_bill_handler),
        )
        .route(
            "/api/v1/procurement/vendor-bills/{id}/review",
            post(inventory_advanced::review_vendor_bill_handler),
        )
        .route(
            "/api/v1/procurement/vendor-price-history",
            get(inventory_advanced::list_vendor_price_history_handler),
        )
        .route(
            "/api/v1/inventory/devices/{id}/warranty",
            post(inventory_advanced::register_device_warranty_handler),
        )
        .route(
            "/api/v1/inventory/rma",
            post(inventory_advanced::create_rma_ticket_handler),
        )
        .route(
            "/api/v1/inventory/rma/{id}/transition",
            post(inventory_advanced::transition_rma_ticket_handler),
        )
        .route(
            "/api/v1/inventory/reorder-policies",
            post(inventory_advanced::upsert_reorder_policy_handler),
        )
        .route(
            "/api/v1/inventory/reorder-alerts/evaluate",
            post(inventory_advanced::evaluate_reorder_alerts_handler),
        )
        .route(
            "/api/v1/inventory/reorder-alerts",
            get(inventory_advanced::list_reorder_alerts_handler),
        )
        .route(
            "/api/v1/inventory/stock-opname",
            post(inventory_advanced::finalize_stock_opname_handler),
        )
        .route(
            "/api/v1/platform/entities",
            get(platform_enterprise::list_legal_entities_handler)
                .post(platform_enterprise::create_legal_entity_handler),
        )
        .route(
            "/api/v1/platform/entities/{id}/branches",
            post(platform_enterprise::assign_branch_to_entity_handler),
        )
        .route(
            "/api/v1/platform/entities/{id}/invoice-number",
            post(platform_enterprise::allocate_entity_invoice_number_handler),
        )
        .route(
            "/api/v1/platform/entities/{id}/tax-report",
            get(platform_enterprise::entity_tax_report_handler),
        )
        .route(
            "/api/v1/platform/approval-workflows",
            get(platform_enterprise::list_approval_workflows_handler)
                .post(platform_enterprise::create_approval_workflow_handler),
        )
        .route(
            "/api/v1/platform/approval-requests",
            post(platform_enterprise::submit_approval_request_handler),
        )
        .route(
            "/api/v1/platform/approval-requests/{id}/decide",
            post(platform_enterprise::decide_approval_request_handler),
        )
        .route(
            "/api/v1/platform/api-keys",
            post(platform_enterprise::create_public_api_key_handler),
        )
        .route(
            "/api/v1/platform/api-keys/{id}/revoke",
            post(platform_enterprise::revoke_public_api_key_handler),
        )
        .route(
            "/api/v1/platform/webhooks",
            get(platform_enterprise::list_webhook_subscriptions_handler)
                .post(platform_enterprise::create_webhook_subscription_handler),
        )
        .route(
            "/api/v1/platform/webhooks/dispatch-event",
            post(platform_enterprise::dispatch_webhook_event_handler),
        )
        .route(
            "/api/v1/platform/webhooks/{id}/deliveries",
            get(platform_enterprise::list_webhook_deliveries_handler),
        )
        .route(
            "/api/v1/platform/webhooks/deliveries/{id}/attempt",
            post(platform_enterprise::record_webhook_delivery_attempt_handler),
        )
        .route(
            "/api/v1/b2b/quotations",
            post(b2b_billing::create_quotation_handler),
        )
        .route(
            "/api/v1/b2b/quotations/{id}/pdf",
            get(b2b_billing::get_quotation_pdf_handler),
        )
        .route(
            "/api/v1/b2b/quotations/{id}/convert",
            post(b2b_billing::convert_quotation_handler),
        )
        .route(
            "/api/v1/b2b/partners",
            post(b2b_billing::create_partner_handler),
        )
        .route(
            "/api/v1/b2b/partners/{id}/commissions",
            post(b2b_billing::accrue_partner_commission_handler),
        )
        .route(
            "/api/v1/b2b/customers/{id}/churn-risk",
            get(b2b_billing::customer_churn_risk_handler),
        )
        .route(
            "/api/v1/b2b/fx-rates",
            post(b2b_billing::upsert_fx_rate_handler),
        )
        .route(
            "/api/v1/b2b/fx-rates/convert",
            post(b2b_billing::convert_fx_handler),
        )
        .route(
            "/api/v1/b2b/billing-groups",
            post(b2b_billing::create_billing_group_handler),
        )
        .route(
            "/api/v1/b2b/billing-groups/{id}/split",
            post(b2b_billing::split_billing_group_handler),
        )
        .route(
            "/api/v1/b2b/promos",
            post(b2b_billing::create_promo_handler),
        )
        .route(
            "/api/v1/b2b/subscriptions/{id}/promos",
            post(b2b_billing::assign_promo_handler),
        )
        .route(
            "/api/v1/b2b/subscription-promos/{id}/apply-cycle",
            post(b2b_billing::apply_promo_cycle_handler),
        )
        .route(
            "/api/v1/b2b/autodebit-mandates",
            post(b2b_billing::create_autodebit_mandate_handler),
        )
        .route(
            "/api/v1/b2b/bank-statements/import",
            post(b2b_billing::import_bank_statement_handler),
        )
        .route(
            "/api/v1/b2b/bank-statements/lines/{id}/confirm",
            post(b2b_billing::confirm_bank_statement_line_handler),
        )
        .route(
            "/api/v1/ops/carrier-services",
            post(ops_advanced::create_carrier_service_handler),
        )
        .route(
            "/api/v1/ops/technicians/profile",
            post(ops_advanced::upsert_technician_profile_handler),
        )
        .route(
            "/api/v1/ops/auto-dispatch",
            get(ops_advanced::recommend_auto_dispatch_handler),
        )
        .route(
            "/api/v1/ops/kb/articles",
            post(ops_advanced::create_kb_article_handler),
        )
        .route(
            "/api/v1/ops/kb/suggest",
            get(ops_advanced::suggest_kb_handler),
        )
        .route(
            "/api/v1/ops/offline-sync",
            post(ops_advanced::offline_wo_sync_handler),
        )
        .route(
            "/api/v1/ops/csat-nps",
            post(ops_advanced::submit_csat_nps_handler),
        )
        .route(
            "/api/v1/ops/csat-nps/analytics",
            get(ops_advanced::csat_nps_analytics_handler),
        )
        .route(
            "/api/v1/accounting/manual-journals",
            post(accounting_hr::post_manual_journal_handler),
        )
        .route(
            "/api/v1/accounting/periods/close",
            post(accounting_hr::close_accounting_period_handler),
        )
        .route(
            "/api/v1/accounting/financial-statements",
            get(accounting_hr::get_financial_statements_handler),
        )
        .route(
            "/api/v1/accounting/ap-bills",
            post(accounting_hr::create_ap_bill_handler),
        )
        .route(
            "/api/v1/accounting/ap-bills/{id}/pay",
            post(accounting_hr::pay_ap_bill_handler),
        )
        .route(
            "/api/v1/accounting/fixed-assets",
            post(accounting_hr::register_fixed_asset_handler),
        )
        .route(
            "/api/v1/accounting/fixed-assets/depreciate",
            post(accounting_hr::run_monthly_depreciation_handler),
        )
        .route(
            "/api/v1/hr/employees",
            post(accounting_hr::create_employee_handler),
        )
        .route(
            "/api/v1/hr/shifts",
            post(accounting_hr::schedule_employee_shift_handler),
        )
        .route(
            "/api/v1/hr/attendances",
            post(accounting_hr::record_employee_attendance_handler),
        )
        .route(
            "/api/v1/hr/payroll-recap",
            get(accounting_hr::get_payroll_recap_handler),
        )
        .route(
            "/api/v1/ticketing/sla-policies",
            get(ticketing::list_sla_policies_handler).post(ticketing::upsert_sla_policy_handler),
        )
        .route(
            "/api/v1/ticketing/sla-holidays",
            post(ticketing::upsert_sla_holiday_handler),
        )
        .route(
            "/api/v1/ticketing/tickets",
            get(ticketing::list_tickets_handler).post(ticketing::create_ticket_handler),
        )
        .route(
            "/api/v1/ticketing/tickets/{id}",
            get(ticketing::get_ticket_handler),
        )
        .route(
            "/api/v1/ticketing/tickets/{id}/transition",
            post(ticketing::transition_ticket_handler),
        )
        .route(
            "/api/v1/ticketing/tickets/{id}/sla",
            get(ticketing::evaluate_ticket_sla_handler),
        )
        .route(
            "/api/v1/ticketing/tickets/{id}/comments",
            get(ticketing::list_ticket_comments_handler)
                .post(ticketing::add_ticket_comment_handler),
        )
        .route(
            "/api/v1/ticketing/tickets/{id}/attachments",
            get(ticketing::list_ticket_attachments_handler)
                .post(ticketing::add_ticket_attachment_handler),
        )
        .route(
            "/api/v1/field-service/work-orders",
            get(field_service::list_work_orders_handler)
                .post(field_service::create_work_order_handler),
        )
        .route(
            "/api/v1/field-service/work-orders/{id}/accept",
            post(field_service::accept_work_order_handler),
        )
        .route(
            "/api/v1/field-service/work-orders/{id}/checkin",
            post(field_service::checkin_work_order_handler),
        )
        .route(
            "/api/v1/field-service/work-orders/{id}/complete-psb",
            post(field_service::complete_psb_work_order_handler),
        )
        .route(
            "/api/v1/field-service/work-orders/{id}/complete-replacement",
            post(field_service::complete_replacement_work_order_handler),
        )
        .route(
            "/api/v1/analytics/executive-kpis",
            get(analytics::get_executive_kpis_handler),
        )
        .route(
            "/api/v1/olt/unconfigured-onts/discover",
            post(olt::discover_unconfigured_onts_handler),
        )
        .route(
            "/api/v1/olt/unconfigured-onts",
            get(olt::list_unconfigured_onts_handler),
        )
        .route(
            "/api/v1/olt/auto-provision",
            post(olt::auto_provision_ont_handler),
        )
        .route(
            "/api/v1/olt/provisioning-logs",
            get(olt::list_olt_provisioning_logs_handler),
        )
        .route(
            "/api/v1/subscriptions/{id}/diagnostics",
            get(olt::get_subscription_diagnostics_handler),
        )
        .route(
            "/api/v1/subscriptions/{id}/diagnostics/optical",
            post(olt::record_optical_telemetry_handler),
        )
        .route(
            "/api/v1/subscriptions/{id}/diagnostics/traffic",
            post(olt::record_traffic_sample_handler),
        )
        .route(
            "/api/v1/monitoring/alerts",
            get(monitoring_outage::list_monitoring_alerts_handler),
        )
        .route(
            "/api/v1/monitoring/impact",
            get(monitoring_outage::get_topology_impact_handler),
        )
        .route(
            "/api/v1/ticketing/tickets/{id}/children",
            post(monitoring_outage::link_child_tickets_handler),
        )
        .route(
            "/api/v1/ticketing/tickets/{id}/close-parent",
            post(monitoring_outage::close_parent_incident_handler),
        )
        .route(
            "/api/v1/portal/overview",
            get(customer_portal::portal_overview_handler),
        )
        .route(
            "/api/v1/portal/invoices",
            get(customer_portal::portal_list_invoices_handler),
        )
        .route(
            "/api/v1/portal/invoices/{id}/pdf",
            get(customer_portal::portal_invoice_pdf_handler),
        )
        .route(
            "/api/v1/portal/invoices/{id}/pay",
            post(customer_portal::portal_initiate_payment_handler),
        )
        .route(
            "/api/v1/portal/tickets",
            get(customer_portal::portal_list_tickets_handler)
                .post(customer_portal::portal_create_ticket_handler),
        )
        .route(
            "/api/v1/portal/tickets/{id}",
            get(customer_portal::portal_ticket_detail_handler),
        )
        .route(
            "/api/v1/portal/tickets/{id}/comments",
            post(customer_portal::portal_add_ticket_comment_handler),
        )
        .route(
            "/api/v1/portal/subscriptions/{id}/upgrade-options",
            get(customer_portal::portal_list_upgrade_options_handler),
        )
        .route(
            "/api/v1/portal/subscriptions/{id}/upgrade",
            post(customer_portal::portal_submit_upgrade_handler),
        )
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            rbac_authorization_middleware,
        ));

    Router::new()
        .route("/healthz", get(healthz_handler))
        .route("/metrics", get(metrics_handler))
        .route("/api/v1/auth/login", post(login_handler))
        .route("/api/v1/auth/refresh", post(refresh_handler))
        .route("/api/v1/auth/2fa/verify", post(mfa_sso::verify_mfa_handler))
        .route(
            "/api/v1/auth/sso/oidc/callback",
            post(mfa_sso::oidc_callback_handler),
        )
        .route("/api/v1/webhooks/payments", post(payment_webhook_handler))
        .route(
            "/api/v1/webhooks/monitoring/zabbix",
            post(monitoring_outage::zabbix_webhook_handler),
        )
        .route(
            "/api/v1/webhooks/monitoring/prometheus",
            post(monitoring_outage::prometheus_webhook_handler),
        )
        .route(
            "/api/public/v1/openapi.json",
            get(platform_enterprise::public_openapi_handler),
        )
        .route(
            "/api/public/v1/status",
            get(platform_enterprise::public_api_status_handler),
        )
        .merge(auth_protected_routes)
        .merge(branch_routes)
        .layer(middleware::from_fn(trace_and_metrics_middleware))
        .with_state(state)
}

async fn trace_and_metrics_middleware(mut req: Request, next: Next) -> Response {
    let start = Instant::now();
    let method = req.method().as_str().to_string();
    let path = req
        .extensions()
        .get::<MatchedPath>()
        .map(|mp| mp.as_str().to_string())
        .unwrap_or_else(|| req.uri().path().to_string());

    let trace_id = req
        .headers()
        .get(TRACE_ID_HEADER)
        .and_then(|v| v.to_str().ok())
        .and_then(|raw| TraceId::parse(raw).ok())
        .unwrap_or_default();

    req.extensions_mut().insert(trace_id.clone());

    let span = tracing::info_span!(
        "http_request",
        trace_id = %trace_id,
        method = %method,
        path = %path,
    );

    let mut response = next.run(req).instrument(span).await;
    let status = response.status().as_u16().to_string();
    let elapsed_secs = start.elapsed().as_secs_f64();

    metrics::counter!(
        "telcore_http_requests_total",
        "method" => method.clone(),
        "path" => path.clone(),
        "status" => status
    )
    .increment(1);
    metrics::histogram!(
        "telcore_http_request_duration_seconds",
        "method" => method,
        "path" => path
    )
    .record(elapsed_secs);

    if let Ok(header_value) = HeaderValue::from_str(trace_id.as_str()) {
        response
            .headers_mut()
            .insert(HeaderName::from_static(TRACE_ID_HEADER), header_value);
    }

    response
}

fn extract_bearer_token(req: &Request) -> Option<&str> {
    let header_val = req.headers().get(header::AUTHORIZATION)?.to_str().ok()?;
    header_val
        .strip_prefix("Bearer ")
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn required_permission_for_route(
    method: &axum::http::Method,
    matched_path: &str,
) -> Option<&'static str> {
    match (method.as_str(), matched_path) {
        ("GET", "/api/v1/auth/me")
        | ("POST", "/api/v1/auth/logout")
        | ("POST", "/api/v1/auth/2fa/enroll")
        | ("POST", "/api/v1/auth/2fa/confirm")
        | ("POST", "/api/v1/auth/2fa/disable") => None,
        ("POST", "/api/v1/auth/users/{id}/force-logout") => Some("session:revoke"),
        ("GET", "/api/v1/auth/sso/providers")
        | ("POST", "/api/v1/auth/sso/providers")
        | ("POST", "/api/v1/auth/sso/mappings") => Some("auth:sso_manage"),
        ("GET", "/api/v1/audit-logs") => Some("audit:read"),
        ("GET", "/api/v1/admin/outbox/dlq") => Some("outbox:read"),
        ("POST", "/api/v1/admin/outbox/dlq/{id}/requeue") => Some("outbox:requeue"),
        ("GET", "/api/v1/branches") | ("GET", "/api/v1/branches/{id}") => Some("branch:read"),
        ("POST", "/api/v1/branches")
        | ("PATCH", "/api/v1/branches/{id}")
        | ("DELETE", "/api/v1/branches/{id}")
        | ("POST", "/api/v1/branches/{id}/activate")
        | ("POST", "/api/v1/branches/{id}/deactivate") => Some("branch:write"),
        ("GET", "/api/v1/customers") | ("GET", "/api/v1/customers/{id}") => Some("customer:read"),
        ("POST", "/api/v1/customers")
        | ("PATCH", "/api/v1/customers/{id}")
        | ("POST", "/api/v1/customers/{id}/service-locations")
        | ("POST", "/api/v1/customers/{id}/documents") => Some("customer:write"),
        ("GET", "/api/v1/packages") | ("GET", "/api/v1/addons") => Some("package:read"),
        ("POST", "/api/v1/packages")
        | ("PATCH", "/api/v1/packages/{id}")
        | ("POST", "/api/v1/addons") => Some("package:write"),
        ("GET", "/api/v1/subscriptions/{id}") => Some("subscription:read"),
        ("POST", "/api/v1/subscriptions") | ("POST", "/api/v1/subscriptions/{id}/transition") => {
            Some("subscription:write")
        }
        ("POST", "/api/v1/invoices/{id}/payment-channels")
        | ("POST", "/api/v1/invoices/{id}/manual-payments") => Some("payment:write"),
        ("POST", "/api/v1/payments/{id}/verify") => Some("payment:verify"),
        ("GET", "/api/v1/customers/{id}/deposit") => Some("payment:read"),
        ("GET", "/api/v1/tax-configs/active") => Some("tax:read"),
        ("POST", "/api/v1/tax-configs") => Some("tax:write"),
        ("GET", "/api/v1/tax/coretax-export") => Some("tax:export"),
        ("POST", "/api/v1/invoices/{id}/adjustments") => Some("adjustment:write"),
        ("GET", "/api/v1/invoices/{id}/receivable") => Some("adjustment:read"),
        ("POST", "/api/v1/adjustments/{id}/decision") => Some("adjustment:approve"),
        ("POST", "/api/v1/billing/runs") => Some("billing:run"),
        ("GET", "/api/v1/invoices") => Some("billing:read"),
        ("GET", "/api/v1/accounting/coa")
        | ("GET", "/api/v1/accounting/journals")
        | ("GET", "/api/v1/accounting/reconciliation")
        | ("GET", "/api/v1/accounting/ar-aging") => Some("accounting:read"),
        ("GET", "/api/v1/accounting/export") => Some("accounting:export"),
        ("GET", "/api/v1/network/pops")
        | ("GET", "/api/v1/network/devices")
        | ("GET", "/api/v1/network/pon-ports")
        | ("GET", "/api/v1/network/odcs")
        | ("GET", "/api/v1/network/odps")
        | ("GET", "/api/v1/network/odp-assignments") => Some("network:read"),
        ("POST", "/api/v1/network/pops")
        | ("POST", "/api/v1/network/devices")
        | ("POST", "/api/v1/network/pon-ports")
        | ("POST", "/api/v1/network/odcs")
        | ("POST", "/api/v1/network/odps")
        | ("POST", "/api/v1/network/odp-assignments")
        | ("POST", "/api/v1/network/odp-assignments/{id}/release") => Some("network:write"),
        ("GET", "/api/v1/ipam/prefixes") | ("GET", "/api/v1/ipam/allocations") => Some("ipam:read"),
        ("POST", "/api/v1/ipam/prefixes")
        | ("POST", "/api/v1/ipam/allocations")
        | ("POST", "/api/v1/ipam/allocations/{id}/release") => Some("ipam:write"),
        ("GET", "/api/v1/radius/accounts")
        | ("GET", "/api/v1/radius/sessions")
        | ("GET", "/api/v1/radius/usage/{username}") => Some("radius:read"),
        ("POST", "/api/v1/radius/accounts")
        | ("POST", "/api/v1/radius/accounts/{subscription_id}/sync") => Some("radius:write"),
        ("GET", "/api/v1/network/nas-coa-configs")
        | ("GET", "/api/v1/network/provisioning-jobs") => Some("network:read"),
        ("POST", "/api/v1/network/nas-coa-configs")
        | ("POST", "/api/v1/network/provisioning-jobs")
        | ("POST", "/api/v1/network/provisioning-jobs/{id}/retry") => Some("network:coa_execute"),
        ("GET", "/api/v1/dunning/policies")
        | ("GET", "/api/v1/dunning/promise-to-pay")
        | ("GET", "/api/v1/dunning/executions") => Some("dunning:read"),
        ("POST", "/api/v1/dunning/policies")
        | ("POST", "/api/v1/dunning/promise-to-pay")
        | ("POST", "/api/v1/dunning/run")
        | ("POST", "/api/v1/dunning/auto-resume/{subscription_id}") => Some("dunning:write"),
        ("GET", "/api/v1/crm/coverage/odp")
        | ("GET", "/api/v1/crm/leads")
        | ("GET", "/api/v1/crm/service-changes")
        | ("GET", "/api/v1/crm/subscriptions/{subscription_id}/early-termination-penalty")
        | ("GET", "/api/v1/crm/baa") => Some("crm_lead:read"),
        ("POST", "/api/v1/crm/leads")
        | ("POST", "/api/v1/crm/leads/{id}/transition")
        | ("POST", "/api/v1/crm/leads/{id}/convert") => Some("crm_lead:write"),
        ("POST", "/api/v1/crm/service-changes") => Some("crm_service_change:write"),
        ("POST", "/api/v1/crm/baa") => Some("crm_baa:write"),
        ("GET", "/api/v1/inventory/warehouses")
        | ("GET", "/api/v1/inventory/items")
        | ("GET", "/api/v1/inventory/balances")
        | ("GET", "/api/v1/inventory/ledger")
        | ("GET", "/api/v1/inventory/devices")
        | ("GET", "/api/v1/inventory/devices/{id}/history")
        | ("GET", "/api/v1/inventory/reorder-alerts") => Some("inventory:read"),
        ("POST", "/api/v1/inventory/warehouses")
        | ("POST", "/api/v1/inventory/items")
        | ("POST", "/api/v1/inventory/stock/receive")
        | ("POST", "/api/v1/inventory/stock/transfer")
        | ("POST", "/api/v1/inventory/stock/consume")
        | ("POST", "/api/v1/inventory/devices")
        | ("POST", "/api/v1/inventory/devices/{id}/transition")
        | ("POST", "/api/v1/inventory/devices/{id}/warranty")
        | ("POST", "/api/v1/inventory/rma")
        | ("POST", "/api/v1/inventory/rma/{id}/transition")
        | ("POST", "/api/v1/inventory/reorder-policies")
        | ("POST", "/api/v1/inventory/reorder-alerts/evaluate")
        | ("POST", "/api/v1/inventory/stock-opname") => Some("inventory:write"),
        ("GET", "/api/v1/procurement/purchase-requests")
        | ("GET", "/api/v1/procurement/purchase-orders")
        | ("GET", "/api/v1/procurement/goods-receipts")
        | ("GET", "/api/v1/inventory/dismantle-orders")
        | ("GET", "/api/v1/procurement/vendor-price-history") => Some("procurement:read"),
        ("POST", "/api/v1/procurement/purchase-requests")
        | ("POST", "/api/v1/procurement/purchase-requests/{id}/transition")
        | ("POST", "/api/v1/procurement/purchase-orders")
        | ("POST", "/api/v1/procurement/goods-receipts")
        | ("POST", "/api/v1/inventory/dismantle-orders/{id}/transition")
        | ("POST", "/api/v1/procurement/vendor-bills")
        | ("POST", "/api/v1/procurement/vendor-bills/{id}/review") => Some("procurement:write"),
        ("GET", "/api/v1/ticketing/sla-policies")
        | ("GET", "/api/v1/ticketing/tickets")
        | ("GET", "/api/v1/ticketing/tickets/{id}")
        | ("GET", "/api/v1/ticketing/tickets/{id}/sla")
        | ("GET", "/api/v1/ticketing/tickets/{id}/comments")
        | ("GET", "/api/v1/ticketing/tickets/{id}/attachments") => Some("ticketing:read"),
        ("POST", "/api/v1/ticketing/sla-policies")
        | ("POST", "/api/v1/ticketing/sla-holidays")
        | ("POST", "/api/v1/ticketing/tickets")
        | ("POST", "/api/v1/ticketing/tickets/{id}/transition")
        | ("POST", "/api/v1/ticketing/tickets/{id}/comments")
        | ("POST", "/api/v1/ticketing/tickets/{id}/attachments") => Some("ticketing:write"),
        ("GET", "/api/v1/field-service/work-orders") => Some("field_service:read"),
        ("GET", "/api/v1/analytics/executive-kpis") => Some("analytics:read"),
        ("GET", "/api/v1/olt/unconfigured-onts")
        | ("GET", "/api/v1/olt/provisioning-logs")
        | ("GET", "/api/v1/subscriptions/{id}/diagnostics") => Some("diagnostics:read"),
        ("GET", "/api/v1/monitoring/alerts") | ("GET", "/api/v1/monitoring/impact") => {
            Some("monitoring:read")
        }
        ("POST", "/api/v1/ticketing/tickets/{id}/children")
        | ("POST", "/api/v1/ticketing/tickets/{id}/close-parent") => Some("ticketing:write"),
        ("GET", "/api/v1/portal/overview")
        | ("GET", "/api/v1/portal/invoices")
        | ("GET", "/api/v1/portal/invoices/{id}/pdf")
        | ("POST", "/api/v1/portal/invoices/{id}/pay")
        | ("GET", "/api/v1/portal/tickets")
        | ("POST", "/api/v1/portal/tickets")
        | ("GET", "/api/v1/portal/tickets/{id}")
        | ("POST", "/api/v1/portal/tickets/{id}/comments")
        | ("GET", "/api/v1/portal/subscriptions/{id}/upgrade-options")
        | ("POST", "/api/v1/portal/subscriptions/{id}/upgrade") => Some("portal:self_service"),
        ("POST", "/api/v1/olt/unconfigured-onts/discover")
        | ("POST", "/api/v1/olt/auto-provision")
        | ("POST", "/api/v1/subscriptions/{id}/diagnostics/optical")
        | ("POST", "/api/v1/subscriptions/{id}/diagnostics/traffic") => Some("olt:provision"),
        ("POST", "/api/v1/field-service/work-orders")
        | ("POST", "/api/v1/field-service/work-orders/{id}/accept")
        | ("POST", "/api/v1/field-service/work-orders/{id}/checkin")
        | ("POST", "/api/v1/field-service/work-orders/{id}/complete-psb")
        | ("POST", "/api/v1/field-service/work-orders/{id}/complete-replacement") => {
            Some("field_service:write")
        }
        ("GET", "/api/v1/platform/entities")
        | ("GET", "/api/v1/platform/entities/{id}/tax-report")
        | ("GET", "/api/v1/platform/approval-workflows")
        | ("GET", "/api/v1/platform/webhooks")
        | ("GET", "/api/v1/platform/webhooks/{id}/deliveries") => Some("platform:read"),
        ("POST", "/api/v1/platform/entities")
        | ("POST", "/api/v1/platform/entities/{id}/branches")
        | ("POST", "/api/v1/platform/entities/{id}/invoice-number")
        | ("POST", "/api/v1/platform/approval-workflows")
        | ("POST", "/api/v1/platform/approval-requests")
        | ("POST", "/api/v1/platform/approval-requests/{id}/decide")
        | ("POST", "/api/v1/platform/api-keys")
        | ("POST", "/api/v1/platform/api-keys/{id}/revoke")
        | ("POST", "/api/v1/platform/webhooks")
        | ("POST", "/api/v1/platform/webhooks/dispatch-event")
        | ("POST", "/api/v1/platform/webhooks/deliveries/{id}/attempt") => Some("platform:write"),
        ("GET", "/api/v1/b2b/quotations/{id}/pdf")
        | ("GET", "/api/v1/b2b/customers/{id}/churn-risk") => Some("b2b:read"),
        ("POST", "/api/v1/b2b/quotations")
        | ("POST", "/api/v1/b2b/quotations/{id}/convert")
        | ("POST", "/api/v1/b2b/partners")
        | ("POST", "/api/v1/b2b/partners/{id}/commissions")
        | ("POST", "/api/v1/b2b/fx-rates")
        | ("POST", "/api/v1/b2b/fx-rates/convert")
        | ("POST", "/api/v1/b2b/billing-groups")
        | ("POST", "/api/v1/b2b/billing-groups/{id}/split")
        | ("POST", "/api/v1/b2b/promos")
        | ("POST", "/api/v1/b2b/subscriptions/{id}/promos")
        | ("POST", "/api/v1/b2b/subscription-promos/{id}/apply-cycle")
        | ("POST", "/api/v1/b2b/autodebit-mandates")
        | ("POST", "/api/v1/b2b/bank-statements/import")
        | ("POST", "/api/v1/b2b/bank-statements/lines/{id}/confirm") => Some("b2b:write"),
        ("GET", "/api/v1/ops/auto-dispatch")
        | ("GET", "/api/v1/ops/kb/suggest")
        | ("GET", "/api/v1/ops/csat-nps/analytics") => Some("ops:read"),
        ("POST", "/api/v1/ops/carrier-services")
        | ("POST", "/api/v1/ops/technicians/profile")
        | ("POST", "/api/v1/ops/kb/articles")
        | ("POST", "/api/v1/ops/offline-sync")
        | ("POST", "/api/v1/ops/csat-nps") => Some("ops:write"),
        ("GET", "/api/v1/accounting/financial-statements") => Some("accounting:read"),
        ("POST", "/api/v1/accounting/manual-journals")
        | ("POST", "/api/v1/accounting/periods/close")
        | ("POST", "/api/v1/accounting/ap-bills")
        | ("POST", "/api/v1/accounting/ap-bills/{id}/pay")
        | ("POST", "/api/v1/accounting/fixed-assets")
        | ("POST", "/api/v1/accounting/fixed-assets/depreciate") => Some("accounting:write"),
        ("GET", "/api/v1/hr/payroll-recap") => Some("hr:read"),
        ("POST", "/api/v1/hr/employees")
        | ("POST", "/api/v1/hr/shifts")
        | ("POST", "/api/v1/hr/attendances") => Some("hr:write"),
        _ => Some("admin:unknown"),
    }
}

fn extract_target_branch_id(matched_path: &str, uri_path: &str) -> Option<Uuid> {
    if !matched_path.starts_with("/api/v1/branches/{id}") {
        return None;
    }
    let rest = uri_path.strip_prefix("/api/v1/branches/")?;
    let id_segment = rest.split('/').next()?;
    Uuid::parse_str(id_segment).ok()
}

async fn rbac_authorization_middleware(
    State(state): State<AppState>,
    mut req: Request,
    next: Next,
) -> Response {
    let matched_path = req
        .extensions()
        .get::<MatchedPath>()
        .map(|mp| mp.as_str().to_string())
        .unwrap_or_else(|| req.uri().path().to_string());

    // Fail-closed: protected routes require an active JWT service.
    let Some(jwt) = state.jwt.as_ref() else {
        return error_response(
            StatusCode::SERVICE_UNAVAILABLE,
            "auth service not configured",
        );
    };

    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    let Some(token) = extract_bearer_token(&req) else {
        return error_response(StatusCode::UNAUTHORIZED, "missing bearer token");
    };

    let claims = match jwt.verify_access_token(token) {
        Ok(c) => c,
        Err(_) => return error_response(StatusCode::UNAUTHORIZED, "invalid or expired token"),
    };

    match AuthRepo::is_session_active(pool, claims.sid).await {
        Ok(true) => {}
        Ok(false) => {
            return error_response(StatusCode::UNAUTHORIZED, "session has been revoked");
        }
        Err(err) => return map_db_error(err),
    }

    let auth_ctx = claims.into_auth_context();
    let target_branch = extract_target_branch_id(&matched_path, req.uri().path());

    if let Some(required_perm) = required_permission_for_route(req.method(), &matched_path) {
        if let Err(authz_err) = auth_ctx.authorize(required_perm, target_branch) {
            let (action, msg) = match authz_err {
                AuthzError::MissingPermission(_) => {
                    ("rbac.permission_denied", "insufficient permissions")
                }
                AuthzError::BranchScopeDenied(_) => {
                    ("rbac.branch_scope_denied", "branch access denied")
                }
            };
            let trace_id = req
                .extensions()
                .get::<TraceId>()
                .map(|t| t.as_str().to_string())
                .unwrap_or_else(|| TraceId::default().as_str().to_string());
            let _ = AuditRepo::append(
                pool,
                NewAuditLog {
                    actor_id: Some(auth_ctx.user_id),
                    actor_username: Some(auth_ctx.username.clone()),
                    branch_id: target_branch,
                    action: action.to_string(),
                    resource_type: "http_route".to_string(),
                    resource_id: format!("{} {}", req.method(), matched_path),
                    ip_address: None,
                    request_id: trace_id,
                    before_payload: None,
                    after_payload: Some(serde_json::json!({
                        "required_permission": required_perm,
                        "uri": req.uri().path(),
                    })),
                },
            )
            .await;
            return error_response(StatusCode::FORBIDDEN, msg);
        }
    }

    req.extensions_mut().insert(auth_ctx);
    next.run(req).await
}

async fn healthz_handler(State(state): State<AppState>) -> impl IntoResponse {
    let pg_ok = match &state.db {
        Some(pool) => telcore_db::health_check(pool).await.is_ok(),
        None => true,
    };
    let nats_ok = match &state.events {
        Some(bus) => bus.health_check().await.is_ok(),
        None => true,
    };

    let all_ok = pg_ok && nats_ok;
    let status_code = if all_ok {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };

    let body = HealthResponse {
        status: if all_ok { "ok" } else { "degraded" },
        service: "api-server",
        checks: HealthChecks {
            postgres: match (&state.db, pg_ok) {
                (None, _) => "not_configured",
                (Some(_), true) => "ok",
                (Some(_), false) => "error",
            },
            nats: match (&state.events, nats_ok) {
                (None, _) => "not_configured",
                (Some(_), true) => "ok",
                (Some(_), false) => "error",
            },
        },
    };

    (status_code, Json(body))
}

async fn metrics_handler(State(state): State<AppState>) -> impl IntoResponse {
    let rendered = state.metrics.render();
    (
        StatusCode::OK,
        [(
            header::CONTENT_TYPE,
            "text/plain; version=0.0.4; charset=utf-8",
        )],
        rendered,
    )
}

fn require_jwt(state: &AppState) -> Result<&JwtService, Response> {
    state.jwt.as_ref().ok_or_else(|| {
        error_response(
            StatusCode::SERVICE_UNAVAILABLE,
            "auth service not configured",
        )
    })
}

async fn login_handler(
    State(state): State<AppState>,
    Extension(trace_id): Extension<TraceId>,
    Json(payload): Json<LoginRequest>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let jwt = match require_jwt(&state) {
        Ok(j) => j,
        Err(resp) => return resp,
    };

    let rate_key = payload.identifier.trim().to_ascii_lowercase();
    let now = Utc::now();

    {
        let mut limiter = state.rate_limiter.lock().unwrap_or_else(|e| e.into_inner());
        if let RateLimitDecision::Limited {
            retry_after_seconds,
        } = limiter.check(&rate_key, now)
        {
            let mut resp = error_response(
                StatusCode::TOO_MANY_REQUESTS,
                "too many failed login attempts; try again later",
            );
            if let Ok(val) = HeaderValue::from_str(&retry_after_seconds.to_string()) {
                resp.headers_mut().insert(header::RETRY_AFTER, val);
            }
            return resp;
        }
    }

    let password_secret = match SecretString::new(payload.password) {
        Ok(s) => s,
        Err(_) => return error_response(StatusCode::UNAUTHORIZED, "invalid credentials"),
    };

    let user = match AuthRepo::find_by_identifier(pool, &payload.identifier).await {
        Ok(Some(u)) if u.is_active => u,
        Ok(_) => {
            let mut limiter = state.rate_limiter.lock().unwrap_or_else(|e| e.into_inner());
            limiter.record_failure(&rate_key, now);
            return error_response(StatusCode::UNAUTHORIZED, "invalid credentials");
        }
        Err(err) => return map_db_error(err),
    };

    let verified = verify_password(&password_secret, &user.password_hash).unwrap_or(false);
    if !verified {
        let mut limiter = state.rate_limiter.lock().unwrap_or_else(|e| e.into_inner());
        limiter.record_failure(&rate_key, now);
        return error_response(StatusCode::UNAUTHORIZED, "invalid credentials");
    }

    {
        let mut limiter = state.rate_limiter.lock().unwrap_or_else(|e| e.into_inner());
        limiter.record_success(&rate_key);
    }

    let totp_enabled = match telcore_db::mfa_sso::is_totp_enabled(pool, user.id).await {
        Ok(v) => v,
        Err(err) => return map_db_error(err),
    };
    if totp_enabled {
        let challenge_token = match jwt.issue_mfa_challenge_token(user.id, now) {
            Ok(t) => t,
            Err(_) => {
                return error_response(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "failed to issue mfa challenge token",
                )
            }
        };
        let _ = AuditRepo::append(
            pool,
            NewAuditLog {
                actor_id: Some(user.id),
                actor_username: Some(user.username.clone()),
                branch_id: None,
                action: "auth.login_mfa_challenge".to_string(),
                resource_type: "user_mfa_totp".to_string(),
                resource_id: user.id.to_string(),
                ip_address: None,
                request_id: trace_id.as_str().to_string(),
                before_payload: None,
                after_payload: Some(serde_json::json!({ "mfa_required": true })),
            },
        )
        .await;
        return (
            StatusCode::OK,
            Json(mfa_sso::MfaChallengeResponse {
                mfa_required: true,
                mfa_challenge_token: challenge_token,
                expires_in: 300,
            }),
        )
            .into_response();
    }

    let refresh_raw = generate_refresh_token();
    let refresh_hash = hash_refresh_token(&refresh_raw);
    let refresh_expires_at = now + Duration::days(REFRESH_TOKEN_TTL_DAYS);

    let session = match AuthRepo::create_session(
        pool,
        user.id,
        &refresh_hash,
        refresh_expires_at,
        None,
        None,
    )
    .await
    {
        Ok(s) => s,
        Err(err) => return map_db_error(err),
    };

    let auth_ctx = match AuthRepo::load_auth_context(pool, user.id, session.session_id).await {
        Ok(Some(ctx)) => ctx,
        Ok(None) => return error_response(StatusCode::UNAUTHORIZED, "account inactive"),
        Err(err) => return map_db_error(err),
    };

    let access_token = match jwt.issue_access_token(&auth_ctx, now) {
        Ok(t) => t,
        Err(_) => {
            return error_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                "failed to issue access token",
            )
        }
    };

    let mfa_enrollment_required = requires_mandatory_2fa(&auth_ctx.roles);
    (
        StatusCode::OK,
        Json(TokenResponse {
            token_type: "Bearer".to_string(),
            access_token,
            refresh_token: refresh_raw.expose_secret().to_string(),
            expires_in: jwt.ttl_seconds(),
            mfa_enrollment_required,
        }),
    )
        .into_response()
}

async fn refresh_handler(
    State(state): State<AppState>,
    Json(payload): Json<RefreshRequest>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let jwt = match require_jwt(&state) {
        Ok(j) => j,
        Err(resp) => return resp,
    };

    let old_secret = match SecretString::new(payload.refresh_token) {
        Ok(s) => s,
        Err(_) => return error_response(StatusCode::UNAUTHORIZED, "invalid refresh token"),
    };

    let now = Utc::now();
    let old_hash = hash_refresh_token(&old_secret);
    let new_raw = generate_refresh_token();
    let new_hash = hash_refresh_token(&new_raw);
    let new_expires_at = now + Duration::days(REFRESH_TOKEN_TTL_DAYS);

    match AuthRepo::rotate_refresh_token(pool, &old_hash, &new_hash, new_expires_at).await {
        Ok(RefreshRotationOutcome::Rotated {
            session_id,
            user_id,
            ..
        }) => {
            let auth_ctx = match AuthRepo::load_auth_context(pool, user_id, session_id).await {
                Ok(Some(ctx)) => ctx,
                Ok(None) => return error_response(StatusCode::UNAUTHORIZED, "account inactive"),
                Err(err) => return map_db_error(err),
            };
            let access_token = match jwt.issue_access_token(&auth_ctx, now) {
                Ok(t) => t,
                Err(_) => {
                    return error_response(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "failed to issue access token",
                    )
                }
            };
            (
                StatusCode::OK,
                Json(TokenResponse {
                    token_type: "Bearer".to_string(),
                    access_token,
                    refresh_token: new_raw.expose_secret().to_string(),
                    expires_in: jwt.ttl_seconds(),
                    mfa_enrollment_required: false,
                }),
            )
                .into_response()
        }
        Ok(RefreshRotationOutcome::TokenReuseDetected { family_id, user_id }) => {
            tracing::warn!(
                %family_id,
                %user_id,
                "refresh token reuse detected; revoked entire session chain"
            );
            error_response(
                StatusCode::UNAUTHORIZED,
                "refresh token reuse detected; session revoked",
            )
        }
        Ok(RefreshRotationOutcome::InvalidOrExpired) => {
            error_response(StatusCode::UNAUTHORIZED, "invalid or expired refresh token")
        }
        Err(err) => map_db_error(err),
    }
}

#[derive(Debug, Serialize)]
pub struct AuthProfileResponse {
    pub user_id: Uuid,
    pub username: String,
    pub roles: Vec<String>,
    pub permissions: Vec<String>,
    pub branch_ids: Vec<Uuid>,
    pub all_branches: bool,
}

async fn me_handler(Extension(auth): Extension<AuthContext>) -> impl IntoResponse {
    let profile = AuthProfileResponse {
        user_id: auth.user_id,
        username: auth.username,
        roles: auth.roles,
        permissions: auth.permissions.into_iter().collect(),
        branch_ids: auth.branch_ids,
        all_branches: auth.all_branches,
    };
    (StatusCode::OK, Json(profile))
}

async fn logout_handler(
    State(state): State<AppState>,
    Extension(auth_ctx): Extension<AuthContext>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    match AuthRepo::revoke_session(pool, auth_ctx.session_id, "user_logout").await {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(err) => map_db_error(err),
    }
}

async fn force_logout_handler(
    State(state): State<AppState>,
    Extension(auth_ctx): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Path(user_id): Path<Uuid>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    match AuthRepo::force_logout_user(pool, user_id, "admin_force_logout").await {
        Ok(revoked_sessions) => {
            let _ = AuditRepo::append(
                pool,
                NewAuditLog {
                    actor_id: Some(auth_ctx.user_id),
                    actor_username: Some(auth_ctx.username),
                    branch_id: None,
                    action: "auth.force_logout".to_string(),
                    resource_type: "user_session".to_string(),
                    resource_id: user_id.to_string(),
                    ip_address: None,
                    request_id: trace_id.as_str().to_string(),
                    before_payload: None,
                    after_payload: Some(serde_json::json!({
                        "target_user_id": user_id,
                        "revoked_sessions": revoked_sessions,
                    })),
                },
            )
            .await;

            (
                StatusCode::OK,
                Json(ForceLogoutResponse { revoked_sessions }),
            )
                .into_response()
        }
        Err(err) => map_db_error(err),
    }
}

#[derive(Debug, Deserialize)]
pub struct AuditLogQuery {
    pub request_id: Option<String>,
    pub resource_type: Option<String>,
    pub limit: Option<i64>,
}

async fn list_audit_logs_handler(
    State(state): State<AppState>,
    Extension(auth_ctx): Extension<AuthContext>,
    Query(query): Query<AuditLogQuery>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    match AuditRepo::list(
        pool,
        AuditLogFilter {
            request_id: query.request_id,
            resource_type: query.resource_type,
            branch_id: None,
            limit: query.limit.unwrap_or(50),
        },
    )
    .await
    {
        Ok(mut rows) => {
            if !auth_ctx.all_branches {
                rows.retain(|row| {
                    row.branch_id
                        .map(|bid| auth_ctx.can_access_branch(bid))
                        .unwrap_or(false)
                });
            }
            (StatusCode::OK, Json(rows)).into_response()
        }
        Err(err) => map_db_error(err),
    }
}

async fn list_outbox_dlq_handler(State(state): State<AppState>) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    match OutboxRepo::list_dlq(pool, 100).await {
        Ok(rows) => (StatusCode::OK, Json(rows)).into_response(),
        Err(err) => map_db_error(err),
    }
}

async fn requeue_outbox_dlq_handler(
    State(state): State<AppState>,
    Extension(auth_ctx): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Path(id): Path<Uuid>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    match OutboxRepo::requeue_dlq(pool, id).await {
        Ok(Some(event)) => {
            let _ = AuditRepo::append(
                pool,
                NewAuditLog {
                    actor_id: Some(auth_ctx.user_id),
                    actor_username: Some(auth_ctx.username),
                    branch_id: None,
                    action: "outbox.dlq_requeued".to_string(),
                    resource_type: "outbox_event".to_string(),
                    resource_id: event.id.to_string(),
                    ip_address: None,
                    request_id: trace_id.as_str().to_string(),
                    before_payload: Some(serde_json::json!({"status": "dlq"})),
                    after_payload: Some(serde_json::json!({"status": event.status})),
                },
            )
            .await;

            (StatusCode::OK, Json(event)).into_response()
        }
        Ok(None) => error_response(StatusCode::NOT_FOUND, "dlq event not found"),
        Err(err) => map_db_error(err),
    }
}

fn error_response(status: StatusCode, message: impl Into<String>) -> Response {
    (
        status,
        Json(ErrorBody {
            error: message.into(),
        }),
    )
        .into_response()
}

fn map_db_error(err: DbError) -> Response {
    match err {
        DbError::Conflict(msg) => error_response(StatusCode::CONFLICT, msg),
        DbError::Validation(msg) => error_response(StatusCode::BAD_REQUEST, msg),
        other => {
            tracing::error!(error = %other, "database error in api-server");
            error_response(StatusCode::INTERNAL_SERVER_ERROR, "internal server error")
        }
    }
}

fn require_db(state: &AppState) -> Result<&PgPool, Response> {
    state
        .db
        .as_ref()
        .ok_or_else(|| error_response(StatusCode::SERVICE_UNAVAILABLE, "database not configured"))
}

async fn create_branch_handler(
    State(state): State<AppState>,
    Extension(auth_ctx): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Json(payload): Json<CreateBranchRequest>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    let code = match BranchCode::parse(&payload.code) {
        Ok(c) => c,
        Err(err) => return error_response(StatusCode::BAD_REQUEST, err.to_string()),
    };

    let mut tx = match pool.begin().await {
        Ok(tx) => tx,
        Err(err) => return map_db_error(DbError::Sqlx(err)),
    };

    let branch = match BranchRepo::create_in_tx(
        &mut tx,
        CreateBranchInput {
            code,
            name: payload.name,
            region: payload.region,
            address: payload.address,
        },
    )
    .await
    {
        Ok(b) => b,
        Err(err) => return map_db_error(err),
    };

    let after_json = serde_json::to_value(&branch).ok();
    if let Err(err) = AuditRepo::append_in_tx(
        &mut tx,
        NewAuditLog {
            actor_id: Some(auth_ctx.user_id),
            actor_username: Some(auth_ctx.username),
            branch_id: Some(branch.id),
            action: "branch.created".to_string(),
            resource_type: "branch".to_string(),
            resource_id: branch.id.to_string(),
            ip_address: None,
            request_id: trace_id.as_str().to_string(),
            before_payload: None,
            after_payload: after_json.clone(),
        },
    )
    .await
    {
        return map_db_error(err);
    }

    if let Some(payload_json) = after_json {
        if let Err(err) = OutboxRepo::enqueue_in_tx(
            &mut tx,
            NewOutboxEvent {
                aggregate_type: "branch".to_string(),
                aggregate_id: branch.id.to_string(),
                event_type: "branch.created".to_string(),
                subject: "telcore.platform.branch.created".to_string(),
                trace_id: trace_id.as_str().to_string(),
                payload: payload_json,
                max_attempts: 5,
            },
        )
        .await
        {
            return map_db_error(err);
        }
    }

    if let Err(err) = tx.commit().await {
        return map_db_error(DbError::Sqlx(err));
    }

    (StatusCode::CREATED, Json(branch)).into_response()
}

async fn list_branches_handler(
    State(state): State<AppState>,
    auth_ctx: Option<Extension<AuthContext>>,
    Query(query): Query<ListBranchesQuery>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    match BranchRepo::list(pool, query.active).await {
        Ok(mut branches) => {
            if let Some(Extension(ctx)) = auth_ctx {
                if !ctx.all_branches {
                    branches.retain(|b| ctx.can_access_branch(b.id));
                }
            }
            (StatusCode::OK, Json(branches)).into_response()
        }
        Err(err) => map_db_error(err),
    }
}

async fn get_branch_handler(State(state): State<AppState>, Path(id): Path<Uuid>) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    match BranchRepo::get_by_id(pool, id).await {
        Ok(Some(branch)) => (StatusCode::OK, Json(branch)).into_response(),
        Ok(None) => error_response(StatusCode::NOT_FOUND, "branch not found"),
        Err(err) => map_db_error(err),
    }
}

async fn update_branch_handler(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    Json(payload): Json<UpdateBranchRequest>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    let code = match payload.code {
        Some(raw) => match BranchCode::parse(&raw) {
            Ok(c) => Some(c),
            Err(err) => return error_response(StatusCode::BAD_REQUEST, err.to_string()),
        },
        None => None,
    };

    match BranchRepo::update(
        pool,
        id,
        UpdateBranchInput {
            code,
            name: payload.name,
            region: payload.region,
            address: payload.address,
            is_active: payload.is_active,
        },
    )
    .await
    {
        Ok(Some(branch)) => (StatusCode::OK, Json(branch)).into_response(),
        Ok(None) => error_response(StatusCode::NOT_FOUND, "branch not found"),
        Err(err) => map_db_error(err),
    }
}

async fn activate_branch_handler(State(state): State<AppState>, Path(id): Path<Uuid>) -> Response {
    set_branch_active_handler(state, id, true).await
}

async fn deactivate_branch_handler(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Response {
    set_branch_active_handler(state, id, false).await
}

async fn set_branch_active_handler(state: AppState, id: Uuid, is_active: bool) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    match BranchRepo::set_active(pool, id, is_active).await {
        Ok(Some(branch)) => (StatusCode::OK, Json(branch)).into_response(),
        Ok(None) => error_response(StatusCode::NOT_FOUND, "branch not found"),
        Err(err) => map_db_error(err),
    }
}

#[derive(Debug, Deserialize)]
pub struct CreateCustomerRequest {
    pub customer_code: String,
    pub customer_type: String,
    pub full_name: String,
    pub company_name: Option<String>,
    pub nik: Option<String>,
    pub npwp: Option<String>,
    pub phone: String,
    pub email: Option<String>,
    pub billing_address: String,
    pub technical_contact: Option<ContactPerson>,
    pub finance_contact: Option<ContactPerson>,
}

#[derive(Debug, Deserialize)]
pub struct UpdateCustomerRequest {
    pub customer_type: Option<String>,
    pub full_name: Option<String>,
    pub company_name: Option<Option<String>>,
    pub nik: Option<Option<String>>,
    pub npwp: Option<Option<String>>,
    pub phone: Option<String>,
    pub email: Option<Option<String>>,
    pub billing_address: Option<String>,
    pub technical_contact: Option<Option<ContactPerson>>,
    pub finance_contact: Option<Option<ContactPerson>>,
    pub is_active: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub struct SearchCustomersQuery {
    pub q: Option<String>,
    pub customer_type: Option<String>,
    pub branch_id: Option<Uuid>,
    pub limit: Option<i64>,
}

#[derive(Debug, Deserialize)]
pub struct AddServiceLocationRequest {
    pub branch_id: Uuid,
    pub site_label: String,
    pub installation_address: String,
    pub site_contact: Option<ContactPerson>,
}

#[derive(Debug, Deserialize)]
pub struct AddCustomerDocumentRequest {
    pub document_type: String,
    pub file_name: String,
    pub content_type: String,
    pub storage_key: String,
    pub size_bytes: i64,
}

async fn create_customer_handler(
    State(state): State<AppState>,
    Extension(auth_ctx): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Json(payload): Json<CreateCustomerRequest>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    let code = match CustomerCode::parse(&payload.customer_code) {
        Ok(c) => c,
        Err(err) => return error_response(StatusCode::BAD_REQUEST, err.to_string()),
    };
    let cust_type = match CustomerType::parse(&payload.customer_type) {
        Ok(t) => t,
        Err(err) => return error_response(StatusCode::BAD_REQUEST, err.to_string()),
    };
    let identity = match validate_customer_identity(
        cust_type,
        payload.company_name.as_deref(),
        payload.nik.as_deref(),
        payload.npwp.as_deref(),
    ) {
        Ok(id) => id,
        Err(err) => return error_response(StatusCode::BAD_REQUEST, err.to_string()),
    };

    let mut tx = match pool.begin().await {
        Ok(tx) => tx,
        Err(err) => return map_db_error(DbError::Sqlx(err)),
    };

    let customer = match CustomerRepo::create_in_tx(
        &mut tx,
        CreateCustomerInput {
            customer_code: code,
            identity,
            full_name: payload.full_name,
            phone: payload.phone,
            email: payload.email,
            billing_address: payload.billing_address,
            technical_contact: payload.technical_contact,
            finance_contact: payload.finance_contact,
        },
    )
    .await
    {
        Ok(c) => c,
        Err(err) => return map_db_error(err),
    };

    let after_json = serde_json::to_value(&customer).ok();
    if let Err(err) = AuditRepo::append_in_tx(
        &mut tx,
        NewAuditLog {
            actor_id: Some(auth_ctx.user_id),
            actor_username: Some(auth_ctx.username),
            branch_id: None,
            action: "customer.created".to_string(),
            resource_type: "customer".to_string(),
            resource_id: customer.id.to_string(),
            ip_address: None,
            request_id: trace_id.as_str().to_string(),
            before_payload: None,
            after_payload: after_json.clone(),
        },
    )
    .await
    {
        return map_db_error(err);
    }

    if let Some(payload_json) = after_json {
        if let Err(err) = OutboxRepo::enqueue_in_tx(
            &mut tx,
            NewOutboxEvent {
                aggregate_type: "customer".to_string(),
                aggregate_id: customer.id.to_string(),
                event_type: "customer.created".to_string(),
                subject: "telcore.crm.customer.created".to_string(),
                trace_id: trace_id.as_str().to_string(),
                payload: payload_json,
                max_attempts: 5,
            },
        )
        .await
        {
            return map_db_error(err);
        }
    }

    if let Err(err) = tx.commit().await {
        return map_db_error(DbError::Sqlx(err));
    }

    (StatusCode::CREATED, Json(customer)).into_response()
}

async fn list_customers_handler(
    State(state): State<AppState>,
    Extension(auth_ctx): Extension<AuthContext>,
    Query(query): Query<SearchCustomersQuery>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    if let Some(bid) = query.branch_id {
        if !auth_ctx.can_access_branch(bid) {
            return error_response(StatusCode::FORBIDDEN, "branch access denied");
        }
    }

    let customer_type = match query.customer_type {
        Some(ref raw) => match CustomerType::parse(raw) {
            Ok(t) => Some(t),
            Err(err) => return error_response(StatusCode::BAD_REQUEST, err.to_string()),
        },
        None => None,
    };

    match CustomerRepo::search(
        pool,
        CustomerSearchFilter {
            query: query.q,
            customer_type,
            branch_id: query.branch_id,
            limit: query.limit.unwrap_or(50),
        },
    )
    .await
    {
        Ok(rows) => (StatusCode::OK, Json(rows)).into_response(),
        Err(err) => map_db_error(err),
    }
}

async fn get_customer_handler(State(state): State<AppState>, Path(id): Path<Uuid>) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    match CustomerRepo::get_by_id(pool, id).await {
        Ok(Some(detail)) => (StatusCode::OK, Json(detail)).into_response(),
        Ok(None) => error_response(StatusCode::NOT_FOUND, "customer not found"),
        Err(err) => map_db_error(err),
    }
}

async fn update_customer_handler(
    State(state): State<AppState>,
    Extension(auth_ctx): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Path(id): Path<Uuid>,
    Json(payload): Json<UpdateCustomerRequest>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    let mut tx = match pool.begin().await {
        Ok(tx) => tx,
        Err(err) => return map_db_error(DbError::Sqlx(err)),
    };

    let Some(existing) = (match CustomerRepo::find_raw_by_id_in_tx(&mut tx, id).await {
        Ok(row) => row,
        Err(err) => return map_db_error(err),
    }) else {
        return error_response(StatusCode::NOT_FOUND, "customer not found");
    };

    let merged_type = match payload.customer_type {
        Some(ref raw) => match CustomerType::parse(raw) {
            Ok(t) => t,
            Err(err) => return error_response(StatusCode::BAD_REQUEST, err.to_string()),
        },
        None => match CustomerType::parse(&existing.customer_type) {
            Ok(t) => t,
            Err(err) => return error_response(StatusCode::BAD_REQUEST, err.to_string()),
        },
    };
    let merged_company = payload
        .company_name
        .unwrap_or_else(|| existing.company_name.clone());
    let merged_nik = payload.nik.unwrap_or_else(|| existing.nik.clone());
    let merged_npwp = payload.npwp.unwrap_or_else(|| existing.npwp.clone());

    let identity = match validate_customer_identity(
        merged_type,
        merged_company.as_deref(),
        merged_nik.as_deref(),
        merged_npwp.as_deref(),
    ) {
        Ok(id) => id,
        Err(err) => return error_response(StatusCode::BAD_REQUEST, err.to_string()),
    };

    let existing_tech: Option<ContactPerson> = existing
        .technical_contact
        .clone()
        .and_then(|v| serde_json::from_value(v).ok());
    let existing_fin: Option<ContactPerson> = existing
        .finance_contact
        .clone()
        .and_then(|v| serde_json::from_value(v).ok());

    let before_json = serde_json::to_value(&existing).ok();

    let updated = match CustomerRepo::update_in_tx(
        &mut tx,
        id,
        UpdateCustomerInput {
            identity,
            full_name: payload.full_name.unwrap_or(existing.full_name),
            phone: payload.phone.unwrap_or(existing.phone),
            email: payload.email.unwrap_or(existing.email),
            billing_address: payload.billing_address.unwrap_or(existing.billing_address),
            technical_contact: payload.technical_contact.unwrap_or(existing_tech),
            finance_contact: payload.finance_contact.unwrap_or(existing_fin),
            is_active: payload.is_active.unwrap_or(existing.is_active),
        },
    )
    .await
    {
        Ok(Some(row)) => row,
        Ok(None) => return error_response(StatusCode::NOT_FOUND, "customer not found"),
        Err(err) => return map_db_error(err),
    };

    let after_json = serde_json::to_value(&updated).ok();
    if let Err(err) = AuditRepo::append_in_tx(
        &mut tx,
        NewAuditLog {
            actor_id: Some(auth_ctx.user_id),
            actor_username: Some(auth_ctx.username),
            branch_id: None,
            action: "customer.updated".to_string(),
            resource_type: "customer".to_string(),
            resource_id: updated.id.to_string(),
            ip_address: None,
            request_id: trace_id.as_str().to_string(),
            before_payload: before_json,
            after_payload: after_json.clone(),
        },
    )
    .await
    {
        return map_db_error(err);
    }

    if let Some(payload_json) = after_json {
        if let Err(err) = OutboxRepo::enqueue_in_tx(
            &mut tx,
            NewOutboxEvent {
                aggregate_type: "customer".to_string(),
                aggregate_id: updated.id.to_string(),
                event_type: "customer.updated".to_string(),
                subject: "telcore.crm.customer.updated".to_string(),
                trace_id: trace_id.as_str().to_string(),
                payload: payload_json,
                max_attempts: 5,
            },
        )
        .await
        {
            return map_db_error(err);
        }
    }

    if let Err(err) = tx.commit().await {
        return map_db_error(DbError::Sqlx(err));
    }

    (StatusCode::OK, Json(updated)).into_response()
}

async fn add_customer_service_location_handler(
    State(state): State<AppState>,
    Extension(auth_ctx): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Path(customer_id): Path<Uuid>,
    Json(payload): Json<AddServiceLocationRequest>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    if !auth_ctx.can_access_branch(payload.branch_id) {
        return error_response(StatusCode::FORBIDDEN, "branch access denied");
    }

    let mut tx = match pool.begin().await {
        Ok(tx) => tx,
        Err(err) => return map_db_error(DbError::Sqlx(err)),
    };

    let loc = match CustomerRepo::add_service_location_in_tx(
        &mut tx,
        NewServiceLocationInput {
            customer_id,
            branch_id: payload.branch_id,
            site_label: payload.site_label,
            installation_address: payload.installation_address,
            site_contact: payload.site_contact,
        },
    )
    .await
    {
        Ok(row) => row,
        Err(err) => return map_db_error(err),
    };

    let after_json = serde_json::to_value(&loc).ok();
    if let Err(err) = AuditRepo::append_in_tx(
        &mut tx,
        NewAuditLog {
            actor_id: Some(auth_ctx.user_id),
            actor_username: Some(auth_ctx.username),
            branch_id: Some(loc.branch_id),
            action: "customer.service_location_added".to_string(),
            resource_type: "customer_service_location".to_string(),
            resource_id: loc.id.to_string(),
            ip_address: None,
            request_id: trace_id.as_str().to_string(),
            before_payload: None,
            after_payload: after_json,
        },
    )
    .await
    {
        return map_db_error(err);
    }

    if let Err(err) = tx.commit().await {
        return map_db_error(DbError::Sqlx(err));
    }

    (StatusCode::CREATED, Json(loc)).into_response()
}

async fn add_customer_document_handler(
    State(state): State<AppState>,
    Extension(auth_ctx): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Path(customer_id): Path<Uuid>,
    Json(payload): Json<AddCustomerDocumentRequest>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    let storage_key = match validate_storage_key(&payload.storage_key) {
        Ok(k) => k,
        Err(err) => return error_response(StatusCode::BAD_REQUEST, err.to_string()),
    };

    let mut tx = match pool.begin().await {
        Ok(tx) => tx,
        Err(err) => return map_db_error(DbError::Sqlx(err)),
    };

    let doc = match CustomerRepo::add_document_in_tx(
        &mut tx,
        NewCustomerDocumentInput {
            customer_id,
            document_type: payload.document_type,
            file_name: payload.file_name,
            content_type: payload.content_type,
            storage_key,
            size_bytes: payload.size_bytes,
            uploaded_by: Some(auth_ctx.user_id),
        },
    )
    .await
    {
        Ok(row) => row,
        Err(err) => return map_db_error(err),
    };

    let after_json = serde_json::to_value(&doc).ok();
    if let Err(err) = AuditRepo::append_in_tx(
        &mut tx,
        NewAuditLog {
            actor_id: Some(auth_ctx.user_id),
            actor_username: Some(auth_ctx.username),
            branch_id: None,
            action: "customer.document_attached".to_string(),
            resource_type: "customer_document".to_string(),
            resource_id: doc.id.to_string(),
            ip_address: None,
            request_id: trace_id.as_str().to_string(),
            before_payload: None,
            after_payload: after_json,
        },
    )
    .await
    {
        return map_db_error(err);
    }

    if let Err(err) = tx.commit().await {
        return map_db_error(DbError::Sqlx(err));
    }

    (StatusCode::CREATED, Json(doc)).into_response()
}

#[derive(Debug, Deserialize)]
pub struct CreatePackageRequest {
    pub code: String,
    pub name: String,
    pub download_mbps: i32,
    pub upload_mbps: i32,
    pub burst_ratio: Option<String>,
    pub fup_gb: Option<i32>,
    pub currency: Option<String>,
    pub otc_amount: Decimal,
    pub mrc_amount: Decimal,
    pub sla_tier: String,
    pub radius_profile: String,
}

#[derive(Debug, Deserialize)]
pub struct UpdatePackageRequest {
    pub name: Option<String>,
    pub otc_amount: Option<Decimal>,
    pub mrc_amount: Option<Decimal>,
    pub burst_ratio: Option<Option<String>>,
    pub fup_gb: Option<Option<i32>>,
    pub sla_tier: Option<String>,
    pub radius_profile: Option<String>,
    pub is_active: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub struct ListPackagesQuery {
    pub active: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub struct CreateAddonRequest {
    pub code: String,
    pub name: String,
    pub addon_kind: String,
    pub currency: Option<String>,
    pub otc_amount: Decimal,
    pub mrc_amount: Decimal,
}

#[derive(Debug, Deserialize)]
pub struct SubscriptionAddonItem {
    pub addon_id: Uuid,
    pub quantity: i32,
}

#[derive(Debug, Deserialize)]
pub struct CreateSubscriptionRequest {
    pub subscription_code: String,
    pub customer_id: Uuid,
    pub service_location_id: Uuid,
    pub package_id: Uuid,
    pub discount_amount: Option<Decimal>,
    pub effective_date: Option<chrono::DateTime<Utc>>,
    pub addons: Option<Vec<SubscriptionAddonItem>>,
}

#[derive(Debug, Deserialize)]
pub struct TransitionSubscriptionRequest {
    pub target_status: String,
    pub effective_date: Option<chrono::DateTime<Utc>>,
    pub reason: Option<String>,
}

async fn create_package_handler(
    State(state): State<AppState>,
    Extension(auth_ctx): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Json(payload): Json<CreatePackageRequest>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    let code = match CatalogCode::parse(&payload.code) {
        Ok(c) => c,
        Err(err) => return error_response(StatusCode::BAD_REQUEST, err.to_string()),
    };
    let sla_tier = match SlaTier::parse(&payload.sla_tier) {
        Ok(s) => s,
        Err(err) => return error_response(StatusCode::BAD_REQUEST, err.to_string()),
    };

    let mut tx = match pool.begin().await {
        Ok(tx) => tx,
        Err(err) => return map_db_error(DbError::Sqlx(err)),
    };

    let pkg = match CatalogRepo::create_package_in_tx(
        &mut tx,
        CreatePackageInput {
            code,
            name: payload.name,
            download_mbps: payload.download_mbps,
            upload_mbps: payload.upload_mbps,
            burst_ratio: payload.burst_ratio,
            fup_gb: payload.fup_gb,
            currency: payload.currency.unwrap_or_else(|| "IDR".to_string()),
            otc_amount: payload.otc_amount,
            mrc_amount: payload.mrc_amount,
            sla_tier,
            radius_profile: payload.radius_profile,
        },
    )
    .await
    {
        Ok(p) => p,
        Err(err) => return map_db_error(err),
    };

    let after_json = serde_json::to_value(&pkg).ok();
    if let Err(err) = AuditRepo::append_in_tx(
        &mut tx,
        NewAuditLog {
            actor_id: Some(auth_ctx.user_id),
            actor_username: Some(auth_ctx.username),
            branch_id: None,
            action: "package.created".to_string(),
            resource_type: "service_package".to_string(),
            resource_id: pkg.id.to_string(),
            ip_address: None,
            request_id: trace_id.as_str().to_string(),
            before_payload: None,
            after_payload: after_json.clone(),
        },
    )
    .await
    {
        return map_db_error(err);
    }

    if let Some(payload_json) = after_json {
        if let Err(err) = OutboxRepo::enqueue_in_tx(
            &mut tx,
            NewOutboxEvent {
                aggregate_type: "service_package".to_string(),
                aggregate_id: pkg.id.to_string(),
                event_type: "package.created".to_string(),
                subject: "telcore.crm.package.created".to_string(),
                trace_id: trace_id.as_str().to_string(),
                payload: payload_json,
                max_attempts: 5,
            },
        )
        .await
        {
            return map_db_error(err);
        }
    }

    if let Err(err) = tx.commit().await {
        return map_db_error(DbError::Sqlx(err));
    }

    (StatusCode::CREATED, Json(pkg)).into_response()
}

async fn list_packages_handler(
    State(state): State<AppState>,
    Query(query): Query<ListPackagesQuery>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    match CatalogRepo::list_packages(pool, query.active).await {
        Ok(rows) => (StatusCode::OK, Json(rows)).into_response(),
        Err(err) => map_db_error(err),
    }
}

async fn update_package_handler(
    State(state): State<AppState>,
    Extension(auth_ctx): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Path(id): Path<Uuid>,
    Json(payload): Json<UpdatePackageRequest>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    let sla_tier = match payload.sla_tier {
        Some(ref raw) => match SlaTier::parse(raw) {
            Ok(s) => Some(s),
            Err(err) => return error_response(StatusCode::BAD_REQUEST, err.to_string()),
        },
        None => None,
    };

    let mut tx = match pool.begin().await {
        Ok(tx) => tx,
        Err(err) => return map_db_error(DbError::Sqlx(err)),
    };

    let Some(before) = (match CatalogRepo::find_package_for_update_in_tx(&mut tx, id).await {
        Ok(row) => row,
        Err(err) => return map_db_error(err),
    }) else {
        return error_response(StatusCode::NOT_FOUND, "service package not found");
    };

    let updated = match CatalogRepo::update_package_in_tx(
        &mut tx,
        id,
        UpdatePackageInput {
            name: payload.name,
            otc_amount: payload.otc_amount,
            mrc_amount: payload.mrc_amount,
            burst_ratio: payload.burst_ratio,
            fup_gb: payload.fup_gb,
            sla_tier,
            radius_profile: payload.radius_profile,
            is_active: payload.is_active,
        },
    )
    .await
    {
        Ok(Some(row)) => row,
        Ok(None) => return error_response(StatusCode::NOT_FOUND, "service package not found"),
        Err(err) => return map_db_error(err),
    };

    let before_json = serde_json::to_value(&before).ok();
    let after_json = serde_json::to_value(&updated).ok();

    if let Err(err) = AuditRepo::append_in_tx(
        &mut tx,
        NewAuditLog {
            actor_id: Some(auth_ctx.user_id),
            actor_username: Some(auth_ctx.username),
            branch_id: None,
            action: "package.updated".to_string(),
            resource_type: "service_package".to_string(),
            resource_id: updated.id.to_string(),
            ip_address: None,
            request_id: trace_id.as_str().to_string(),
            before_payload: before_json,
            after_payload: after_json.clone(),
        },
    )
    .await
    {
        return map_db_error(err);
    }

    if let Some(payload_json) = after_json {
        if let Err(err) = OutboxRepo::enqueue_in_tx(
            &mut tx,
            NewOutboxEvent {
                aggregate_type: "service_package".to_string(),
                aggregate_id: updated.id.to_string(),
                event_type: "package.updated".to_string(),
                subject: "telcore.crm.package.updated".to_string(),
                trace_id: trace_id.as_str().to_string(),
                payload: payload_json,
                max_attempts: 5,
            },
        )
        .await
        {
            return map_db_error(err);
        }
    }

    if let Err(err) = tx.commit().await {
        return map_db_error(DbError::Sqlx(err));
    }

    (StatusCode::OK, Json(updated)).into_response()
}

async fn create_addon_handler(
    State(state): State<AppState>,
    Extension(auth_ctx): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Json(payload): Json<CreateAddonRequest>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    let code = match CatalogCode::parse(&payload.code) {
        Ok(c) => c,
        Err(err) => return error_response(StatusCode::BAD_REQUEST, err.to_string()),
    };
    let addon_kind = match AddonKind::parse(&payload.addon_kind) {
        Ok(k) => k,
        Err(err) => return error_response(StatusCode::BAD_REQUEST, err.to_string()),
    };

    let mut tx = match pool.begin().await {
        Ok(tx) => tx,
        Err(err) => return map_db_error(DbError::Sqlx(err)),
    };

    let addon = match CatalogRepo::create_addon_in_tx(
        &mut tx,
        CreateAddonInput {
            code,
            name: payload.name,
            addon_kind,
            currency: payload.currency.unwrap_or_else(|| "IDR".to_string()),
            otc_amount: payload.otc_amount,
            mrc_amount: payload.mrc_amount,
        },
    )
    .await
    {
        Ok(a) => a,
        Err(err) => return map_db_error(err),
    };

    if let Err(err) = AuditRepo::append_in_tx(
        &mut tx,
        NewAuditLog {
            actor_id: Some(auth_ctx.user_id),
            actor_username: Some(auth_ctx.username),
            branch_id: None,
            action: "addon.created".to_string(),
            resource_type: "service_addon".to_string(),
            resource_id: addon.id.to_string(),
            ip_address: None,
            request_id: trace_id.as_str().to_string(),
            before_payload: None,
            after_payload: serde_json::to_value(&addon).ok(),
        },
    )
    .await
    {
        return map_db_error(err);
    }

    if let Err(err) = tx.commit().await {
        return map_db_error(DbError::Sqlx(err));
    }

    (StatusCode::CREATED, Json(addon)).into_response()
}

async fn list_addons_handler(State(state): State<AppState>) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    match CatalogRepo::list_addons(pool).await {
        Ok(rows) => (StatusCode::OK, Json(rows)).into_response(),
        Err(err) => map_db_error(err),
    }
}

async fn create_subscription_handler(
    State(state): State<AppState>,
    Extension(auth_ctx): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Json(payload): Json<CreateSubscriptionRequest>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    let discount_amount = payload.discount_amount.unwrap_or(Decimal::ZERO);
    if discount_amount > Decimal::ZERO && !auth_ctx.has_permission("package:pricing_override") {
        let _ = AuditRepo::append(
            pool,
            NewAuditLog {
                actor_id: Some(auth_ctx.user_id),
                actor_username: Some(auth_ctx.username.clone()),
                branch_id: None,
                action: "rbac.pricing_override_denied".to_string(),
                resource_type: "subscription".to_string(),
                resource_id: payload.subscription_code.clone(),
                ip_address: None,
                request_id: trace_id.as_str().to_string(),
                before_payload: None,
                after_payload: Some(serde_json::json!({
                    "requested_discount": discount_amount.to_string(),
                    "required_permission": "package:pricing_override",
                })),
            },
        )
        .await;
        return error_response(
            StatusCode::FORBIDDEN,
            "discount exceeds role authority; package:pricing_override required",
        );
    }

    let code = match CatalogCode::parse(&payload.subscription_code) {
        Ok(c) => c,
        Err(err) => return error_response(StatusCode::BAD_REQUEST, err.to_string()),
    };
    let addons = payload
        .addons
        .unwrap_or_default()
        .into_iter()
        .map(|a| (a.addon_id, a.quantity))
        .collect();

    let mut tx = match pool.begin().await {
        Ok(tx) => tx,
        Err(err) => return map_db_error(DbError::Sqlx(err)),
    };

    let sub = match CatalogRepo::create_subscription_in_tx(
        &mut tx,
        CreateSubscriptionInput {
            subscription_code: code,
            customer_id: payload.customer_id,
            service_location_id: payload.service_location_id,
            package_id: payload.package_id,
            discount_amount,
            effective_date: payload.effective_date.unwrap_or_else(Utc::now),
            addons,
            changed_by: Some(auth_ctx.user_id),
            request_id: trace_id.as_str().to_string(),
        },
    )
    .await
    {
        Ok(s) => s,
        Err(err) => return map_db_error(err),
    };

    let after_json = serde_json::to_value(&sub).ok();
    if let Err(err) = AuditRepo::append_in_tx(
        &mut tx,
        NewAuditLog {
            actor_id: Some(auth_ctx.user_id),
            actor_username: Some(auth_ctx.username),
            branch_id: None,
            action: "subscription.created".to_string(),
            resource_type: "subscription".to_string(),
            resource_id: sub.id.to_string(),
            ip_address: None,
            request_id: trace_id.as_str().to_string(),
            before_payload: None,
            after_payload: after_json.clone(),
        },
    )
    .await
    {
        return map_db_error(err);
    }

    if let Some(payload_json) = after_json {
        if let Err(err) = OutboxRepo::enqueue_in_tx(
            &mut tx,
            NewOutboxEvent {
                aggregate_type: "subscription".to_string(),
                aggregate_id: sub.id.to_string(),
                event_type: "subscription.created".to_string(),
                subject: "telcore.crm.subscription.created".to_string(),
                trace_id: trace_id.as_str().to_string(),
                payload: payload_json,
                max_attempts: 5,
            },
        )
        .await
        {
            return map_db_error(err);
        }
    }

    if let Err(err) = tx.commit().await {
        return map_db_error(DbError::Sqlx(err));
    }

    (StatusCode::CREATED, Json(sub)).into_response()
}

async fn get_subscription_handler(State(state): State<AppState>, Path(id): Path<Uuid>) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    match CatalogRepo::get_subscription_detail(pool, id).await {
        Ok(Some(detail)) => (StatusCode::OK, Json(detail)).into_response(),
        Ok(None) => error_response(StatusCode::NOT_FOUND, "subscription not found"),
        Err(err) => map_db_error(err),
    }
}

async fn transition_subscription_handler(
    State(state): State<AppState>,
    Extension(auth_ctx): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Path(id): Path<Uuid>,
    Json(payload): Json<TransitionSubscriptionRequest>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    let target_status = match SubscriptionStatus::parse(&payload.target_status) {
        Ok(s) => s,
        Err(err) => return error_response(StatusCode::BAD_REQUEST, err.to_string()),
    };

    let mut tx = match pool.begin().await {
        Ok(tx) => tx,
        Err(err) => return map_db_error(DbError::Sqlx(err)),
    };

    let (before, after) = match CatalogRepo::transition_subscription_in_tx(
        &mut tx,
        TransitionSubscriptionInput {
            subscription_id: id,
            target_status,
            effective_date: payload.effective_date.unwrap_or_else(Utc::now),
            reason: payload.reason,
            changed_by: Some(auth_ctx.user_id),
            request_id: trace_id.as_str().to_string(),
        },
    )
    .await
    {
        Ok(Some(pair)) => pair,
        Ok(None) => return error_response(StatusCode::NOT_FOUND, "subscription not found"),
        Err(err) => return map_db_error(err),
    };

    let before_json = serde_json::to_value(&before).ok();
    let after_json = serde_json::to_value(&after).ok();

    if let Err(err) = AuditRepo::append_in_tx(
        &mut tx,
        NewAuditLog {
            actor_id: Some(auth_ctx.user_id),
            actor_username: Some(auth_ctx.username),
            branch_id: None,
            action: "subscription.status_changed".to_string(),
            resource_type: "subscription".to_string(),
            resource_id: after.id.to_string(),
            ip_address: None,
            request_id: trace_id.as_str().to_string(),
            before_payload: before_json,
            after_payload: after_json.clone(),
        },
    )
    .await
    {
        return map_db_error(err);
    }

    if let Some(payload_json) = after_json {
        if let Err(err) = OutboxRepo::enqueue_in_tx(
            &mut tx,
            NewOutboxEvent {
                aggregate_type: "subscription".to_string(),
                aggregate_id: after.id.to_string(),
                event_type: "subscription.status_changed".to_string(),
                subject: "telcore.crm.subscription.status_changed".to_string(),
                trace_id: trace_id.as_str().to_string(),
                payload: payload_json,
                max_attempts: 5,
            },
        )
        .await
        {
            return map_db_error(err);
        }
    }

    if let Err(err) = tx.commit().await {
        return map_db_error(DbError::Sqlx(err));
    }

    (StatusCode::OK, Json(after)).into_response()
}

async fn delete_branch_handler(State(state): State<AppState>, Path(id): Path<Uuid>) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    match BranchRepo::delete(pool, id).await {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => error_response(StatusCode::NOT_FOUND, "branch not found"),
        Err(err) => map_db_error(err),
    }
}

#[derive(Debug, Deserialize)]
pub struct CreatePaymentChannelRequest {
    pub channel: String,
    pub bank_code: Option<String>,
    pub provider: String,
    pub expires_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Deserialize)]
pub struct PaymentWebhookPayload {
    pub invoice_id: Uuid,
    pub channel: String,
    pub amount: Decimal,
    pub currency: String,
    pub idempotency_key: String,
    pub external_reference: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct CreateManualPaymentRequest {
    pub amount: Decimal,
    pub currency: String,
    pub bank_name: String,
    pub external_reference: Option<String>,
    pub proof_storage_key: String,
    pub idempotency_key: String,
}

#[derive(Debug, Deserialize)]
pub struct VerifyManualPaymentRequest {
    pub approve: bool,
    pub notes: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct CustomerDepositResponse {
    pub customer_id: Uuid,
    pub balance: Decimal,
    pub ledger: Vec<CustomerDepositLedgerRecord>,
}

async fn create_payment_channel_handler(
    State(state): State<AppState>,
    Path(invoice_id): Path<Uuid>,
    Json(payload): Json<CreatePaymentChannelRequest>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    let channel = match PaymentChannel::parse(&payload.channel) {
        Ok(c) => c,
        Err(err) => return error_response(StatusCode::BAD_REQUEST, err.to_string()),
    };

    match PaymentRepo::upsert_payment_channel(
        pool,
        CreatePaymentChannelInput {
            invoice_id,
            channel,
            bank_code: payload.bank_code,
            provider: payload.provider,
            expires_at: payload.expires_at,
        },
    )
    .await
    {
        Ok(record) => (StatusCode::CREATED, Json(record)).into_response(),
        Err(err) => map_db_error(err),
    }
}

async fn payment_webhook_handler(
    State(state): State<AppState>,
    Extension(trace_id): Extension<TraceId>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(secret) = state.payment_webhook_secret.as_ref() else {
        return error_response(
            StatusCode::SERVICE_UNAVAILABLE,
            "payment webhook secret not configured",
        );
    };

    let Some(signature) = headers
        .get("x-payment-signature")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return error_response(
            StatusCode::UNAUTHORIZED,
            "missing payment webhook signature",
        );
    };

    if !verify_webhook_signature(secret, &body, signature) {
        return error_response(
            StatusCode::UNAUTHORIZED,
            "invalid payment webhook signature",
        );
    }

    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    let payload: PaymentWebhookPayload = match serde_json::from_slice(&body) {
        Ok(p) => p,
        Err(err) => {
            return error_response(
                StatusCode::BAD_REQUEST,
                format!("invalid webhook JSON payload: {err}"),
            );
        }
    };

    let channel = match PaymentChannel::parse(&payload.channel) {
        Ok(c) => c,
        Err(err) => return error_response(StatusCode::BAD_REQUEST, err.to_string()),
    };

    match PaymentRepo::settle_gateway_payment(
        pool,
        GatewayWebhookSettlementInput {
            invoice_id: payload.invoice_id,
            channel,
            amount: payload.amount,
            currency: payload.currency,
            idempotency_key: payload.idempotency_key,
            external_reference: payload.external_reference,
            trace_id: trace_id.as_str().to_string(),
        },
    )
    .await
    {
        Ok(res) => (StatusCode::OK, Json(res)).into_response(),
        Err(err) => map_db_error(err),
    }
}

async fn create_manual_payment_handler(
    State(state): State<AppState>,
    Path(invoice_id): Path<Uuid>,
    Json(payload): Json<CreateManualPaymentRequest>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    match PaymentRepo::create_manual_payment(
        pool,
        CreateManualPaymentInput {
            invoice_id,
            amount: payload.amount,
            currency: payload.currency,
            bank_name: payload.bank_name,
            external_reference: payload.external_reference,
            proof_storage_key: payload.proof_storage_key,
            idempotency_key: payload.idempotency_key,
        },
    )
    .await
    {
        Ok(record) => (StatusCode::CREATED, Json(record)).into_response(),
        Err(err) => map_db_error(err),
    }
}

async fn verify_manual_payment_handler(
    State(state): State<AppState>,
    Extension(auth_ctx): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Path(payment_id): Path<Uuid>,
    Json(payload): Json<VerifyManualPaymentRequest>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    let res = match PaymentRepo::verify_manual_payment(
        pool,
        VerifyManualPaymentInput {
            payment_id,
            approve: payload.approve,
            verified_by: auth_ctx.user_id,
            notes: payload.notes,
            trace_id: trace_id.as_str().to_string(),
        },
    )
    .await
    {
        Ok(r) => r,
        Err(err) => return map_db_error(err),
    };

    let action = if payload.approve {
        "payment.manual_approved"
    } else {
        "payment.manual_rejected"
    };
    let _ = AuditRepo::append(
        pool,
        NewAuditLog {
            actor_id: Some(auth_ctx.user_id),
            actor_username: Some(auth_ctx.username),
            branch_id: None,
            action: action.to_string(),
            resource_type: "payment".to_string(),
            resource_id: payment_id.to_string(),
            ip_address: None,
            request_id: trace_id.as_str().to_string(),
            before_payload: None,
            after_payload: serde_json::to_value(&res).ok(),
        },
    )
    .await;

    (StatusCode::OK, Json(res)).into_response()
}

async fn get_customer_deposit_handler(
    State(state): State<AppState>,
    Path(customer_id): Path<Uuid>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    let balance = match PaymentRepo::get_customer_deposit_balance(pool, customer_id).await {
        Ok(b) => b,
        Err(err) => return map_db_error(err),
    };
    let ledger = match PaymentRepo::list_customer_deposit_ledger(pool, customer_id).await {
        Ok(l) => l,
        Err(err) => return map_db_error(err),
    };

    (
        StatusCode::OK,
        Json(CustomerDepositResponse {
            customer_id,
            balance,
            ledger,
        }),
    )
        .into_response()
}

#[derive(Debug, Deserialize)]
pub struct UpsertTaxConfigRequest {
    pub code: String,
    pub name: String,
    pub tax_mode: String,
    pub dpp_mode: String,
    pub vat_rate: Decimal,
    pub dpp_numerator: i32,
    pub dpp_denominator: i32,
    pub credit_note_approval_threshold: Decimal,
    pub seller_npwp: String,
    pub seller_name: String,
    pub effective_from: NaiveDate,
    pub effective_to: Option<NaiveDate>,
    pub is_active: bool,
}

#[derive(Debug, Deserialize)]
pub struct CreateBillingAdjustmentRequest {
    pub adjustment_type: String,
    pub amount: Option<Decimal>,
    pub reason: String,
    pub sla_target_percent: Option<Decimal>,
    pub sla_downtime_minutes: Option<i32>,
    pub sla_period_minutes: Option<i32>,
    pub sla_mrc_amount: Option<Decimal>,
    pub idempotency_key: String,
}

#[derive(Debug, Deserialize)]
pub struct DecideAdjustmentRequest {
    pub approve: bool,
    pub notes: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct CoretaxExportQuery {
    pub period: String,
    pub tax_config_code: Option<String>,
}

async fn get_active_tax_config_handler(State(state): State<AppState>) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match TaxConfigRepo::get_active(pool).await {
        Ok(cfg) => (StatusCode::OK, Json(cfg)).into_response(),
        Err(err) => map_db_error(err),
    }
}

async fn upsert_tax_config_handler(
    State(state): State<AppState>,
    Extension(auth_ctx): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Json(payload): Json<UpsertTaxConfigRequest>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    let tax_mode = match TaxMode::parse(&payload.tax_mode) {
        Ok(m) => m,
        Err(err) => return error_response(StatusCode::BAD_REQUEST, err.to_string()),
    };
    let dpp_mode = match DppMode::parse(&payload.dpp_mode) {
        Ok(m) => m,
        Err(err) => return error_response(StatusCode::BAD_REQUEST, err.to_string()),
    };

    let record = match TaxConfigRepo::upsert_config(
        pool,
        UpsertTaxConfigInput {
            code: payload.code,
            name: payload.name,
            tax_mode,
            dpp_mode,
            vat_rate: payload.vat_rate,
            dpp_numerator: payload.dpp_numerator,
            dpp_denominator: payload.dpp_denominator,
            credit_note_approval_threshold: payload.credit_note_approval_threshold,
            seller_npwp: payload.seller_npwp,
            seller_name: payload.seller_name,
            effective_from: payload.effective_from,
            effective_to: payload.effective_to,
            is_active: payload.is_active,
        },
    )
    .await
    {
        Ok(r) => r,
        Err(err) => return map_db_error(err),
    };

    let _ = AuditRepo::append(
        pool,
        NewAuditLog {
            actor_id: Some(auth_ctx.user_id),
            actor_username: Some(auth_ctx.username),
            branch_id: None,
            action: "tax_config.upserted".to_string(),
            resource_type: "tax_configuration".to_string(),
            resource_id: record.id.to_string(),
            ip_address: None,
            request_id: trace_id.as_str().to_string(),
            before_payload: None,
            after_payload: serde_json::to_value(&record).ok(),
        },
    )
    .await;

    (StatusCode::CREATED, Json(record)).into_response()
}

async fn create_billing_adjustment_handler(
    State(state): State<AppState>,
    Extension(auth_ctx): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Path(invoice_id): Path<Uuid>,
    Json(payload): Json<CreateBillingAdjustmentRequest>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    let adjustment_type = match AdjustmentType::parse(&payload.adjustment_type) {
        Ok(t) => t,
        Err(err) => return error_response(StatusCode::BAD_REQUEST, err.to_string()),
    };

    let resolved_amount = match payload.amount {
        Some(a) => a,
        None if adjustment_type == AdjustmentType::SlaRestitution => {
            let (Some(mrc), Some(target), Some(downtime), Some(period)) = (
                payload.sla_mrc_amount,
                payload.sla_target_percent,
                payload.sla_downtime_minutes,
                payload.sla_period_minutes,
            ) else {
                return error_response(
                    StatusCode::BAD_REQUEST,
                    "sla_restitution requires either amount or sla_mrc_amount + sla_target_percent + sla_downtime_minutes + sla_period_minutes",
                );
            };
            if downtime < 0 || period <= 0 {
                return error_response(
                    StatusCode::BAD_REQUEST,
                    "invalid SLA downtime or period minutes",
                );
            }
            match calculate_sla_restitution(&SlaRestitutionInput {
                mrc_amount: mrc,
                currency: Currency::IDR,
                sla_target_percent: target,
                downtime_minutes: downtime as u32,
                period_total_minutes: period as u32,
            }) {
                Ok(calc) => calc.restitution_amount,
                Err(err) => return error_response(StatusCode::BAD_REQUEST, err.to_string()),
            }
        }
        None => {
            return error_response(StatusCode::BAD_REQUEST, "amount is required");
        }
    };

    let record = match AdjustmentRepo::create_adjustment(
        pool,
        CreateAdjustmentInput {
            invoice_id,
            adjustment_type,
            amount: resolved_amount,
            reason: payload.reason,
            sla_target_percent: payload.sla_target_percent,
            sla_downtime_minutes: payload.sla_downtime_minutes,
            sla_period_minutes: payload.sla_period_minutes,
            idempotency_key: payload.idempotency_key,
            created_by: Some(auth_ctx.user_id),
            trace_id: trace_id.as_str().to_string(),
        },
    )
    .await
    {
        Ok(r) => r,
        Err(err) => return map_db_error(err),
    };

    let _ = AuditRepo::append(
        pool,
        NewAuditLog {
            actor_id: Some(auth_ctx.user_id),
            actor_username: Some(auth_ctx.username),
            branch_id: None,
            action: "billing_adjustment.created".to_string(),
            resource_type: "billing_adjustment".to_string(),
            resource_id: record.id.to_string(),
            ip_address: None,
            request_id: trace_id.as_str().to_string(),
            before_payload: None,
            after_payload: serde_json::to_value(&record).ok(),
        },
    )
    .await;

    (StatusCode::CREATED, Json(record)).into_response()
}

async fn get_invoice_receivable_handler(
    State(state): State<AppState>,
    Path(invoice_id): Path<Uuid>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    match AdjustmentRepo::get_invoice_receivable_summary(pool, invoice_id).await {
        Ok(summary) => (StatusCode::OK, Json(summary)).into_response(),
        Err(err) => map_db_error(err),
    }
}

async fn decide_billing_adjustment_handler(
    State(state): State<AppState>,
    Extension(auth_ctx): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Path(adjustment_id): Path<Uuid>,
    Json(payload): Json<DecideAdjustmentRequest>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    let record = match AdjustmentRepo::decide_adjustment(
        pool,
        DecideAdjustmentInput {
            adjustment_id,
            approve: payload.approve,
            decided_by: auth_ctx.user_id,
            notes: payload.notes,
            trace_id: trace_id.as_str().to_string(),
        },
    )
    .await
    {
        Ok(r) => r,
        Err(err) => return map_db_error(err),
    };

    let action = if payload.approve {
        "billing_adjustment.approved"
    } else {
        "billing_adjustment.rejected"
    };
    let _ = AuditRepo::append(
        pool,
        NewAuditLog {
            actor_id: Some(auth_ctx.user_id),
            actor_username: Some(auth_ctx.username),
            branch_id: None,
            action: action.to_string(),
            resource_type: "billing_adjustment".to_string(),
            resource_id: record.id.to_string(),
            ip_address: None,
            request_id: trace_id.as_str().to_string(),
            before_payload: None,
            after_payload: serde_json::to_value(&record).ok(),
        },
    )
    .await;

    (StatusCode::OK, Json(record)).into_response()
}

async fn export_coretax_handler(
    State(state): State<AppState>,
    Query(query): Query<CoretaxExportQuery>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    match AdjustmentRepo::generate_coretax_export(
        pool,
        &query.period,
        query.tax_config_code.as_deref(),
    )
    .await
    {
        Ok(export) => (StatusCode::OK, Json(export)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[derive(Debug, Deserialize)]
pub struct ArAgingQuery {
    pub as_of: Option<NaiveDate>,
    pub segment: Option<String>,
    pub branch_id: Option<Uuid>,
    pub sales_user_id: Option<Uuid>,
}

#[derive(Debug, Deserialize)]
pub struct AccountingExportQuery {
    pub format: Option<String>,
    pub dataset: Option<String>,
    pub from_date: Option<NaiveDate>,
    pub to_date: Option<NaiveDate>,
    pub as_of: Option<NaiveDate>,
}

#[derive(Debug, Deserialize)]
pub struct ListInvoicesQuery {
    pub limit: Option<i64>,
}

#[derive(Debug, Deserialize)]
pub struct RunBillingRequest {
    pub run_date: NaiveDate,
    pub due_days: Option<u32>,
}

#[derive(Debug, Serialize)]
pub struct RunBillingResponse {
    pub billing_run_id: Uuid,
    pub run_date: NaiveDate,
    pub eligible_count: usize,
    pub created_count: usize,
    pub skipped_duplicate_count: usize,
}

async fn list_invoices_handler(
    State(state): State<AppState>,
    Query(query): Query<ListInvoicesQuery>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match BillingRepo::list_invoices(pool, query.limit.unwrap_or(100)).await {
        Ok(rows) => (StatusCode::OK, Json(rows)).into_response(),
        Err(err) => map_db_error(err),
    }
}

async fn run_billing_handler(
    State(state): State<AppState>,
    Extension(trace_id): Extension<TraceId>,
    Json(req): Json<RunBillingRequest>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let due_days = req.due_days.unwrap_or(14).clamp(1, 90);
    let run = match BillingRepo::create_billing_run(pool, req.run_date, trace_id.as_str()).await {
        Ok(r) => r,
        Err(err) => return map_db_error(err),
    };

    let mut after_id: Option<Uuid> = None;
    let mut eligible_count: usize = 0;
    let mut created_count: usize = 0;
    let mut skipped_duplicate_count: usize = 0;

    loop {
        let chunk = match BillingRepo::fetch_active_billable_chunk(pool, after_id, 500).await {
            Ok(c) => c,
            Err(err) => {
                let _ = BillingRepo::complete_billing_run(
                    pool,
                    run.id,
                    "failed",
                    eligible_count as i32,
                    created_count as i32,
                    skipped_duplicate_count as i32,
                )
                .await;
                return map_db_error(err);
            }
        };
        if chunk.is_empty() {
            break;
        }
        after_id = chunk.last().map(|item| item.subscription_id);

        let mut drafts = Vec::with_capacity(chunk.len());
        for item in &chunk {
            let period = match resolve_billing_period(
                item.billing_model,
                item.billing_cycle_type,
                item.activation_date,
                req.run_date,
            ) {
                Ok(Some(p)) => p,
                Ok(None) => continue,
                Err(err) => {
                    let _ = BillingRepo::complete_billing_run(
                        pool,
                        run.id,
                        "failed",
                        eligible_count as i32,
                        created_count as i32,
                        skipped_duplicate_count as i32,
                    )
                    .await;
                    return error_response(StatusCode::UNPROCESSABLE_ENTITY, err.to_string());
                }
            };
            match calculate_invoice_draft(item, period, req.run_date, due_days) {
                Ok(draft) => drafts.push(draft),
                Err(err) => {
                    let _ = BillingRepo::complete_billing_run(
                        pool,
                        run.id,
                        "failed",
                        eligible_count as i32,
                        created_count as i32,
                        skipped_duplicate_count as i32,
                    )
                    .await;
                    return error_response(StatusCode::UNPROCESSABLE_ENTITY, err.to_string());
                }
            }
        }
        eligible_count += drafts.len();
        if !drafts.is_empty() {
            match BillingRepo::insert_invoices_batch(pool, run.id, &drafts, trace_id.as_str(), true)
                .await
            {
                Ok(summary) => {
                    created_count += summary.inserted_count;
                    skipped_duplicate_count += summary.skipped_duplicate_count;
                }
                Err(err) => {
                    let _ = BillingRepo::complete_billing_run(
                        pool,
                        run.id,
                        "failed",
                        eligible_count as i32,
                        created_count as i32,
                        skipped_duplicate_count as i32,
                    )
                    .await;
                    return map_db_error(err);
                }
            }
        }
    }

    if let Err(err) = BillingRepo::complete_billing_run(
        pool,
        run.id,
        "completed",
        eligible_count as i32,
        created_count as i32,
        skipped_duplicate_count as i32,
    )
    .await
    {
        return map_db_error(err);
    }

    (
        StatusCode::CREATED,
        Json(RunBillingResponse {
            billing_run_id: run.id,
            run_date: req.run_date,
            eligible_count,
            created_count,
            skipped_duplicate_count,
        }),
    )
        .into_response()
}

#[derive(Debug, Deserialize)]
pub struct ListJournalsQuery {
    pub from_date: Option<NaiveDate>,
    pub to_date: Option<NaiveDate>,
}

async fn list_journals_handler(
    State(state): State<AppState>,
    Query(query): Query<ListJournalsQuery>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match AccountingRepo::list_journal_export_rows(pool, query.from_date, query.to_date).await {
        Ok(rows) => (StatusCode::OK, Json(rows)).into_response(),
        Err(err) => map_db_error(err),
    }
}

async fn list_coa_handler(State(state): State<AppState>) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match AccountingRepo::list_coa(pool).await {
        Ok(rows) => (StatusCode::OK, Json(rows)).into_response(),
        Err(err) => map_db_error(err),
    }
}

async fn ar_reconciliation_handler(State(state): State<AppState>) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match AccountingRepo::reconcile_ar_subledger(pool).await {
        Ok(summary) => (StatusCode::OK, Json(summary)).into_response(),
        Err(err) => map_db_error(err),
    }
}

async fn ar_aging_handler(
    State(state): State<AppState>,
    Query(query): Query<ArAgingQuery>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match AccountingRepo::ar_aging_report(
        pool,
        ArAgingFilter {
            as_of_date: query.as_of,
            customer_segment: query.segment,
            branch_id: query.branch_id,
            sales_user_id: query.sales_user_id,
        },
    )
    .await
    {
        Ok(report) => (StatusCode::OK, Json(report)).into_response(),
        Err(err) => map_db_error(err),
    }
}

async fn export_accounting_handler(
    State(state): State<AppState>,
    Query(query): Query<AccountingExportQuery>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let format = query
        .format
        .as_deref()
        .unwrap_or("csv")
        .trim()
        .to_ascii_lowercase();
    let dataset = query
        .dataset
        .as_deref()
        .unwrap_or("journals")
        .trim()
        .to_ascii_lowercase();

    match format.as_str() {
        "csv" => {
            if dataset == "ar_aging" {
                let aging = match AccountingRepo::ar_aging_report(
                    pool,
                    ArAgingFilter {
                        as_of_date: query.as_of,
                        ..Default::default()
                    },
                )
                .await
                {
                    Ok(a) => a,
                    Err(err) => return map_db_error(err),
                };
                let csv = export_ar_aging_csv(&aging.rows);
                (
                    StatusCode::OK,
                    [
                        (header::CONTENT_TYPE, "text/csv; charset=utf-8"),
                        (
                            header::CONTENT_DISPOSITION,
                            "attachment; filename=\"ar_aging.csv\"",
                        ),
                    ],
                    csv,
                )
                    .into_response()
            } else {
                let journals = match AccountingRepo::list_journal_export_rows(
                    pool,
                    query.from_date,
                    query.to_date,
                )
                .await
                {
                    Ok(j) => j,
                    Err(err) => return map_db_error(err),
                };
                let csv = export_journals_csv(&journals);
                (
                    StatusCode::OK,
                    [
                        (header::CONTENT_TYPE, "text/csv; charset=utf-8"),
                        (
                            header::CONTENT_DISPOSITION,
                            "attachment; filename=\"journals.csv\"",
                        ),
                    ],
                    csv,
                )
                    .into_response()
            }
        }
        "xlsx" => {
            let journals = match AccountingRepo::list_journal_export_rows(
                pool,
                query.from_date,
                query.to_date,
            )
            .await
            {
                Ok(j) => j,
                Err(err) => return map_db_error(err),
            };
            let invoices = match AccountingRepo::list_invoice_export_rows(
                pool,
                query.from_date,
                query.to_date,
            )
            .await
            {
                Ok(i) => i,
                Err(err) => return map_db_error(err),
            };
            let aging = match AccountingRepo::ar_aging_report(
                pool,
                ArAgingFilter {
                    as_of_date: query.as_of,
                    ..Default::default()
                },
            )
            .await
            {
                Ok(a) => a,
                Err(err) => return map_db_error(err),
            };
            let bytes = export_accounting_xlsx(&journals, &invoices, &aging.rows);
            (
                StatusCode::OK,
                [
                    (
                        header::CONTENT_TYPE,
                        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
                    ),
                    (
                        header::CONTENT_DISPOSITION,
                        "attachment; filename=\"telcore_accounting_report.xlsx\"",
                    ),
                ],
                bytes,
            )
                .into_response()
        }
        other => error_response(
            StatusCode::BAD_REQUEST,
            format!("unsupported export format: {other}; expected csv or xlsx"),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path as FsPath;

    #[test]
    fn infra_deploy_and_ci_files_exist() {
        let repo_root = FsPath::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(|p| p.parent())
            .expect("workspace root");

        let required_files = [
            "docker-compose.yml",
            ".env.example",
            ".github/workflows/ci.yml",
            "deploy/systemd/telcore-api-server.service",
            "deploy/systemd/telcore-billing-worker.service",
            "deploy/systemd/telcore-network-worker.service",
        ];

        for rel in required_files {
            assert!(
                repo_root.join(rel).is_file(),
                "expected required infra file to exist: {rel}"
            );
        }
    }

    #[test]
    fn api_config_fails_fast_in_production_without_jwt_secret() {
        let res = ApiConfig::from_lookup(|key| match key {
            "TELCORE_ENV" => Some("production".to_string()),
            _ => None,
        });
        assert!(
            res.is_err(),
            "production mode must fail fast when JWT_SECRET is missing"
        );

        let ok = ApiConfig::from_lookup(|key| match key {
            "TELCORE_ENV" => Some("production".to_string()),
            "JWT_SECRET" => Some("prod-super-secret-signing-key-2026".to_string()),
            _ => None,
        });
        assert!(ok.is_ok(), "production mode with JWT_SECRET must succeed");
    }
}
