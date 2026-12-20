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
    use axum::body::Body;
    use http::{Request, StatusCode};
    use http_body_util::BodyExt;
    use std::path::Path as FsPath;
    use std::sync::OnceLock;
    use telcore_core::{hash_password, TRACE_ID_HEADER};
    use telcore_db::auth::{AuthRepo, CreateUserInput};
    use tower::ServiceExt;

    fn test_metrics_handle() -> PrometheusHandle {
        static HANDLE: OnceLock<PrometheusHandle> = OnceLock::new();
        HANDLE
            .get_or_init(|| {
                telcore_events::observability::init_prometheus_recorder()
                    .expect("prometheus recorder should initialize")
            })
            .clone()
    }

    fn test_jwt_service() -> JwtService {
        JwtService::new(
            SecretString::new("test-jwt-secret-key-for-telcore-api-server").expect("secret"),
            900,
        )
        .expect("jwt")
    }

    #[tokio::test]
    async fn healthz_returns_ok_and_preserves_incoming_trace_id() {
        let app = build_router(AppState::with_default_limiter(
            None,
            None,
            test_metrics_handle(),
            None,
        ));

        let req = Request::builder()
            .uri("/healthz")
            .header(TRACE_ID_HEADER, "trace-api-healthz-001")
            .body(Body::empty())
            .expect("request");

        let resp = app.oneshot(req).await.expect("response");
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(
            resp.headers()
                .get(TRACE_ID_HEADER)
                .and_then(|v| v.to_str().ok()),
            Some("trace-api-healthz-001")
        );

        let body = resp
            .into_body()
            .collect()
            .await
            .expect("collect body")
            .to_bytes();
        let json: serde_json::Value = serde_json::from_slice(&body).expect("json");
        assert_eq!(json["status"], "ok");
        assert_eq!(json["service"], "api-server");
    }

    #[tokio::test]
    async fn healthz_generates_trace_id_when_header_is_absent() {
        let app = build_router(AppState::with_default_limiter(
            None,
            None,
            test_metrics_handle(),
            None,
        ));

        let req = Request::builder()
            .uri("/healthz")
            .body(Body::empty())
            .expect("request");

        let resp = app.oneshot(req).await.expect("response");
        assert_eq!(resp.status(), StatusCode::OK);
        let trace_header = resp
            .headers()
            .get(TRACE_ID_HEADER)
            .and_then(|v| v.to_str().ok())
            .expect("x-trace-id header should be generated");
        assert!(!trace_header.is_empty());
    }

    #[tokio::test]
    async fn metrics_endpoint_exposes_prometheus_format_after_requests() {
        let state = AppState::with_default_limiter(None, None, test_metrics_handle(), None);

        let _ = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .uri("/healthz")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("healthz response");

        let resp = build_router(state)
            .oneshot(
                Request::builder()
                    .uri("/metrics")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("metrics response");

        assert_eq!(resp.status(), StatusCode::OK);
        let body = resp
            .into_body()
            .collect()
            .await
            .expect("collect body")
            .to_bytes();
        let text = String::from_utf8(body.to_vec()).expect("utf8");
        assert!(
            text.contains("telcore_http_requests_total"),
            "expected telcore_http_requests_total in /metrics output, got:\n{text}"
        );
    }

    #[sqlx::test(migrations = "../../crates/db/migrations")]
    async fn branches_crud_http_api_and_matched_path_metrics(pool: PgPool) {
        let pw_hash =
            hash_password(&SecretString::new("AdminPass#2026").expect("pw")).expect("hash");
        let _admin = AuthRepo::create_user(
            &pool,
            CreateUserInput {
                username: "branch.admin".to_string(),
                email: "branch.admin@telcore.id".to_string(),
                password_hash: pw_hash,
                full_name: "Branch Admin".to_string(),
                role_slugs: vec!["super_admin".to_string()],
                branch_ids: vec![],
                all_branches: true,
            },
        )
        .await
        .expect("admin user");

        let state = AppState::with_default_limiter(
            Some(pool),
            None,
            test_metrics_handle(),
            Some(test_jwt_service()),
        );

        let login_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/auth/login")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        r#"{"identifier":"branch.admin","password":"AdminPass#2026"}"#,
                    ))
                    .expect("req"),
            )
            .await
            .expect("login resp");
        assert_eq!(login_resp.status(), StatusCode::OK);
        let tokens: TokenResponse = serde_json::from_slice(
            &login_resp
                .into_body()
                .collect()
                .await
                .expect("b")
                .to_bytes(),
        )
        .expect("tokens");
        let bearer = format!("Bearer {}", tokens.access_token);

        // 1. Create branch
        let create_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/branches")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::AUTHORIZATION, &bearer)
                    .body(Body::from(
                        r#"{"code":"mdn-01","name":"Cabang Medan","region":"Sumut"}"#,
                    ))
                    .expect("request"),
            )
            .await
            .expect("create response");
        assert_eq!(create_resp.status(), StatusCode::CREATED);
        let created_bytes = create_resp
            .into_body()
            .collect()
            .await
            .expect("body")
            .to_bytes();
        let created: serde_json::Value = serde_json::from_slice(&created_bytes).expect("json");
        assert_eq!(created["code"], "MDN-01");
        assert_eq!(created["is_active"], true);
        let branch_id = created["id"].as_str().expect("id string").to_string();

        // 2. Duplicate code -> 409 Conflict
        let dup_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/branches")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::AUTHORIZATION, &bearer)
                    .body(Body::from(r#"{"code":"MDN-01","name":"Cabang Duplikat"}"#))
                    .expect("request"),
            )
            .await
            .expect("dup response");
        assert_eq!(dup_resp.status(), StatusCode::CONFLICT);

        // 3. Get by ID
        let get_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/branches/{branch_id}"))
                    .header(header::AUTHORIZATION, &bearer)
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("get response");
        assert_eq!(get_resp.status(), StatusCode::OK);

        // 4. Deactivate
        let deact_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/branches/{branch_id}/deactivate"))
                    .header(header::AUTHORIZATION, &bearer)
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("deactivate response");
        assert_eq!(deact_resp.status(), StatusCode::OK);
        let deact_bytes = deact_resp
            .into_body()
            .collect()
            .await
            .expect("body")
            .to_bytes();
        let deact_json: serde_json::Value = serde_json::from_slice(&deact_bytes).expect("json");
        assert_eq!(deact_json["is_active"], false);

        // 5. Verify MatchedPath prevents high-cardinality UUID labels in /metrics
        let metrics_resp = build_router(state)
            .oneshot(
                Request::builder()
                    .uri("/metrics")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("metrics response");
        let metrics_bytes = metrics_resp
            .into_body()
            .collect()
            .await
            .expect("body")
            .to_bytes();
        let metrics_text = String::from_utf8(metrics_bytes.to_vec()).expect("utf8");
        assert!(
            metrics_text.contains(r#"path="/api/v1/branches/{id}""#),
            "expected MatchedPath template in metrics, got:\n{metrics_text}"
        );
        assert!(
            !metrics_text.contains(&branch_id),
            "raw UUID must not appear in Prometheus path label"
        );
    }

    #[sqlx::test(migrations = "../../crates/db/migrations")]
    async fn rbac_middleware_enforces_auditor_readonly_branch_scope_and_refresh_theft(
        pool: PgPool,
    ) {
        let b1 = BranchRepo::create(
            &pool,
            CreateBranchInput {
                code: BranchCode::parse("MDN-A").expect("code"),
                name: "Branch A".to_string(),
                region: None,
                address: None,
            },
        )
        .await
        .expect("b1");
        let b2 = BranchRepo::create(
            &pool,
            CreateBranchInput {
                code: BranchCode::parse("MDN-B").expect("code"),
                name: "Branch B".to_string(),
                region: None,
                address: None,
            },
        )
        .await
        .expect("b2");

        let pw_hash =
            hash_password(&SecretString::new("Password#2026").expect("pw")).expect("hash");

        let auditor = AuthRepo::create_user(
            &pool,
            CreateUserInput {
                username: "auditor1".to_string(),
                email: "auditor@telcore.id".to_string(),
                password_hash: pw_hash.clone(),
                full_name: "Internal Auditor".to_string(),
                role_slugs: vec!["auditor".to_string()],
                branch_ids: vec![b1.id],
                all_branches: false,
            },
        )
        .await
        .expect("auditor user");

        let admin = AuthRepo::create_user(
            &pool,
            CreateUserInput {
                username: "superadmin".to_string(),
                email: "admin@telcore.id".to_string(),
                password_hash: pw_hash,
                full_name: "Super Admin".to_string(),
                role_slugs: vec!["super_admin".to_string()],
                branch_ids: vec![],
                all_branches: true,
            },
        )
        .await
        .expect("admin user");

        let state = AppState::with_default_limiter(
            Some(pool),
            None,
            test_metrics_handle(),
            Some(test_jwt_service()),
        );

        // 1. Login as auditor
        let login_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/auth/login")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        r#"{"identifier":"auditor@telcore.id","password":"Password#2026"}"#,
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(login_resp.status(), StatusCode::OK);
        let aud_tokens: TokenResponse = serde_json::from_slice(
            &login_resp
                .into_body()
                .collect()
                .await
                .expect("body")
                .to_bytes(),
        )
        .expect("tokens");

        // 2. Auditor can read branch within scope (b1) -> 200 OK
        let read_b1 = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/branches/{}", b1.id))
                    .header(
                        header::AUTHORIZATION,
                        format!("Bearer {}", aud_tokens.access_token),
                    )
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(read_b1.status(), StatusCode::OK);

        // 3. Auditor CANNOT read branch outside scope (b2) -> 403 Forbidden
        let read_b2 = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/branches/{}", b2.id))
                    .header(
                        header::AUTHORIZATION,
                        format!("Bearer {}", aud_tokens.access_token),
                    )
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(read_b2.status(), StatusCode::FORBIDDEN);

        // 4. Auditor has ZERO write rights on ALL mutation endpoints -> 403 Forbidden
        let mutations = [
            (
                "POST",
                "/api/v1/branches".to_string(),
                r#"{"code":"NEW-01","name":"Forbidden"}"#,
            ),
            (
                "PATCH",
                format!("/api/v1/branches/{}", b1.id),
                r#"{"name":"Hacked"}"#,
            ),
            ("POST", format!("/api/v1/branches/{}/deactivate", b1.id), ""),
            ("DELETE", format!("/api/v1/branches/{}", b1.id), ""),
            (
                "POST",
                format!("/api/v1/auth/users/{}/force-logout", admin.id),
                "",
            ),
        ];

        for (method, uri, body_str) in mutations {
            let mut builder = Request::builder().method(method).uri(&uri).header(
                header::AUTHORIZATION,
                format!("Bearer {}", aud_tokens.access_token),
            );
            if !body_str.is_empty() {
                builder = builder.header(header::CONTENT_TYPE, "application/json");
            }
            let resp = build_router(state.clone())
                .oneshot(builder.body(Body::from(body_str)).expect("req"))
                .await
                .expect("resp");
            assert_eq!(
                resp.status(),
                StatusCode::FORBIDDEN,
                "auditor must receive 403 on {method} {uri}"
            );
        }

        // 5. Refresh rotation & reuse theft detection
        let rot1 = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/auth/refresh")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({"refresh_token": aud_tokens.refresh_token}).to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(rot1.status(), StatusCode::OK);
        let rotated_tokens: TokenResponse =
            serde_json::from_slice(&rot1.into_body().collect().await.expect("body").to_bytes())
                .expect("rotated");

        // Reusing old refresh token triggers theft detection (401) and kills session chain
        let reuse_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/auth/refresh")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({"refresh_token": aud_tokens.refresh_token}).to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(reuse_resp.status(), StatusCode::UNAUTHORIZED);

        // Even the newly rotated access token is now rejected because session was revoked
        let post_theft = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/branches/{}", b1.id))
                    .header(
                        header::AUTHORIZATION,
                        format!("Bearer {}", rotated_tokens.access_token),
                    )
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(post_theft.status(), StatusCode::UNAUTHORIZED);

        // 6. Super Admin can force-logout auditor
        let admin_login = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/auth/login")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        r#"{"identifier":"superadmin","password":"Password#2026"}"#,
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(admin_login.status(), StatusCode::OK);
        let admin_tokens: TokenResponse = serde_json::from_slice(
            &admin_login
                .into_body()
                .collect()
                .await
                .expect("body")
                .to_bytes(),
        )
        .expect("admin tokens");

        let force_resp = build_router(state)
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/auth/users/{}/force-logout", auditor.id))
                    .header(
                        header::AUTHORIZATION,
                        format!("Bearer {}", admin_tokens.access_token),
                    )
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(force_resp.status(), StatusCode::OK);
    }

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

    #[tokio::test]
    async fn rbac_middleware_fails_closed_when_jwt_is_not_configured() {
        let app = build_router(AppState::with_default_limiter(
            None,
            None,
            test_metrics_handle(),
            None,
        ));

        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/branches")
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(
            resp.status(),
            StatusCode::SERVICE_UNAVAILABLE,
            "protected routes must fail-closed when JWT service is absent"
        );
    }

    #[sqlx::test(migrations = "../../crates/db/migrations")]
    async fn sensitive_mutations_record_audit_logs_and_admin_dlq_requeue_enforces_rbac(
        pool: PgPool,
    ) {
        use telcore_db::outbox::{NewOutboxEvent, OutboxRepo};

        let pw_hash =
            hash_password(&SecretString::new("Password#2026").expect("pw")).expect("hash");

        let _admin = AuthRepo::create_user(
            &pool,
            CreateUserInput {
                username: "audit.admin".to_string(),
                email: "audit.admin@telcore.id".to_string(),
                password_hash: pw_hash.clone(),
                full_name: "Audit Admin".to_string(),
                role_slugs: vec!["super_admin".to_string()],
                branch_ids: vec![],
                all_branches: true,
            },
        )
        .await
        .expect("admin");

        let _auditor = AuthRepo::create_user(
            &pool,
            CreateUserInput {
                username: "audit.viewer".to_string(),
                email: "audit.viewer@telcore.id".to_string(),
                password_hash: pw_hash,
                full_name: "Auditor Viewer".to_string(),
                role_slugs: vec!["auditor".to_string()],
                branch_ids: vec![],
                all_branches: true,
            },
        )
        .await
        .expect("auditor");

        let state = AppState::with_default_limiter(
            Some(pool.clone()),
            None,
            test_metrics_handle(),
            Some(test_jwt_service()),
        );

        // Login admin & auditor
        let login = |identifier: &str| {
            let st = state.clone();
            let body = serde_json::json!({"identifier": identifier, "password": "Password#2026"})
                .to_string();
            async move {
                let resp = build_router(st)
                    .oneshot(
                        Request::builder()
                            .method("POST")
                            .uri("/api/v1/auth/login")
                            .header(header::CONTENT_TYPE, "application/json")
                            .body(Body::from(body))
                            .expect("req"),
                    )
                    .await
                    .expect("resp");
                assert_eq!(resp.status(), StatusCode::OK);
                serde_json::from_slice::<TokenResponse>(
                    &resp.into_body().collect().await.expect("b").to_bytes(),
                )
                .expect("tokens")
            }
        };

        let admin_tokens = login("audit.admin").await;
        let auditor_tokens = login("audit.viewer").await;

        // 1. Admin creates branch with explicit X-Trace-Id -> must create audit_log + outbox_event
        let trace_id = "trace-audit-branch-create-001";
        let create_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/branches")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(TRACE_ID_HEADER, trace_id)
                    .header(
                        header::AUTHORIZATION,
                        format!("Bearer {}", admin_tokens.access_token),
                    )
                    .body(Body::from(r#"{"code":"AUD-01","name":"POP Audit"}"#))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(create_resp.status(), StatusCode::CREATED);

        // Auditor queries GET /api/v1/audit-logs?request_id=...
        let audit_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/audit-logs?request_id={trace_id}"))
                    .header(
                        header::AUTHORIZATION,
                        format!("Bearer {}", auditor_tokens.access_token),
                    )
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(audit_resp.status(), StatusCode::OK);
        let audit_json: Vec<serde_json::Value> = serde_json::from_slice(
            &audit_resp
                .into_body()
                .collect()
                .await
                .expect("b")
                .to_bytes(),
        )
        .expect("audit json");
        assert_eq!(audit_json.len(), 1);
        assert_eq!(audit_json[0]["action"], "branch.created");
        assert_eq!(audit_json[0]["request_id"], trace_id);
        assert_eq!(audit_json[0]["after_payload"]["code"], "AUD-01");

        // 2. Seed a DLQ event and verify admin inspect/requeue + auditor 403 on requeue
        let ev = OutboxRepo::enqueue(
            &pool,
            NewOutboxEvent {
                aggregate_type: "branch".to_string(),
                aggregate_id: "AUD-01".to_string(),
                event_type: "branch.created".to_string(),
                subject: "telcore.platform.branch.created".to_string(),
                trace_id: trace_id.to_string(),
                payload: serde_json::json!({"code": "AUD-01"}),
                max_attempts: 1,
            },
        )
        .await
        .expect("enqueue");
        OutboxRepo::record_failure(&pool, ev.id, "fatal test", Utc::now(), true)
            .await
            .expect("move to dlq");

        // Auditor can inspect DLQ (200)
        let aud_dlq = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .uri("/api/v1/admin/outbox/dlq")
                    .header(
                        header::AUTHORIZATION,
                        format!("Bearer {}", auditor_tokens.access_token),
                    )
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(aud_dlq.status(), StatusCode::OK);

        // Auditor CANNOT requeue DLQ (403)
        let aud_requeue = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/admin/outbox/dlq/{}/requeue", ev.id))
                    .header(
                        header::AUTHORIZATION,
                        format!("Bearer {}", auditor_tokens.access_token),
                    )
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(aud_requeue.status(), StatusCode::FORBIDDEN);

        // Admin CAN requeue DLQ (200)
        let admin_requeue = build_router(state)
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/admin/outbox/dlq/{}/requeue", ev.id))
                    .header(
                        header::AUTHORIZATION,
                        format!("Bearer {}", admin_tokens.access_token),
                    )
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(admin_requeue.status(), StatusCode::OK);
    }

    #[sqlx::test(migrations = "../../crates/db/migrations")]
    async fn crm_customers_crud_multiservice_and_npwp_audit_trail(pool: PgPool) {
        let b1 = BranchRepo::create(
            &pool,
            CreateBranchInput {
                code: BranchCode::parse("MDN-C1").expect("code"),
                name: "Cabang Medan CRM".to_string(),
                region: None,
                address: None,
            },
        )
        .await
        .expect("b1");

        let b2 = BranchRepo::create(
            &pool,
            CreateBranchInput {
                code: BranchCode::parse("DEL-C2").expect("code"),
                name: "Cabang Deli Serdang CRM".to_string(),
                region: None,
                address: None,
            },
        )
        .await
        .expect("b2");

        let pw_hash =
            hash_password(&SecretString::new("SalesPass#2026").expect("pw")).expect("hash");
        let _sales = AuthRepo::create_user(
            &pool,
            CreateUserInput {
                username: "sales.lead".to_string(),
                email: "sales.lead@telcore.id".to_string(),
                password_hash: pw_hash,
                full_name: "Sales Lead".to_string(),
                role_slugs: vec!["super_admin".to_string()],
                branch_ids: vec![],
                all_branches: true,
            },
        )
        .await
        .expect("sales user");

        let state = AppState::with_default_limiter(
            Some(pool),
            None,
            test_metrics_handle(),
            Some(test_jwt_service()),
        );

        let login_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/auth/login")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        r#"{"identifier":"sales.lead","password":"SalesPass#2026"}"#,
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        let tokens: TokenResponse = serde_json::from_slice(
            &login_resp
                .into_body()
                .collect()
                .await
                .expect("b")
                .to_bytes(),
        )
        .expect("tokens");
        let bearer = format!("Bearer {}", tokens.access_token);

        // 1. Invalid residential customer (missing NIK) -> 400 Bad Request
        let invalid_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/customers")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::AUTHORIZATION, &bearer)
                    .body(Body::from(
                        r#"{"customer_code":"CUST-RES-001","customer_type":"residential","full_name":"Rina","phone":"081200001111","billing_address":"Jl. Merdeka 1"}"#,
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(invalid_resp.status(), StatusCode::BAD_REQUEST);

        // 2. Create Corporate customer with NPWP & separate tech/finance contacts -> 201 Created
        let create_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/customers")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::AUTHORIZATION, &bearer)
                    .body(Body::from(
                        r#"{"customer_code":"CUST-CORP-100","customer_type":"corporate","full_name":"Hendra Wijaya","company_name":"PT Medan Prima Net","npwp":"01.234.567.8-901.000","phone":"081299998888","email":"billing@mprima.id","billing_address":"Jl. Asia No. 12, Medan","technical_contact":{"name":"Dedi NOC","email":"dedi@mprima.id","phone":"081300001111"},"finance_contact":{"name":"Lina Fin","email":"lina@mprima.id","phone":"081300002222"}}"#,
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(create_resp.status(), StatusCode::CREATED);
        let created: serde_json::Value = serde_json::from_slice(
            &create_resp
                .into_body()
                .collect()
                .await
                .expect("b")
                .to_bytes(),
        )
        .expect("created json");
        let cust_id = created["id"].as_str().expect("id").to_string();

        // 3. Attach 2 service locations across 2 different branches
        for (bid, label, addr) in [
            (b1.id, "Kantor Pusat", "Jl. Asia No. 12"),
            (b2.id, "Pabrik Tanjung Morawa", "Jl. Lintas Sumatera KM 18"),
        ] {
            let loc_resp = build_router(state.clone())
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri(format!("/api/v1/customers/{cust_id}/service-locations"))
                        .header(header::CONTENT_TYPE, "application/json")
                        .header(header::AUTHORIZATION, &bearer)
                        .body(Body::from(
                            serde_json::json!({
                                "branch_id": bid,
                                "site_label": label,
                                "installation_address": addr,
                            })
                            .to_string(),
                        ))
                        .expect("req"),
                )
                .await
                .expect("resp");
            assert_eq!(loc_resp.status(), StatusCode::CREATED);
        }

        // 4. Update NPWP with explicit trace_id -> must be recorded in audit_logs with before & after
        let trace_id = "trace-npwp-update-001";
        let patch_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("PATCH")
                    .uri(format!("/api/v1/customers/{cust_id}"))
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::AUTHORIZATION, &bearer)
                    .header(TRACE_ID_HEADER, trace_id)
                    .body(Body::from(r#"{"npwp":"09.876.543.2-109.000"}"#))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(patch_resp.status(), StatusCode::OK);

        // Verify audit_logs captured NPWP before & after with matching request_id
        let audit_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/audit-logs?request_id={trace_id}"))
                    .header(header::AUTHORIZATION, &bearer)
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(audit_resp.status(), StatusCode::OK);
        let audits: Vec<serde_json::Value> = serde_json::from_slice(
            &audit_resp
                .into_body()
                .collect()
                .await
                .expect("b")
                .to_bytes(),
        )
        .expect("audits");
        assert_eq!(audits.len(), 1);
        assert_eq!(audits[0]["action"], "customer.updated");
        assert_eq!(audits[0]["before_payload"]["npwp"], "012345678901000");
        assert_eq!(audits[0]["after_payload"]["npwp"], "098765432109000");

        // 5. Search by new NPWP and branch b2
        let search_resp = build_router(state)
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/v1/customers?q=098765432109000&branch_id={}",
                        b2.id
                    ))
                    .header(header::AUTHORIZATION, &bearer)
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(search_resp.status(), StatusCode::OK);
        let found: Vec<serde_json::Value> = serde_json::from_slice(
            &search_resp
                .into_body()
                .collect()
                .await
                .expect("b")
                .to_bytes(),
        )
        .expect("found");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0]["id"], cust_id);
    }

    #[sqlx::test(migrations = "../../crates/db/migrations")]
    async fn catalog_pricing_rbac_audit_and_subscription_state_machine_http(pool: PgPool) {
        let branch = BranchRepo::create(
            &pool,
            CreateBranchInput {
                code: BranchCode::parse("MDN-SUB").expect("code"),
                name: "Cabang Medan Sub".to_string(),
                region: None,
                address: None,
            },
        )
        .await
        .expect("branch");

        let pw_hash =
            hash_password(&SecretString::new("CatalogPass#2026").expect("pw")).expect("hash");

        let _admin = AuthRepo::create_user(
            &pool,
            CreateUserInput {
                username: "cat.admin".to_string(),
                email: "cat.admin@telcore.id".to_string(),
                password_hash: pw_hash.clone(),
                full_name: "Catalog Admin".to_string(),
                role_slugs: vec!["super_admin".to_string()],
                branch_ids: vec![],
                all_branches: true,
            },
        )
        .await
        .expect("admin");

        let _sales = AuthRepo::create_user(
            &pool,
            CreateUserInput {
                username: "cat.sales".to_string(),
                email: "cat.sales@telcore.id".to_string(),
                password_hash: pw_hash,
                full_name: "Sales CS".to_string(),
                role_slugs: vec!["sales_cs".to_string()],
                branch_ids: vec![branch.id],
                all_branches: false,
            },
        )
        .await
        .expect("sales");

        let state = AppState::with_default_limiter(
            Some(pool),
            None,
            test_metrics_handle(),
            Some(test_jwt_service()),
        );

        let login = |id: &str| {
            let st = state.clone();
            let body =
                serde_json::json!({"identifier": id, "password": "CatalogPass#2026"}).to_string();
            async move {
                let resp = build_router(st)
                    .oneshot(
                        Request::builder()
                            .method("POST")
                            .uri("/api/v1/auth/login")
                            .header(header::CONTENT_TYPE, "application/json")
                            .body(Body::from(body))
                            .expect("req"),
                    )
                    .await
                    .expect("resp");
                assert_eq!(resp.status(), StatusCode::OK);
                serde_json::from_slice::<TokenResponse>(
                    &resp.into_body().collect().await.expect("b").to_bytes(),
                )
                .expect("tokens")
            }
        };

        let admin_bearer = format!("Bearer {}", login("cat.admin").await.access_token);
        let sales_bearer = format!("Bearer {}", login("cat.sales").await.access_token);

        // 1. Admin creates package & add-on
        let pkg_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/packages")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::AUTHORIZATION, &admin_bearer)
                    .body(Body::from(
                        r#"{"code":"HOME-100M","name":"Home 100Mbps","download_mbps":100,"upload_mbps":50,"burst_ratio":"120M/60M","otc_amount":"250000.0000","mrc_amount":"350000.0000","sla_tier":"silver","radius_profile":"pppoe-100m"}"#,
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(pkg_resp.status(), StatusCode::CREATED);
        let pkg: serde_json::Value =
            serde_json::from_slice(&pkg_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("pkg");
        let pkg_id = pkg["id"].as_str().expect("id").to_string();

        // 2. Sales & CS attempting to modify package price -> 403 Forbidden + recorded in audit_logs
        let denied_trace = "trace-sales-price-denied-001";
        let sales_patch = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("PATCH")
                    .uri(format!("/api/v1/packages/{pkg_id}"))
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::AUTHORIZATION, &sales_bearer)
                    .header(TRACE_ID_HEADER, denied_trace)
                    .body(Body::from(r#"{"mrc_amount":"100000.0000"}"#))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(sales_patch.status(), StatusCode::FORBIDDEN);

        // Verify denial was recorded in audit_logs
        let denied_audit = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/audit-logs?request_id={denied_trace}"))
                    .header(header::AUTHORIZATION, &admin_bearer)
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(denied_audit.status(), StatusCode::OK);
        let denied_rows: Vec<serde_json::Value> = serde_json::from_slice(
            &denied_audit
                .into_body()
                .collect()
                .await
                .expect("b")
                .to_bytes(),
        )
        .expect("rows");
        assert_eq!(denied_rows.len(), 1);
        assert_eq!(denied_rows[0]["action"], "rbac.permission_denied");

        // 3. Create customer & service location
        let cust_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/customers")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::AUTHORIZATION, &sales_bearer)
                    .body(Body::from(
                        r#"{"customer_code":"CUST-SUB-01","customer_type":"residential","full_name":"Tono","nik":"1271012345678911","phone":"081234560000","billing_address":"Jl. Setiabudi 5"}"#,
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(cust_resp.status(), StatusCode::CREATED);
        let cust: serde_json::Value =
            serde_json::from_slice(&cust_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("cust");
        let cust_id = cust["id"].as_str().expect("id").to_string();

        let loc_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/customers/{cust_id}/service-locations"))
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::AUTHORIZATION, &sales_bearer)
                    .body(Body::from(
                        serde_json::json!({
                            "branch_id": branch.id,
                            "site_label": "Rumah",
                            "installation_address": "Jl. Setiabudi 5"
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(loc_resp.status(), StatusCode::CREATED);
        let loc: serde_json::Value =
            serde_json::from_slice(&loc_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("loc");
        let loc_id = loc["id"].as_str().expect("id").to_string();

        // 4. Sales & CS attempting unauthorized discount > 0 -> 403 Forbidden
        let unauth_disc = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/subscriptions")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::AUTHORIZATION, &sales_bearer)
                    .body(Body::from(
                        serde_json::json!({
                            "subscription_code": "SUB-DISC-01",
                            "customer_id": cust_id,
                            "service_location_id": loc_id,
                            "package_id": pkg_id,
                            "discount_amount": "50000.0000"
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(unauth_disc.status(), StatusCode::FORBIDDEN);

        // 5. Sales & CS creates subscription with zero discount -> 201 Created (Draft)
        let sub_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/subscriptions")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::AUTHORIZATION, &sales_bearer)
                    .body(Body::from(
                        serde_json::json!({
                            "subscription_code": "SUB-OK-01",
                            "customer_id": cust_id,
                            "service_location_id": loc_id,
                            "package_id": pkg_id,
                            "discount_amount": "0"
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(sub_resp.status(), StatusCode::CREATED);
        let sub: serde_json::Value =
            serde_json::from_slice(&sub_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("sub");
        let sub_id = sub["id"].as_str().expect("id").to_string();

        // 6. Illegal transition Draft -> Active rejected with 400 Bad Request
        let bad_trans = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/subscriptions/{sub_id}/transition"))
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::AUTHORIZATION, &sales_bearer)
                    .body(Body::from(r#"{"target_status":"active"}"#))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(bad_trans.status(), StatusCode::BAD_REQUEST);

        // 7. Legal transition Draft -> Survey -> 200 OK
        let ok_trans = build_router(state)
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/subscriptions/{sub_id}/transition"))
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::AUTHORIZATION, &sales_bearer)
                    .body(Body::from(
                        r#"{"target_status":"survey","reason":"scheduled survey"}"#,
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(ok_trans.status(), StatusCode::OK);
    }

    #[sqlx::test(migrations = "../../crates/db/migrations")]
    async fn payment_webhook_signature_idempotency_and_manual_verification_http(pool: PgPool) {
        use chrono::NaiveDate;
        use telcore_core::{
            calculate_invoice_draft, compute_webhook_signature, resolve_billing_period,
        };
        use telcore_db::billing::BillingRepo;

        let wh_secret = SecretString::new("whsec_live_test_secret_999").expect("wh secret");

        let branch_id: Uuid = sqlx::query_scalar(
            "INSERT INTO branches (code, name) VALUES ('JKT-P', 'Jakarta Payment') RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .expect("branch");

        let pw_hash =
            hash_password(&SecretString::new("PaymentPass#2026").expect("pw")).expect("hash");

        let _finance = AuthRepo::create_user(
            &pool,
            CreateUserInput {
                username: "pay.finance".to_string(),
                email: "finance-pay@telcore.local".to_string(),
                password_hash: pw_hash.clone(),
                full_name: "Finance Billing".to_string(),
                role_slugs: vec!["finance_billing".to_string()],
                branch_ids: vec![branch_id],
                all_branches: true,
            },
        )
        .await
        .expect("finance");

        let _sales = AuthRepo::create_user(
            &pool,
            CreateUserInput {
                username: "pay.sales".to_string(),
                email: "sales-pay@telcore.local".to_string(),
                password_hash: pw_hash,
                full_name: "Sales CS".to_string(),
                role_slugs: vec!["sales_cs".to_string()],
                branch_ids: vec![branch_id],
                all_branches: false,
            },
        )
        .await
        .expect("sales");

        let state = AppState::with_default_limiter(
            Some(pool.clone()),
            None,
            test_metrics_handle(),
            Some(test_jwt_service()),
        )
        .with_payment_webhook_secret(wh_secret.clone());

        let login = |id: &str| {
            let st = state.clone();
            let body =
                serde_json::json!({"identifier": id, "password": "PaymentPass#2026"}).to_string();
            async move {
                let resp = build_router(st)
                    .oneshot(
                        Request::builder()
                            .method("POST")
                            .uri("/api/v1/auth/login")
                            .header(header::CONTENT_TYPE, "application/json")
                            .body(Body::from(body))
                            .expect("req"),
                    )
                    .await
                    .expect("resp");
                assert_eq!(resp.status(), StatusCode::OK);
                serde_json::from_slice::<TokenResponse>(
                    &resp.into_body().collect().await.expect("b").to_bytes(),
                )
                .expect("tokens")
            }
        };

        let finance_bearer = format!("Bearer {}", login("pay.finance").await.access_token);
        let sales_bearer = format!("Bearer {}", login("pay.sales").await.access_token);

        let customer_id: Uuid = sqlx::query_scalar(
            r#"
            INSERT INTO customers (customer_code, customer_type, full_name, nik, email, phone, billing_address)
            VALUES ('CUST-WH-01', 'residential', 'Dewi Webhook', '3174011203900088', 'dewi@example.com', '081288889999', 'Jl. Webhook 1')
            RETURNING id
            "#,
        )
        .fetch_one(&pool)
        .await
        .expect("customer");

        let loc_id: Uuid = sqlx::query_scalar(
            r#"
            INSERT INTO customer_service_locations (customer_id, branch_id, site_label, installation_address)
            VALUES ($1, $2, 'Rumah Dewi', 'Jl. Webhook 1')
            RETURNING id
            "#,
        )
        .bind(customer_id)
        .bind(branch_id)
        .fetch_one(&pool)
        .await
        .expect("loc");

        let pkg_id: Uuid = sqlx::query_scalar(
            r#"
            INSERT INTO service_packages (code, name, download_mbps, upload_mbps, currency, otc_amount, mrc_amount, sla_tier, radius_profile)
            VALUES ('PKG-WH-50', 'Home 50Mbps', 50, 25, 'IDR', 0.0000, 250000.0000, 'bronze', 'prof-50m')
            RETURNING id
            "#,
        )
        .fetch_one(&pool)
        .await
        .expect("pkg");

        let sub1_id: Uuid = sqlx::query_scalar(
            r#"
            INSERT INTO subscriptions (
                subscription_code, customer_id, service_location_id, package_id,
                status, discount_amount, effective_date, billing_model, billing_cycle_type, billing_day
            )
            VALUES ('SUB-WH-01', $1, $2, $3, 'active', 0.0000, '2026-03-01T00:00:00Z', 'prepaid', 'calendar_first', 1)
            RETURNING id
            "#,
        )
        .bind(customer_id)
        .bind(loc_id)
        .bind(pkg_id)
        .fetch_one(&pool)
        .await
        .expect("sub1");

        let sub2_id: Uuid = sqlx::query_scalar(
            r#"
            INSERT INTO subscriptions (
                subscription_code, customer_id, service_location_id, package_id,
                status, discount_amount, effective_date, billing_model, billing_cycle_type, billing_day
            )
            VALUES ('SUB-WH-02', $1, $2, $3, 'active', 0.0000, '2026-03-01T00:00:00Z', 'prepaid', 'calendar_first', 1)
            RETURNING id
            "#,
        )
        .bind(customer_id)
        .bind(loc_id)
        .bind(pkg_id)
        .fetch_one(&pool)
        .await
        .expect("sub2");

        // Issue 2 invoices via BillingRepo
        let run_date = NaiveDate::from_ymd_opt(2026, 3, 1).expect("date");
        let chunk = BillingRepo::fetch_active_billable_chunk(&pool, None, 10)
            .await
            .expect("chunk");
        let drafts: Vec<_> = chunk
            .iter()
            .map(|item| {
                let period = resolve_billing_period(
                    item.billing_model,
                    item.billing_cycle_type,
                    item.activation_date,
                    run_date,
                )
                .expect("resolve")
                .expect("period");
                calculate_invoice_draft(item, period, run_date, 14).expect("draft")
            })
            .collect();
        let run = BillingRepo::create_billing_run(&pool, run_date, "trace-wh-seed")
            .await
            .expect("run");
        BillingRepo::insert_invoices_batch(&pool, run.id, &drafts, "trace-wh-seed", false)
            .await
            .expect("insert");

        let inv1_id = BillingRepo::list_invoices_for_subscription(&pool, sub1_id)
            .await
            .expect("inv1")[0]
            .id;
        let inv2_id = BillingRepo::list_invoices_for_subscription(&pool, sub2_id)
            .await
            .expect("inv2")[0]
            .id;

        // 1. Create Dynamic VA payment channel for inv1
        let ch_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/invoices/{inv1_id}/payment-channels"))
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::AUTHORIZATION, &finance_bearer)
                    .body(Body::from(
                        r#"{"channel":"va_dynamic","bank_code":"BCA","provider":"xendit"}"#,
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(ch_resp.status(), StatusCode::CREATED);

        // 2. Webhook with INVALID signature must be rejected (HTTP 401)
        let wh_body = serde_json::json!({
            "invoice_id": inv1_id,
            "channel": "va_dynamic",
            "amount": "250000.0000",
            "currency": "IDR",
            "idempotency_key": "wh-http-evt-001",
            "external_reference": "PG-TX-001"
        })
        .to_string();

        let bad_sig_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/webhooks/payments")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header("x-payment-signature", "0000badsignature")
                    .body(Body::from(wh_body.clone()))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(bad_sig_resp.status(), StatusCode::UNAUTHORIZED);

        // 3. Webhook with VALID HMAC-SHA256 signature settles invoice & emits invoice.paid
        let valid_sig = compute_webhook_signature(&wh_secret, wh_body.as_bytes());
        let ok_wh_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/webhooks/payments")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header("x-payment-signature", &valid_sig)
                    .body(Body::from(wh_body.clone()))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(ok_wh_resp.status(), StatusCode::OK);
        let wh_json: serde_json::Value = serde_json::from_slice(
            &ok_wh_resp
                .into_body()
                .collect()
                .await
                .expect("b")
                .to_bytes(),
        )
        .expect("json");
        assert_eq!(wh_json["duplicate"], false);
        assert_eq!(wh_json["invoice_status"], "paid");

        // 4. Duplicate webhook replay returns 200 with duplicate=true and zero double mutation
        let dup_wh_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/webhooks/payments")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header("x-payment-signature", &valid_sig)
                    .body(Body::from(wh_body))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(dup_wh_resp.status(), StatusCode::OK);
        let dup_json: serde_json::Value = serde_json::from_slice(
            &dup_wh_resp
                .into_body()
                .collect()
                .await
                .expect("b")
                .to_bytes(),
        )
        .expect("json");
        assert_eq!(dup_json["duplicate"], true);

        // 5. Manual bank transfer submission by sales_cs -> pending_verification
        let manual_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/invoices/{inv2_id}/manual-payments"))
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::AUTHORIZATION, &sales_bearer)
                    .body(Body::from(
                        serde_json::json!({
                            "amount": "250000.0000",
                            "currency": "IDR",
                            "bank_name": "BCA",
                            "external_reference": "TRF-MANUAL-001",
                            "proof_storage_key": "proofs/2026/03/trf-001.jpg",
                            "idempotency_key": "manual-pay-001"
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(manual_resp.status(), StatusCode::CREATED);
        let manual_json: serde_json::Value = serde_json::from_slice(
            &manual_resp
                .into_body()
                .collect()
                .await
                .expect("b")
                .to_bytes(),
        )
        .expect("json");
        let manual_pay_id = manual_json["id"].as_str().expect("id").to_string();
        assert_eq!(manual_json["status"], "pending_verification");

        // 6. sales_cs CANNOT verify manual payment -> 403 Forbidden
        let sales_verify = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/payments/{manual_pay_id}/verify"))
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::AUTHORIZATION, &sales_bearer)
                    .body(Body::from(
                        r#"{"approve":true,"notes":"trying to self-approve"}"#,
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(sales_verify.status(), StatusCode::FORBIDDEN);

        // 7. finance_billing verifies manual payment -> 200 OK & invoice becomes paid
        let fin_verify = build_router(state)
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/payments/{manual_pay_id}/verify"))
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::AUTHORIZATION, &finance_bearer)
                    .body(Body::from(
                        r#"{"approve":true,"notes":"verified mutation"}"#,
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(fin_verify.status(), StatusCode::OK);
        let verify_json: serde_json::Value = serde_json::from_slice(
            &fin_verify
                .into_body()
                .collect()
                .await
                .expect("b")
                .to_bytes(),
        )
        .expect("json");
        assert_eq!(verify_json["invoice_status"], "paid");
    }

    #[sqlx::test(migrations = "../../crates/db/migrations")]
    async fn adjustments_approval_threshold_tax_config_and_coretax_export_http(pool: PgPool) {
        use telcore_core::{
            calculate_invoice_draft, hash_password, resolve_billing_period, validate_coretax_xml,
            BillingCycleType, BillingModel,
        };
        use telcore_db::billing::BillingRepo;

        let jwt = test_jwt_service();
        let state = AppState::with_default_limiter(
            Some(pool.clone()),
            None,
            test_metrics_handle(),
            Some(jwt),
        );

        let branch_id: Uuid = sqlx::query_scalar(
            "INSERT INTO branches (code, name) VALUES ('CTX1', 'Coretax Branch') RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .expect("branch");

        let pw_hash = hash_password(&SecretString::new("TaxPass!2026").expect("pw")).expect("hash");

        AuthRepo::create_user(
            &pool,
            CreateUserInput {
                username: "fin_staff_tax".to_string(),
                email: "fin_staff_tax@telcore.id".to_string(),
                password_hash: pw_hash.clone(),
                full_name: "Finance Staff".to_string(),
                role_slugs: vec!["finance_billing".to_string()],
                branch_ids: vec![],
                all_branches: true,
            },
        )
        .await
        .expect("fin user");

        AuthRepo::create_user(
            &pool,
            CreateUserInput {
                username: "fin_mgr_tax".to_string(),
                email: "fin_mgr_tax@telcore.id".to_string(),
                password_hash: pw_hash,
                full_name: "Finance Manager".to_string(),
                role_slugs: vec!["finance_manager".to_string()],
                branch_ids: vec![],
                all_branches: true,
            },
        )
        .await
        .expect("mgr user");

        let login_as = |identifier: &str, st: AppState| {
            let ident = identifier.to_string();
            async move {
                let resp = build_router(st)
                    .oneshot(
                        Request::builder()
                            .method("POST")
                            .uri("/api/v1/auth/login")
                            .header(header::CONTENT_TYPE, "application/json")
                            .body(Body::from(
                                serde_json::json!({
                                    "identifier": ident,
                                    "password": "TaxPass!2026"
                                })
                                .to_string(),
                            ))
                            .expect("req"),
                    )
                    .await
                    .expect("resp");
                assert_eq!(resp.status(), StatusCode::OK);
                let body = resp.into_body().collect().await.expect("b").to_bytes();
                let tok: TokenResponse = serde_json::from_slice(&body).expect("tok");
                format!("Bearer {}", tok.access_token)
            }
        };

        let staff_bearer = login_as("fin_staff_tax", state.clone()).await;
        let mgr_bearer = login_as("fin_mgr_tax", state.clone()).await;

        let c_npwp: Uuid = sqlx::query_scalar(
            "INSERT INTO customers (customer_code, customer_type, full_name, npwp, email, phone, billing_address) VALUES ('C-CTX-1', 'corporate', 'PT Net Korporat', '0123456789012345', 'c1@ex.com', '081211110001', 'Jl. A') RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .expect("c1");
        let c_ret: Uuid = sqlx::query_scalar(
            "INSERT INTO customers (customer_code, customer_type, full_name, nik, email, phone, billing_address) VALUES ('C-CTX-2', 'residential', 'Budi Non NPWP', '3174011203900077', 'c2@ex.com', '081211110002', 'Jl. B') RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .expect("c2");

        let l1: Uuid = sqlx::query_scalar(
            "INSERT INTO customer_service_locations (customer_id, branch_id, site_label, installation_address) VALUES ($1, $2, 'S1', 'Jl. A') RETURNING id",
        )
        .bind(c_npwp)
        .bind(branch_id)
        .fetch_one(&pool)
        .await
        .expect("l1");
        let l2: Uuid = sqlx::query_scalar(
            "INSERT INTO customer_service_locations (customer_id, branch_id, site_label, installation_address) VALUES ($1, $2, 'S2', 'Jl. B') RETURNING id",
        )
        .bind(c_ret)
        .bind(branch_id)
        .fetch_one(&pool)
        .await
        .expect("l2");

        let pkg_id: Uuid = sqlx::query_scalar(
            "INSERT INTO service_packages (code, name, download_mbps, upload_mbps, currency, otc_amount, mrc_amount, sla_tier, radius_profile) VALUES ('PKG-CTX-1', 'Fiber Biz', 500, 500, 'IDR', 0.0000, 1200000.0000, 'gold', 'p500') RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .expect("pkg");

        let sub1: Uuid = sqlx::query_scalar(
            "INSERT INTO subscriptions (subscription_code, customer_id, service_location_id, package_id, status, discount_amount, effective_date, billing_model, billing_cycle_type, billing_day) VALUES ('SUB-CTX-1', $1, $2, $3, 'active', 0.0000, '2026-03-01T00:00:00Z', 'prepaid', 'calendar_first', 1) RETURNING id",
        )
        .bind(c_npwp)
        .bind(l1)
        .bind(pkg_id)
        .fetch_one(&pool)
        .await
        .expect("sub1");
        let sub2: Uuid = sqlx::query_scalar(
            "INSERT INTO subscriptions (subscription_code, customer_id, service_location_id, package_id, status, discount_amount, effective_date, billing_model, billing_cycle_type, billing_day) VALUES ('SUB-CTX-2', $1, $2, $3, 'active', 0.0000, '2026-03-01T00:00:00Z', 'prepaid', 'calendar_first', 1) RETURNING id",
        )
        .bind(c_ret)
        .bind(l2)
        .bind(pkg_id)
        .fetch_one(&pool)
        .await
        .expect("sub2");

        let run_date = chrono::NaiveDate::from_ymd_opt(2026, 3, 1).expect("mar");
        let chunk = BillingRepo::fetch_active_billable_chunk(&pool, None, 10)
            .await
            .expect("chunk");
        let drafts: Vec<_> = chunk
            .iter()
            .map(|item| {
                let period = resolve_billing_period(
                    BillingModel::Prepaid,
                    BillingCycleType::CalendarFirst,
                    item.activation_date,
                    run_date,
                )
                .expect("res")
                .expect("per");
                calculate_invoice_draft(item, period, run_date, 14).expect("draft")
            })
            .collect();
        let run = BillingRepo::create_billing_run(&pool, run_date, "trace-ctx-seed")
            .await
            .expect("run");
        BillingRepo::insert_invoices_batch(&pool, run.id, &drafts, "trace-ctx-seed", false)
            .await
            .expect("insert");

        let inv1_id = BillingRepo::list_invoices_for_subscription(&pool, sub1)
            .await
            .expect("i1")[0]
            .id;
        let _inv2_id = BillingRepo::list_invoices_for_subscription(&pool, sub2)
            .await
            .expect("i2")[0]
            .id;

        // 1. Finance staff issues Credit Note > 500,000 threshold -> 201 CREATED with status=pending_approval
        let cn_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/invoices/{inv1_id}/adjustments"))
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::AUTHORIZATION, &staff_bearer)
                    .body(Body::from(
                        serde_json::json!({
                            "adjustment_type": "credit_note",
                            "amount": "600000.0000",
                            "reason": "Koreksi kontrak enterprise",
                            "idempotency_key": "http-cn-high-001"
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(cn_resp.status(), StatusCode::CREATED);
        let cn_json: serde_json::Value =
            serde_json::from_slice(&cn_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("json");
        assert_eq!(cn_json["status"], "pending_approval");
        let cn_id = cn_json["id"].as_str().expect("id").to_string();

        // 2. Finance staff CANNOT approve high-value Credit Note -> 403 Forbidden
        let staff_approve = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/adjustments/{cn_id}/decision"))
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::AUTHORIZATION, &staff_bearer)
                    .body(Body::from(r#"{"approve":true,"notes":"self approve"}"#))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(staff_approve.status(), StatusCode::FORBIDDEN);

        // 3. Finance manager approves Credit Note -> 200 OK, status=approved
        let mgr_approve = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/adjustments/{cn_id}/decision"))
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::AUTHORIZATION, &mgr_bearer)
                    .body(Body::from(
                        r#"{"approve":true,"notes":"approved by manager"}"#,
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(mgr_approve.status(), StatusCode::OK);
        let mgr_json: serde_json::Value = serde_json::from_slice(
            &mgr_approve
                .into_body()
                .collect()
                .await
                .expect("b")
                .to_bytes(),
        )
        .expect("json");
        assert_eq!(mgr_json["status"], "approved");

        // 4. Receivable summary shows original_total immutable (1,200,000) & net_receivable = 600,000
        let rec_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/invoices/{inv1_id}/receivable"))
                    .header(header::AUTHORIZATION, &staff_bearer)
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(rec_resp.status(), StatusCode::OK);
        let rec_json: serde_json::Value =
            serde_json::from_slice(&rec_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("json");
        assert_eq!(rec_json["original_total"], "1200000.0000");
        assert_eq!(rec_json["net_receivable"], "600000.0000");

        // 5. Export Coretax / e-Faktur for 2026-03 and validate XML schema + 100% VAT reconciliation
        let exp_resp = build_router(state)
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/tax/coretax-export?period=2026-03")
                    .header(header::AUTHORIZATION, &staff_bearer)
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(exp_resp.status(), StatusCode::OK);
        let exp_json: serde_json::Value =
            serde_json::from_slice(&exp_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("json");
        assert_eq!(exp_json["npwp_entry_count"], 1);
        assert_eq!(exp_json["non_npwp_entry_count"], 1);
        assert_eq!(exp_json["grand_dpp_total"], "1650000.0000");
        assert_eq!(exp_json["grand_vat_total"], "198000.0000");
        let xml = exp_json["xml_payload"].as_str().expect("xml");
        validate_coretax_xml(
            xml,
            Decimal::from_str_exact("1650000.0000").expect("dpp"),
            Decimal::from_str_exact("198000.0000").expect("vat"),
        )
        .expect("valid coretax xml");
    }

    #[sqlx::test(migrations = "../../crates/db/migrations")]
    async fn accounting_journals_reconciliation_ar_aging_and_csv_xlsx_export_http(pool: PgPool) {
        use telcore_core::{
            build_invoice_issued_journal, calculate_invoice_draft, hash_password,
            resolve_billing_period, BillingCycleType, BillingModel,
        };
        use telcore_db::accounting::AccountingRepo;
        use telcore_db::billing::BillingRepo;

        let jwt = test_jwt_service();
        let state = AppState::with_default_limiter(
            Some(pool.clone()),
            None,
            test_metrics_handle(),
            Some(jwt),
        );

        let pw_hash = hash_password(&SecretString::new("AccPass!2026").expect("pw")).expect("hash");
        AuthRepo::create_user(
            &pool,
            CreateUserInput {
                username: "acc_auditor".to_string(),
                email: "acc_auditor@telcore.id".to_string(),
                password_hash: pw_hash,
                full_name: "Accounting Auditor".to_string(),
                role_slugs: vec!["finance_billing".to_string()],
                branch_ids: vec![],
                all_branches: true,
            },
        )
        .await
        .expect("user");

        let login_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/auth/login")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        r#"{"identifier":"acc_auditor","password":"AccPass!2026"}"#,
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(login_resp.status(), StatusCode::OK);
        let tok: TokenResponse = serde_json::from_slice(
            &login_resp
                .into_body()
                .collect()
                .await
                .expect("b")
                .to_bytes(),
        )
        .expect("tok");
        let bearer = format!("Bearer {}", tok.access_token);

        let branch_id: Uuid = sqlx::query_scalar(
            "INSERT INTO branches (code, name) VALUES ('AHP1', 'Jakarta HTTP Acc') RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .expect("branch");
        let cust_id: Uuid = sqlx::query_scalar(
            "INSERT INTO customers (customer_code, customer_type, full_name, npwp, email, phone, billing_address) VALUES ('C-AHP-1', 'corporate', 'PT HTTP Acc', '0123456789012345', 'ahp@ex.com', '081233330001', 'Jl. H') RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .expect("cust");
        let loc_id: Uuid = sqlx::query_scalar(
            "INSERT INTO customer_service_locations (customer_id, branch_id, site_label, installation_address) VALUES ($1, $2, 'HQ', 'Jl. H') RETURNING id",
        )
        .bind(cust_id)
        .bind(branch_id)
        .fetch_one(&pool)
        .await
        .expect("loc");
        let pkg_id: Uuid = sqlx::query_scalar(
            "INSERT INTO service_packages (code, name, download_mbps, upload_mbps, currency, otc_amount, mrc_amount, sla_tier, radius_profile) VALUES ('PKG-AHP-1', 'Dedicated 200M', 200, 200, 'IDR', 0.0000, 500000.0000, 'gold', 'p200') RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .expect("pkg");
        let sub_id: Uuid = sqlx::query_scalar(
            "INSERT INTO subscriptions (subscription_code, customer_id, service_location_id, package_id, status, discount_amount, effective_date, billing_model, billing_cycle_type, billing_day) VALUES ('SUB-AHP-1', $1, $2, $3, 'active', 0.0000, '2026-03-01T00:00:00Z', 'prepaid', 'calendar_first', 1) RETURNING id",
        )
        .bind(cust_id)
        .bind(loc_id)
        .bind(pkg_id)
        .fetch_one(&pool)
        .await
        .expect("sub");

        let run_date = chrono::NaiveDate::from_ymd_opt(2026, 3, 1).expect("mar");
        let chunk = BillingRepo::fetch_active_billable_chunk(&pool, None, 10)
            .await
            .expect("chunk");
        let period = resolve_billing_period(
            BillingModel::Prepaid,
            BillingCycleType::CalendarFirst,
            chunk[0].activation_date,
            run_date,
        )
        .expect("r")
        .expect("p");
        let draft = calculate_invoice_draft(&chunk[0], period, run_date, 14).expect("d");
        let run = BillingRepo::create_billing_run(&pool, run_date, "trace-ahp")
            .await
            .expect("run");
        BillingRepo::insert_invoices_batch(&pool, run.id, &[draft], "trace-ahp", false)
            .await
            .expect("ins");
        let inv = &BillingRepo::list_invoices_for_subscription(&pool, sub_id)
            .await
            .expect("list")[0];

        let je = build_invoice_issued_journal(
            inv.id,
            &inv.invoice_number,
            cust_id,
            Some(branch_id),
            inv.issue_date,
            BillingModel::Prepaid,
            inv.total_amount,
            Decimal::ZERO,
            &inv.currency,
        )
        .expect("je");
        AccountingRepo::post_journal_entry(&pool, &je)
            .await
            .expect("post");

        // 1. AR Reconciliation endpoint returns 0.0000 discrepancy
        let rec_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/accounting/reconciliation")
                    .header(header::AUTHORIZATION, &bearer)
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(rec_resp.status(), StatusCode::OK);
        let rec_json: serde_json::Value =
            serde_json::from_slice(&rec_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("json");
        assert_eq!(rec_json["discrepancy"], "0.0000");

        // 2. AR Aging endpoint with segment & branch filter
        let aging_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!(
                        "/api/v1/accounting/ar-aging?as_of=2026-04-20&segment=corporate&branch_id={branch_id}"
                    ))
                    .header(header::AUTHORIZATION, &bearer)
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(aging_resp.status(), StatusCode::OK);
        let aging_json: serde_json::Value = serde_json::from_slice(
            &aging_resp
                .into_body()
                .collect()
                .await
                .expect("b")
                .to_bytes(),
        )
        .expect("json");
        assert_eq!(aging_json["bucket_31_60_total"], "500000.0000");

        // 3. CSV export
        let csv_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/accounting/export?format=csv")
                    .header(header::AUTHORIZATION, &bearer)
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(csv_resp.status(), StatusCode::OK);
        let csv_bytes = csv_resp.into_body().collect().await.expect("b").to_bytes();
        let csv_str = String::from_utf8(csv_bytes.to_vec()).expect("utf8");
        assert!(csv_str.contains("account_code,account_name"));
        assert!(csv_str.contains("1120,Piutang Usaha (AR)"));

        // 4. XLSX export
        let xlsx_resp = build_router(state)
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/accounting/export?format=xlsx")
                    .header(header::AUTHORIZATION, &bearer)
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(xlsx_resp.status(), StatusCode::OK);
        let xlsx_bytes = xlsx_resp.into_body().collect().await.expect("b").to_bytes();
        assert!(xlsx_bytes.starts_with(b"PK"));
    }

    #[sqlx::test(migrations = "../../crates/db/migrations")]
    async fn phase1_frontend_support_endpoints_enforce_rbac_and_return_profile_invoices_journals(
        pool: PgPool,
    ) {
        use telcore_core::hash_password;

        let jwt = test_jwt_service();
        let state = AppState::with_default_limiter(
            Some(pool.clone()),
            None,
            test_metrics_handle(),
            Some(jwt),
        );

        let admin_hash =
            hash_password(&SecretString::new("UiAdminPass!2026").expect("pw")).expect("hash");
        AuthRepo::create_user(
            &pool,
            CreateUserInput {
                username: "ui_admin".to_string(),
                email: "ui_admin@telcore.local".to_string(),
                password_hash: admin_hash,
                full_name: "UI Admin".to_string(),
                role_slugs: vec!["super_admin".to_string()],
                branch_ids: vec![],
                all_branches: true,
            },
        )
        .await
        .expect("admin user");

        let auditor_hash =
            hash_password(&SecretString::new("UiAuditPass!2026").expect("pw")).expect("hash");
        AuthRepo::create_user(
            &pool,
            CreateUserInput {
                username: "ui_auditor".to_string(),
                email: "ui_auditor@telcore.local".to_string(),
                password_hash: auditor_hash,
                full_name: "UI Auditor".to_string(),
                role_slugs: vec!["auditor".to_string()],
                branch_ids: vec![],
                all_branches: true,
            },
        )
        .await
        .expect("auditor user");

        let login_token = |identifier: &'static str, password: &'static str| {
            let st = state.clone();
            async move {
                let resp = build_router(st)
                    .oneshot(
                        Request::builder()
                            .method("POST")
                            .uri("/api/v1/auth/login")
                            .header(header::CONTENT_TYPE, "application/json")
                            .body(Body::from(format!(
                                r#"{{"identifier":"{identifier}","password":"{password}"}}"#
                            )))
                            .expect("req"),
                    )
                    .await
                    .expect("resp");
                assert_eq!(resp.status(), StatusCode::OK);
                let tok: TokenResponse = serde_json::from_slice(
                    &resp.into_body().collect().await.expect("b").to_bytes(),
                )
                .expect("tok");
                format!("Bearer {}", tok.access_token)
            }
        };

        let admin_bearer = login_token("ui_admin", "UiAdminPass!2026").await;
        let auditor_bearer = login_token("ui_auditor", "UiAuditPass!2026").await;

        // 1. /api/v1/auth/me returns profile & roles
        let me_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/auth/me")
                    .header(header::AUTHORIZATION, &auditor_bearer)
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(me_resp.status(), StatusCode::OK);
        let me_json: serde_json::Value =
            serde_json::from_slice(&me_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("json");
        assert_eq!(me_json["username"], "ui_auditor");
        assert!(me_json["roles"]
            .as_array()
            .expect("roles")
            .iter()
            .any(|r| r == "auditor"));

        // 2. Auditor is forbidden from triggering POST /api/v1/billing/runs
        let forbid_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/billing/runs")
                    .header(header::AUTHORIZATION, &auditor_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"run_date":"2026-03-01"}"#))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(forbid_resp.status(), StatusCode::FORBIDDEN);

        // 3. Admin can run billing, and Auditor can read invoices and journals
        let run_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/billing/runs")
                    .header(header::AUTHORIZATION, &admin_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"run_date":"2026-03-01"}"#))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(run_resp.status(), StatusCode::CREATED);

        let inv_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/invoices?limit=10")
                    .header(header::AUTHORIZATION, &auditor_bearer)
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(inv_resp.status(), StatusCode::OK);

        let je_resp = build_router(state)
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/accounting/journals")
                    .header(header::AUTHORIZATION, &auditor_bearer)
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(je_resp.status(), StatusCode::OK);
    }

    #[sqlx::test(migrations = "../../crates/db/migrations")]
    async fn oss_topology_and_ipam_http_api_conflict_and_rbac(pool: PgPool) {
        use telcore_core::hash_password;

        let jwt = test_jwt_service();
        let state = AppState::with_default_limiter(
            Some(pool.clone()),
            None,
            test_metrics_handle(),
            Some(jwt),
        );

        let noc_hash =
            hash_password(&SecretString::new("NocPass!2026").expect("pw")).expect("hash");
        AuthRepo::create_user(
            &pool,
            CreateUserInput {
                username: "noc_http".to_string(),
                email: "noc_http@telcore.local".to_string(),
                password_hash: noc_hash,
                full_name: "NOC Engineer".to_string(),
                role_slugs: vec!["noc_engineer".to_string()],
                branch_ids: vec![],
                all_branches: true,
            },
        )
        .await
        .expect("noc user");

        let aud_hash =
            hash_password(&SecretString::new("AudPass!2026").expect("pw")).expect("hash");
        AuthRepo::create_user(
            &pool,
            CreateUserInput {
                username: "aud_net_http".to_string(),
                email: "aud_net_http@telcore.local".to_string(),
                password_hash: aud_hash,
                full_name: "Auditor Net".to_string(),
                role_slugs: vec!["auditor".to_string()],
                branch_ids: vec![],
                all_branches: true,
            },
        )
        .await
        .expect("auditor user");

        let login = |identifier: &'static str, password: &'static str| {
            let st = state.clone();
            async move {
                let resp = build_router(st)
                    .oneshot(
                        Request::builder()
                            .method("POST")
                            .uri("/api/v1/auth/login")
                            .header(header::CONTENT_TYPE, "application/json")
                            .body(Body::from(format!(
                                r#"{{"identifier":"{identifier}","password":"{password}"}}"#
                            )))
                            .expect("req"),
                    )
                    .await
                    .expect("resp");
                assert_eq!(resp.status(), StatusCode::OK);
                let tok: TokenResponse = serde_json::from_slice(
                    &resp.into_body().collect().await.expect("b").to_bytes(),
                )
                .expect("tok");
                format!("Bearer {}", tok.access_token)
            }
        };

        let noc_bearer = login("noc_http", "NocPass!2026").await;
        let aud_bearer = login("aud_net_http", "AudPass!2026").await;

        // Seed branch + 2 subscriptions
        let branch_id: Uuid = sqlx::query_scalar!(
            r#"INSERT INTO branches (code, name) VALUES ('NET-JKT', 'Jakarta Network') RETURNING id"#
        )
        .fetch_one(&pool)
        .await
        .expect("branch");

        let pkg_id: Uuid = sqlx::query_scalar!(
            r#"INSERT INTO service_packages (code, name, download_mbps, upload_mbps, currency, otc_amount, mrc_amount, sla_tier, radius_profile)
               VALUES ('NET-PKG', 'Fiber 50', 50, 50, 'IDR', 100000, 250000, 'gold', '50m') RETURNING id"#
        )
        .fetch_one(&pool)
        .await
        .expect("pkg");

        let mut subs = Vec::new();
        for i in 1..=2 {
            let cid: Uuid = sqlx::query_scalar!(
                r#"INSERT INTO customers (customer_code, customer_type, full_name, phone, billing_address)
                   VALUES ($1, 'residential', $2, $3, 'Jakarta') RETURNING id"#,
                format!("NET-C{i}"),
                format!("Cust {i}"),
                format!("081111111{i}")
            )
            .fetch_one(&pool)
            .await
            .expect("cust");
            let lid: Uuid = sqlx::query_scalar!(
                r#"INSERT INTO customer_service_locations (customer_id, branch_id, site_label, installation_address)
                   VALUES ($1, $2, 'Home', 'Jakarta') RETURNING id"#,
                cid,
                branch_id
            )
            .fetch_one(&pool)
            .await
            .expect("loc");
            let sid: Uuid = sqlx::query_scalar!(
                r#"INSERT INTO subscriptions (subscription_code, customer_id, service_location_id, package_id, status)
                   VALUES ($1, $2, $3, $4, 'active') RETURNING id"#,
                format!("NET-S{i}"),
                cid,
                lid,
                pkg_id
            )
            .fetch_one(&pool)
            .await
            .expect("sub");
            subs.push(sid);
        }

        // 1. NOC creates POP -> OLT -> ODC -> ODP
        let pop_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/network/pops")
                    .header(header::AUTHORIZATION, &noc_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(format!(
                        r#"{{"branch_id":"{branch_id}","code":"POP-JKT-01","name":"POP Cyber","latitude":"-6.240000","longitude":"106.820000"}}"#
                    )))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(pop_resp.status(), StatusCode::CREATED);
        let pop: serde_json::Value =
            serde_json::from_slice(&pop_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("pop json");
        let pop_id = pop["id"].as_str().expect("pop id");

        let odc_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/network/odcs")
                    .header(header::AUTHORIZATION, &noc_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(format!(
                        r#"{{"pop_id":"{pop_id}","code":"ODC-01","name":"ODC Cyber","splitter_ratio":"1:4","port_capacity":4}}"#
                    )))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(odc_resp.status(), StatusCode::CREATED);
        let odc: serde_json::Value =
            serde_json::from_slice(&odc_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("odc json");
        let odc_id = odc["id"].as_str().expect("odc id");

        let odp_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/network/odps")
                    .header(header::AUTHORIZATION, &noc_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(format!(
                        r#"{{"odc_id":"{odc_id}","code":"ODP-01","name":"ODP Melati","splitter_ratio":"1:8","port_capacity":8}}"#
                    )))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(odp_resp.status(), StatusCode::CREATED);
        let odp: serde_json::Value =
            serde_json::from_slice(&odp_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("odp json");
        let odp_id = odp["id"].as_str().expect("odp id");

        // Assign ODP port 1 to sub1 -> 201, duplicate port 1 to sub2 -> 409 Conflict
        let assign1 = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/network/odp-assignments")
                    .header(header::AUTHORIZATION, &noc_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(format!(
                        r#"{{"subscription_id":"{}","odp_id":"{odp_id}","port_number":1}}"#,
                        subs[0]
                    )))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(assign1.status(), StatusCode::CREATED);

        let assign2 = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/network/odp-assignments")
                    .header(header::AUTHORIZATION, &noc_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(format!(
                        r#"{{"subscription_id":"{}","odp_id":"{odp_id}","port_number":1}}"#,
                        subs[1]
                    )))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(assign2.status(), StatusCode::CONFLICT);

        // 2. IPAM prefix & overlapping static IPv4 -> 409 Conflict
        let pfx_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/ipam/prefixes")
                    .header(header::AUTHORIZATION, &noc_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(format!(
                        r#"{{"branch_id":"{branch_id}","pop_id":"{pop_id}","name":"Static Pool","prefix":"103.10.20.0/24","purpose":"static_ipv4","pool_name":"POOL-JKT","gateway":"103.10.20.1"}}"#
                    )))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(pfx_resp.status(), StatusCode::CREATED);
        let pfx: serde_json::Value =
            serde_json::from_slice(&pfx_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("pfx json");
        let pfx_id = pfx["id"].as_str().expect("pfx id");

        let alloc1 = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/ipam/allocations")
                    .header(header::AUTHORIZATION, &noc_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(format!(
                        r#"{{"prefix_id":"{pfx_id}","subscription_id":"{}","allocated_cidr":"103.10.20.55/32","allocation_kind":"static_ipv4"}}"#,
                        subs[0]
                    )))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(alloc1.status(), StatusCode::CREATED);

        let alloc2 = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/ipam/allocations")
                    .header(header::AUTHORIZATION, &noc_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(format!(
                        r#"{{"prefix_id":"{pfx_id}","subscription_id":"{}","allocated_cidr":"103.10.20.55/32","allocation_kind":"static_ipv4"}}"#,
                        subs[1]
                    )))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(alloc2.status(), StatusCode::CONFLICT);

        // 3. Auditor is strictly read-only: GET 200, POST 403
        let aud_get = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/ipam/prefixes")
                    .header(header::AUTHORIZATION, &aud_bearer)
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(aud_get.status(), StatusCode::OK);

        let aud_post = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/network/pops")
                    .header(header::AUTHORIZATION, &aud_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(format!(
                        r#"{{"branch_id":"{branch_id}","code":"POP-DENIED","name":"Denied"}}"#
                    )))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(aud_post.status(), StatusCode::FORBIDDEN);
    }

    #[sqlx::test(migrations = "../../crates/db/migrations")]
    async fn freeradius_http_sync_radacct_sessions_and_auditor_rbac(pool: PgPool) {
        use sqlx::postgres::PgPoolOptions;
        use telcore_core::hash_password;
        use telcore_db::radius::{
            record_radacct_session, run_radius_migrations, verify_pppoe_auth_against_radius_db,
            RecordRadacctInput,
        };

        let base_url = std::env::var("DATABASE_URL")
            .unwrap_or_else(|_| "postgres://telcore:telcore@127.0.0.1:5432/telcore".to_string());
        let (prefix, _) = base_url.rsplit_once('/').expect("DATABASE_URL");
        let admin_pool = PgPoolOptions::new()
            .max_connections(2)
            .connect(&format!("{prefix}/postgres"))
            .await
            .expect("admin");
        let radius_db = format!("api_rad_{}", Uuid::new_v4().simple());
        sqlx::query(&format!("CREATE DATABASE {radius_db}"))
            .execute(&admin_pool)
            .await
            .expect("create radius db");
        let radius_pool = PgPoolOptions::new()
            .max_connections(5)
            .connect(&format!("{prefix}/{radius_db}"))
            .await
            .expect("connect radius db");
        run_radius_migrations(&radius_pool)
            .await
            .expect("radius migrations");

        let jwt = test_jwt_service();
        let state = AppState::with_default_limiter(
            Some(pool.clone()),
            None,
            test_metrics_handle(),
            Some(jwt),
        )
        .with_radius_db(RadiusPools::from_single_pool(radius_pool.clone()));

        let noc_hash = hash_password(&SecretString::new("RadNoc!2026").expect("pw")).expect("hash");
        AuthRepo::create_user(
            &pool,
            CreateUserInput {
                username: "rad_noc".to_string(),
                email: "rad_noc@telcore.local".to_string(),
                password_hash: noc_hash,
                full_name: "RADIUS NOC".to_string(),
                role_slugs: vec!["noc_engineer".to_string()],
                branch_ids: vec![],
                all_branches: true,
            },
        )
        .await
        .expect("noc");

        let aud_hash = hash_password(&SecretString::new("RadAud!2026").expect("pw")).expect("hash");
        AuthRepo::create_user(
            &pool,
            CreateUserInput {
                username: "rad_auditor".to_string(),
                email: "rad_auditor@telcore.local".to_string(),
                password_hash: aud_hash,
                full_name: "RADIUS Auditor".to_string(),
                role_slugs: vec!["auditor".to_string()],
                branch_ids: vec![],
                all_branches: true,
            },
        )
        .await
        .expect("auditor");

        let login = |identifier: &'static str, password: &'static str| {
            let st = state.clone();
            async move {
                let resp = build_router(st)
                    .oneshot(
                        Request::builder()
                            .method("POST")
                            .uri("/api/v1/auth/login")
                            .header(header::CONTENT_TYPE, "application/json")
                            .body(Body::from(format!(
                                r#"{{"identifier":"{identifier}","password":"{password}"}}"#
                            )))
                            .expect("req"),
                    )
                    .await
                    .expect("resp");
                assert_eq!(resp.status(), StatusCode::OK);
                let tok: TokenResponse = serde_json::from_slice(
                    &resp.into_body().collect().await.expect("b").to_bytes(),
                )
                .expect("tok");
                format!("Bearer {}", tok.access_token)
            }
        };

        let noc_bearer = login("rad_noc", "RadNoc!2026").await;
        let aud_bearer = login("rad_auditor", "RadAud!2026").await;

        let branch_id: Uuid = sqlx::query_scalar!(
            "INSERT INTO branches (code, name) VALUES ('RAD-JKT', 'Jakarta') RETURNING id"
        )
        .fetch_one(&pool)
        .await
        .expect("branch");
        let pkg_id: Uuid = sqlx::query_scalar!(
            "INSERT INTO service_packages (code, name, download_mbps, upload_mbps, currency, otc_amount, mrc_amount, sla_tier, radius_profile)
             VALUES ('RAD-100', 'Fiber 100', 100, 50, 'IDR', 100000, 350000, 'gold', 'prof-100m') RETURNING id"
        )
        .fetch_one(&pool)
        .await
        .expect("pkg");
        let cust_id: Uuid = sqlx::query_scalar!(
            "INSERT INTO customers (customer_code, customer_type, full_name, phone, billing_address)
             VALUES ('RAD-C1', 'residential', 'AAA HTTP', '08129999000', 'Jakarta') RETURNING id"
        )
        .fetch_one(&pool)
        .await
        .expect("cust");
        let loc_id: Uuid = sqlx::query_scalar!(
            "INSERT INTO customer_service_locations (customer_id, branch_id, site_label, installation_address)
             VALUES ($1, $2, 'Home', 'Jakarta') RETURNING id",
            cust_id,
            branch_id
        )
        .fetch_one(&pool)
        .await
        .expect("loc");
        let sub_id: Uuid = sqlx::query_scalar!(
            "INSERT INTO subscriptions (subscription_code, customer_id, service_location_id, package_id, status)
             VALUES ('RAD-S1', $1, $2, $3, 'active') RETURNING id",
            cust_id,
            loc_id,
            pkg_id
        )
        .fetch_one(&pool)
        .await
        .expect("sub");

        // 1. NOC registers & syncs PPPoE account to isolated FreeRADIUS DB
        let create_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/radius/accounts")
                    .header(header::AUTHORIZATION, &noc_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(format!(
                        r#"{{"subscription_id":"{sub_id}","username":"http.pppoe@telcore.id","access_method":"pppoe","password_plaintext":"HttpPpp0e!"}}"#
                    )))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(create_resp.status(), StatusCode::CREATED);

        // Verify FreeRADIUS DB directly
        let auth = verify_pppoe_auth_against_radius_db(
            &radius_pool,
            "http.pppoe@telcore.id",
            "HttpPpp0e!",
        )
        .await
        .expect("auth");
        assert!(auth.accepted);

        // Record active session in isolated radacct and read via HTTP API
        record_radacct_session(
            &radius_pool,
            RecordRadacctInput {
                acctsessionid: "http-sess-1".into(),
                acctuniqueid: "http-uniq-1".into(),
                username: "http.pppoe@telcore.id".into(),
                nasipaddress: "10.1.0.1".into(),
                nasportid: Some("vlan200".into()),
                acctsessiontime: 900,
                acctinputoctets: 1_000_000,
                acctoutputoctets: 4_000_000,
                framedipaddress: Some("100.64.0.10".into()),
                framedipv6prefix: None,
                callingstationid: None,
                is_stopped: false,
            },
        )
        .await
        .expect("radacct");

        // 2. Auditor can read sessions & usage (200 OK) but cannot mutate (403 Forbidden)
        let sess_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/radius/sessions?username=http.pppoe@telcore.id")
                    .header(header::AUTHORIZATION, &aud_bearer)
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(sess_resp.status(), StatusCode::OK);
        let sessions: Vec<serde_json::Value> =
            serde_json::from_slice(&sess_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("sessions json");
        assert_eq!(sessions.len(), 1);

        let usage_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/radius/usage/http.pppoe@telcore.id")
                    .header(header::AUTHORIZATION, &aud_bearer)
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(usage_resp.status(), StatusCode::OK);
        let usage: serde_json::Value = serde_json::from_slice(
            &usage_resp
                .into_body()
                .collect()
                .await
                .expect("b")
                .to_bytes(),
        )
        .expect("usage json");
        assert_eq!(usage["total_bytes"], 5_000_000);

        let aud_post = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/radius/accounts")
                    .header(header::AUTHORIZATION, &aud_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(format!(
                        r#"{{"subscription_id":"{sub_id}","username":"denied","access_method":"pppoe"}}"#
                    )))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(aud_post.status(), StatusCode::FORBIDDEN);

        radius_pool.close().await;
        let _ = sqlx::query(&format!("DROP DATABASE IF EXISTS {radius_db} WITH (FORCE)"))
            .execute(&admin_pool)
            .await;
        admin_pool.close().await;
    }

    #[sqlx::test(migrations = "../../crates/db/migrations")]
    async fn provisioning_queue_http_manual_retry_and_auditor_rbac(pool: PgPool) {
        use telcore_core::hash_password;
        use telcore_db::provisioning::{
            claim_due_provisioning_jobs, mark_provisioning_job_failure,
        };

        let jwt = test_jwt_service();
        let state = AppState::with_default_limiter(
            Some(pool.clone()),
            None,
            test_metrics_handle(),
            Some(jwt),
        );

        let noc_hash =
            hash_password(&SecretString::new("ProvNoc!2026").expect("pw")).expect("hash");
        AuthRepo::create_user(
            &pool,
            CreateUserInput {
                username: "prov_noc".to_string(),
                email: "prov_noc@telcore.local".to_string(),
                password_hash: noc_hash,
                full_name: "Provisioning NOC".to_string(),
                role_slugs: vec!["noc_engineer".to_string()],
                branch_ids: vec![],
                all_branches: true,
            },
        )
        .await
        .expect("noc");

        let aud_hash =
            hash_password(&SecretString::new("ProvAud!2026").expect("pw")).expect("hash");
        AuthRepo::create_user(
            &pool,
            CreateUserInput {
                username: "prov_aud".to_string(),
                email: "prov_aud@telcore.local".to_string(),
                password_hash: aud_hash,
                full_name: "Provisioning Auditor".to_string(),
                role_slugs: vec!["auditor".to_string()],
                branch_ids: vec![],
                all_branches: true,
            },
        )
        .await
        .expect("aud");

        let login = |identifier: &'static str, password: &'static str| {
            let st = state.clone();
            async move {
                let resp = build_router(st)
                    .oneshot(
                        Request::builder()
                            .method("POST")
                            .uri("/api/v1/auth/login")
                            .header(header::CONTENT_TYPE, "application/json")
                            .body(Body::from(format!(
                                r#"{{"identifier":"{identifier}","password":"{password}"}}"#
                            )))
                            .expect("req"),
                    )
                    .await
                    .expect("resp");
                assert_eq!(resp.status(), StatusCode::OK);
                let tok: TokenResponse = serde_json::from_slice(
                    &resp.into_body().collect().await.expect("b").to_bytes(),
                )
                .expect("tok");
                format!("Bearer {}", tok.access_token)
            }
        };

        let noc_bearer = login("prov_noc", "ProvNoc!2026").await;
        let aud_bearer = login("prov_aud", "ProvAud!2026").await;

        let bid: Uuid = sqlx::query_scalar!(
            "INSERT INTO branches (code, name) VALUES ('PRV-JKT', 'Jakarta') RETURNING id"
        )
        .fetch_one(&pool)
        .await
        .expect("branch");
        let pid: Uuid = sqlx::query_scalar!(
            "INSERT INTO service_packages (code, name, download_mbps, upload_mbps, currency, otc_amount, mrc_amount, sla_tier, radius_profile)
             VALUES ('PRV-100', 'F100', 100, 100, 'IDR', 0, 350000, 'gold', 'prof-100m') RETURNING id"
        )
        .fetch_one(&pool)
        .await
        .expect("pkg");
        let cid: Uuid = sqlx::query_scalar!(
            "INSERT INTO customers (customer_code, customer_type, full_name, phone, billing_address)
             VALUES ('PRV-C1', 'residential', 'Prov HTTP', '0812333444', 'Jakarta') RETURNING id"
        )
        .fetch_one(&pool)
        .await
        .expect("cust");
        let lid: Uuid = sqlx::query_scalar!(
            "INSERT INTO customer_service_locations (customer_id, branch_id, site_label, installation_address)
             VALUES ($1, $2, 'Home', 'Jakarta') RETURNING id",
            cid,
            bid
        )
        .fetch_one(&pool)
        .await
        .expect("loc");
        let sub_id: Uuid = sqlx::query_scalar!(
            "INSERT INTO subscriptions (subscription_code, customer_id, service_location_id, package_id, status)
             VALUES ('PRV-S1', $1, $2, $3, 'active') RETURNING id",
            cid,
            lid,
            pid
        )
        .fetch_one(&pool)
        .await
        .expect("sub");

        // 1. NOC enqueues a provisioning job
        let enq_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/network/provisioning-jobs")
                    .header(header::AUTHORIZATION, &noc_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(format!(
                        r#"{{"idempotency_key":"http-prov-001","trace_id":"trace-http-001","subscription_id":"{sub_id}","event_type":"service.suspended","username":"prov@telcore.id","nas_ip":"10.250.0.10","strategy":"coa","payload":{{}},"max_attempts":1}}"#
                    )))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(enq_resp.status(), StatusCode::CREATED);
        let job: serde_json::Value =
            serde_json::from_slice(&enq_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("job json");
        let job_id = Uuid::parse_str(job["id"].as_str().expect("id")).expect("uuid");

        // Simulate worker failure -> failed status with NAS response log
        let _ = claim_due_provisioning_jobs(&pool, Utc::now(), 5)
            .await
            .expect("claim");
        let _ = mark_provisioning_job_failure(
            &pool,
            job_id,
            Some("CoA-NAK"),
            Some("Session not found"),
            "NAS returned CoA-NAK",
            5,
            60,
        )
        .await
        .expect("fail");

        // 2. Auditor can view queue (200 OK) but cannot trigger manual retry (403 Forbidden)
        let aud_list = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/network/provisioning-jobs")
                    .header(header::AUTHORIZATION, &aud_bearer)
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(aud_list.status(), StatusCode::OK);

        let aud_retry = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/network/provisioning-jobs/{job_id}/retry"))
                    .header(header::AUTHORIZATION, &aud_bearer)
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(aud_retry.status(), StatusCode::FORBIDDEN);

        // 3. NOC triggers manual retry -> 200 OK, status reset to queued
        let noc_retry = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/network/provisioning-jobs/{job_id}/retry"))
                    .header(header::AUTHORIZATION, &noc_bearer)
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(noc_retry.status(), StatusCode::OK);
        let retried: serde_json::Value =
            serde_json::from_slice(&noc_retry.into_body().collect().await.expect("b").to_bytes())
                .expect("retried json");
        assert_eq!(retried["status"], "queued");
    }

    #[sqlx::test(migrations = "../../crates/db/migrations")]
    async fn dunning_ptp_http_audit_log_and_auditor_rbac(pool: PgPool) {
        use telcore_core::hash_password;

        let jwt = test_jwt_service();
        let state = AppState::with_default_limiter(
            Some(pool.clone()),
            None,
            test_metrics_handle(),
            Some(jwt),
        );

        let cs_hash = hash_password(&SecretString::new("DunCs!2026").expect("pw")).expect("hash");
        AuthRepo::create_user(
            &pool,
            CreateUserInput {
                username: "dun_cs".to_string(),
                email: "dun_cs@telcore.local".to_string(),
                password_hash: cs_hash,
                full_name: "Dunning CS".to_string(),
                role_slugs: vec!["sales_cs".to_string()],
                branch_ids: vec![],
                all_branches: true,
            },
        )
        .await
        .expect("cs");

        let aud_hash = hash_password(&SecretString::new("DunAud!2026").expect("pw")).expect("hash");
        AuthRepo::create_user(
            &pool,
            CreateUserInput {
                username: "dun_aud".to_string(),
                email: "dun_aud@telcore.local".to_string(),
                password_hash: aud_hash,
                full_name: "Dunning Auditor".to_string(),
                role_slugs: vec!["auditor".to_string()],
                branch_ids: vec![],
                all_branches: true,
            },
        )
        .await
        .expect("aud");

        let login = |identifier: &'static str, password: &'static str| {
            let st = state.clone();
            async move {
                let resp = build_router(st)
                    .oneshot(
                        Request::builder()
                            .method("POST")
                            .uri("/api/v1/auth/login")
                            .header(header::CONTENT_TYPE, "application/json")
                            .body(Body::from(format!(
                                r#"{{"identifier":"{identifier}","password":"{password}"}}"#
                            )))
                            .expect("req"),
                    )
                    .await
                    .expect("resp");
                assert_eq!(resp.status(), StatusCode::OK);
                let tok: TokenResponse = serde_json::from_slice(
                    &resp.into_body().collect().await.expect("b").to_bytes(),
                )
                .expect("tok");
                format!("Bearer {}", tok.access_token)
            }
        };

        let cs_bearer = login("dun_cs", "DunCs!2026").await;
        let aud_bearer = login("dun_aud", "DunAud!2026").await;

        // Seed active subscription with overdue invoice
        let bid: Uuid = sqlx::query_scalar!(
            "INSERT INTO branches (code, name) VALUES ('DUN-HTTP', 'HTTP Branch') RETURNING id"
        )
        .fetch_one(&pool)
        .await
        .expect("branch");
        let pid: Uuid = sqlx::query_scalar!(
            "INSERT INTO service_packages (code, name, download_mbps, upload_mbps, currency, otc_amount, mrc_amount, sla_tier, radius_profile)
             VALUES ('DUN-HTTP-50', 'Fiber 50', 50, 50, 'IDR', 0, 250000, 'silver', 'prof-50m') RETURNING id"
        )
        .fetch_one(&pool)
        .await
        .expect("pkg");
        let cid: Uuid = sqlx::query_scalar!(
            "INSERT INTO customers (customer_code, customer_type, full_name, phone, billing_address)
             VALUES ('DUN-HTTP-C1', 'residential', 'HTTP Dunning Cust', '0812777777', 'Medan') RETURNING id"
        )
        .fetch_one(&pool)
        .await
        .expect("cust");
        let lid: Uuid = sqlx::query_scalar!(
            "INSERT INTO customer_service_locations (customer_id, branch_id, site_label, installation_address)
             VALUES ($1, $2, 'Home', 'Medan') RETURNING id",
            cid,
            bid
        )
        .fetch_one(&pool)
        .await
        .expect("loc");
        let sub_id: Uuid = sqlx::query_scalar!(
            "INSERT INTO subscriptions (subscription_code, customer_id, service_location_id, package_id, status)
             VALUES ('DUN-HTTP-S1', $1, $2, $3, 'active') RETURNING id",
            cid,
            lid,
            pid
        )
        .fetch_one(&pool)
        .await
        .expect("sub");
        let inv_id: Uuid = sqlx::query_scalar!(
            r#"
            INSERT INTO invoices (
                invoice_number, subscription_id, customer_id, idempotency_key,
                billing_model, billing_cycle_type, period_start, period_end,
                issue_date, due_date, subtotal_amount, discount_amount, total_amount,
                status, billable_days, cycle_days
            )
            VALUES (
                'INV-DUN-HTTP-1', $1, $2, 'idem-dun-http-1',
                'prepaid', 'calendar_first', '2026-12-01', '2026-12-31',
                '2026-12-01', '2026-12-10', 250000, 0, 250000,
                'issued', 30, 30
            )
            RETURNING id
            "#,
            sub_id,
            cid,
        )
        .fetch_one(&pool)
        .await
        .expect("inv");

        // Auditor can read policies (200) but CANNOT grant Promise-to-Pay (403)
        let aud_get = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/dunning/policies")
                    .header(header::AUTHORIZATION, &aud_bearer)
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(aud_get.status(), StatusCode::OK);

        let aud_post = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/dunning/promise-to-pay")
                    .header(header::AUTHORIZATION, &aud_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(format!(
                        r#"{{"subscription_id":"{sub_id}","invoice_id":"{inv_id}","promised_until":"2026-12-20","reason":"blocked"}}"#
                    )))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(aud_post.status(), StatusCode::FORBIDDEN);

        // CS grants Promise-to-Pay (201) -> audit log recorded
        let cs_post = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/dunning/promise-to-pay")
                    .header(header::AUTHORIZATION, &cs_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(TRACE_ID_HEADER, "req-http-ptp-1")
                    .body(Body::from(format!(
                        r#"{{"subscription_id":"{sub_id}","invoice_id":"{inv_id}","promised_until":"2026-12-20","reason":"Approved by CS"}}"#
                    )))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(cs_post.status(), StatusCode::CREATED);

        // Run dunning cycle on 2026-12-16 -> skipped by PTP
        let run_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/dunning/run")
                    .header(header::AUTHORIZATION, &cs_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        r#"{"run_date":"2026-12-16","policy_code":"default"}"#,
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(run_resp.status(), StatusCode::OK);
        let summary: serde_json::Value =
            serde_json::from_slice(&run_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("json");
        assert_eq!(summary["skipped_by_ptp"], 1);
        assert_eq!(summary["suspended_count"], 0);

        // Auditor can read execution logs
        let exec_resp = build_router(state)
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!(
                        "/api/v1/dunning/executions?subscription_id={sub_id}"
                    ))
                    .header(header::AUTHORIZATION, &aud_bearer)
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(exec_resp.status(), StatusCode::OK);
    }

    #[sqlx::test(migrations = "../../crates/db/migrations")]
    async fn crm_lead_pipeline_odp_coverage_baa_and_auditor_rbac(pool: PgPool) {
        use telcore_core::hash_password;

        let jwt = test_jwt_service();
        let state = AppState::with_default_limiter(
            Some(pool.clone()),
            None,
            test_metrics_handle(),
            Some(jwt),
        );

        let cs_hash = hash_password(&SecretString::new("CrmCs!2026").expect("pw")).expect("hash");
        AuthRepo::create_user(
            &pool,
            CreateUserInput {
                username: "crm_cs".to_string(),
                email: "crm_cs@telcore.local".to_string(),
                password_hash: cs_hash,
                full_name: "CRM Sales".to_string(),
                role_slugs: vec!["sales_cs".to_string()],
                branch_ids: vec![],
                all_branches: true,
            },
        )
        .await
        .expect("cs");

        let aud_hash = hash_password(&SecretString::new("CrmAud!2026").expect("pw")).expect("hash");
        AuthRepo::create_user(
            &pool,
            CreateUserInput {
                username: "crm_aud".to_string(),
                email: "crm_aud@telcore.local".to_string(),
                password_hash: aud_hash,
                full_name: "CRM Auditor".to_string(),
                role_slugs: vec!["auditor".to_string()],
                branch_ids: vec![],
                all_branches: true,
            },
        )
        .await
        .expect("aud");

        let login = |identifier: &'static str, password: &'static str| {
            let st = state.clone();
            async move {
                let resp = build_router(st)
                    .oneshot(
                        Request::builder()
                            .method("POST")
                            .uri("/api/v1/auth/login")
                            .header(header::CONTENT_TYPE, "application/json")
                            .body(Body::from(format!(
                                r#"{{"identifier":"{identifier}","password":"{password}"}}"#
                            )))
                            .expect("req"),
                    )
                    .await
                    .expect("resp");
                assert_eq!(resp.status(), StatusCode::OK);
                let tok: TokenResponse = serde_json::from_slice(
                    &resp.into_body().collect().await.expect("b").to_bytes(),
                )
                .expect("tok");
                format!("Bearer {}", tok.access_token)
            }
        };

        let cs_bearer = login("crm_cs", "CrmCs!2026").await;
        let aud_bearer = login("crm_aud", "CrmAud!2026").await;

        let bid: Uuid = sqlx::query_scalar!(
            "INSERT INTO branches (code, name) VALUES ('CRM-HTTP', 'Medan HTTP') RETURNING id"
        )
        .fetch_one(&pool)
        .await
        .expect("branch");
        let pkg_id: Uuid = sqlx::query_scalar!(
            "INSERT INTO service_packages (code, name, download_mbps, upload_mbps, currency, otc_amount, mrc_amount, sla_tier, radius_profile)
             VALUES ('CRM-HTTP-50', 'Fiber 50', 50, 50, 'IDR', 0, 300000, 'silver', 'prof-50m') RETURNING id"
        )
        .fetch_one(&pool)
        .await
        .expect("pkg");

        // Auditor can check ODP coverage (200) but CANNOT create leads (403)
        let aud_cov = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/crm/coverage/odp?lat=3.5952&lon=98.6722&max_radius_meters=500")
                    .header(header::AUTHORIZATION, &aud_bearer)
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(aud_cov.status(), StatusCode::OK);

        let aud_create = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/crm/leads")
                    .header(header::AUTHORIZATION, &aud_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(format!(
                        r#"{{"full_name":"Blocked","phone":"0812000","installation_address":"Medan","branch_id":"{bid}","channel":"web"}}"#
                    )))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(aud_create.status(), StatusCode::FORBIDDEN);

        // Sales CS creates lead -> transitions to qualified -> converts to pending_install subscription
        let create_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/crm/leads")
                    .header(header::AUTHORIZATION, &cs_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(format!(
                        r#"{{"full_name":"Budi Prospek","phone":"0812345000","installation_address":"Jl. Merdeka 1, Medan","branch_id":"{bid}","desired_package_id":"{pkg_id}","channel":"whatsapp"}}"#
                    )))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(create_resp.status(), StatusCode::CREATED);
        let created: serde_json::Value = serde_json::from_slice(
            &create_resp
                .into_body()
                .collect()
                .await
                .expect("b")
                .to_bytes(),
        )
        .expect("json");
        let lead_id = created["id"].as_str().expect("lead id");

        let qual_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/crm/leads/{lead_id}/transition"))
                    .header(header::AUTHORIZATION, &cs_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"to_status":"qualified"}"#))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(qual_resp.status(), StatusCode::OK);

        let conv_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/crm/leads/{lead_id}/convert"))
                    .header(header::AUTHORIZATION, &cs_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"lock_in_months":12}"#))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(conv_resp.status(), StatusCode::CREATED);
        let conv_json: serde_json::Value =
            serde_json::from_slice(&conv_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("json");
        assert_eq!(conv_json["subscription_status"], "pending_install");
        let sub_id = conv_json["subscription_id"].as_str().expect("sub id");

        // Generate BAA PDF
        let baa_resp = build_router(state)
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/crm/baa")
                    .header(header::AUTHORIZATION, &cs_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::ACCEPT, "application/pdf")
                    .body(Body::from(format!(
                        r#"{{"subscription_id":"{sub_id}","activation_date":"2026-12-20","technician_name":"Teknisi 1","customer_signer_name":"Budi Prospek","lock_in_months":12}}"#
                    )))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(baa_resp.status(), StatusCode::CREATED);
        let pdf_bytes = baa_resp.into_body().collect().await.expect("b").to_bytes();
        assert!(pdf_bytes.starts_with(
            b"%PDF-1.4
"
        ));
    }

    #[sqlx::test(migrations = "../../crates/db/migrations")]
    async fn inventory_cpe_consumables_ledger_and_auditor_rbac(pool: PgPool) {
        use telcore_core::hash_password;

        let jwt = test_jwt_service();
        let state = AppState::with_default_limiter(
            Some(pool.clone()),
            None,
            test_metrics_handle(),
            Some(jwt),
        );
        let wh_hash = hash_password(&SecretString::new("InvWh!2026").expect("pw")).expect("hash");
        let aud_hash = hash_password(&SecretString::new("InvAud!2026").expect("pw")).expect("hash");

        let tech_user = AuthRepo::create_user(
            &pool,
            CreateUserInput {
                username: "inv_wh_admin".to_string(),
                email: "inv_wh@telcore.local".to_string(),
                password_hash: wh_hash,
                full_name: "Warehouse Admin".to_string(),
                role_slugs: vec!["warehouse_procurement".to_string()],
                branch_ids: vec![],
                all_branches: true,
            },
        )
        .await
        .expect("wh user");
        let _aud_user = AuthRepo::create_user(
            &pool,
            CreateUserInput {
                username: "inv_auditor".to_string(),
                email: "inv_aud@telcore.local".to_string(),
                password_hash: aud_hash,
                full_name: "Inventory Auditor".to_string(),
                role_slugs: vec!["auditor".to_string()],
                branch_ids: vec![],
                all_branches: true,
            },
        )
        .await
        .expect("aud user");

        let login = |identifier: &'static str, password: &'static str| {
            let st = state.clone();
            async move {
                let resp = build_router(st)
                    .oneshot(
                        Request::builder()
                            .method("POST")
                            .uri("/api/v1/auth/login")
                            .header(header::CONTENT_TYPE, "application/json")
                            .body(Body::from(format!(
                                r#"{{"identifier":"{identifier}","password":"{password}"}}"#
                            )))
                            .expect("req"),
                    )
                    .await
                    .expect("resp");
                assert_eq!(resp.status(), StatusCode::OK);
                let tok: TokenResponse = serde_json::from_slice(
                    &resp.into_body().collect().await.expect("b").to_bytes(),
                )
                .expect("tok");
                format!("Bearer {}", tok.access_token)
            }
        };

        let wh_bearer = login("inv_wh_admin", "InvWh!2026").await;
        let aud_bearer = login("inv_auditor", "InvAud!2026").await;

        // Auditor can read warehouses (200) but CANNOT create warehouse (403)
        let aud_get = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/inventory/warehouses")
                    .header(header::AUTHORIZATION, &aud_bearer)
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(aud_get.status(), StatusCode::OK);

        let aud_post = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/inventory/warehouses")
                    .header(header::AUTHORIZATION, &aud_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        r#"{"code":"WH-BLK","name":"Blocked","warehouse_kind":"central"}"#,
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(aud_post.status(), StatusCode::FORBIDDEN);

        // Warehouse admin creates central warehouse & technician van stock
        let wh_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/inventory/warehouses")
                    .header(header::AUTHORIZATION, &wh_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        r#"{"code":"WH-HQ-HTTP","name":"Gudang Pusat","warehouse_kind":"central"}"#,
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(wh_resp.status(), StatusCode::CREATED);
        let wh_json: serde_json::Value =
            serde_json::from_slice(&wh_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("json");
        let wh_id = wh_json["id"].as_str().expect("wh_id");

        let van_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/inventory/warehouses")
                    .header(header::AUTHORIZATION, &wh_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(format!(
                        r#"{{"code":"VAN-HTTP-1","name":"Van Teknisi 1","warehouse_kind":"van_stock","technician_user_id":"{}"}}"#,
                        tech_user.id
                    )))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(van_resp.status(), StatusCode::CREATED);
        let van_json: serde_json::Value =
            serde_json::from_slice(&van_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("json");
        let van_id = van_json["id"].as_str().expect("van_id");

        // Create consumable item & receive -> transfer -> consume
        let cable_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/inventory/items")
                    .header(header::AUTHORIZATION, &wh_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        r#"{"sku":"DC-HTTP-1C","name":"Dropcore 1 Core","item_kind":"consumable","category":"dropcore_cable","uom":"meter","standard_unit_cost":"2500.0000"}"#,
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(cable_resp.status(), StatusCode::CREATED);
        let cable_json: serde_json::Value = serde_json::from_slice(
            &cable_resp
                .into_body()
                .collect()
                .await
                .expect("b")
                .to_bytes(),
        )
        .expect("json");
        let cable_id = cable_json["id"].as_str().expect("cable_id");

        let recv_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/inventory/stock/receive")
                    .header(header::AUTHORIZATION, &wh_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(format!(
                        r#"{{"warehouse_id":"{wh_id}","item_id":"{cable_id}","quantity":"300.0000"}}"#
                    )))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(recv_resp.status(), StatusCode::CREATED);
        let recv_json: serde_json::Value =
            serde_json::from_slice(&recv_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("json");
        assert!(recv_json["journal_entry_id"].as_str().is_some());

        let xfer_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/inventory/stock/transfer")
                    .header(header::AUTHORIZATION, &wh_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(format!(
                        r#"{{"from_warehouse_id":"{wh_id}","to_warehouse_id":"{van_id}","item_id":"{cable_id}","quantity":"100.0000"}}"#
                    )))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(xfer_resp.status(), StatusCode::CREATED);

        let cons_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/inventory/stock/consume")
                    .header(header::AUTHORIZATION, &wh_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(format!(
                        r#"{{"warehouse_id":"{van_id}","item_id":"{cable_id}","quantity":"40.0000"}}"#
                    )))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(cons_resp.status(), StatusCode::CREATED);
        let cons_json: serde_json::Value =
            serde_json::from_slice(&cons_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("json");
        assert!(cons_json["journal_entry_id"].as_str().is_some());

        // Create serialized ONT item, register device, test duplicate SN conflict (409), transition & check history
        let ont_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/inventory/items")
                    .header(header::AUTHORIZATION, &wh_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        r#"{"sku":"ONT-HTTP-ZTE","name":"ZTE F609","item_kind":"serialized","category":"ont","standard_unit_cost":"350000.0000"}"#,
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(ont_resp.status(), StatusCode::CREATED);
        let ont_json: serde_json::Value =
            serde_json::from_slice(&ont_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("json");
        let ont_id = ont_json["id"].as_str().expect("ont_id");

        let dev_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/inventory/devices")
                    .header(header::AUTHORIZATION, &wh_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(format!(
                        r#"{{"item_id":"{ont_id}","warehouse_id":"{wh_id}","serial_number":"zteg-http-001","mac_address":"aa-bb-cc-11-22-33","ownership":"loaned"}}"#
                    )))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(dev_resp.status(), StatusCode::CREATED);
        let dev_json: serde_json::Value =
            serde_json::from_slice(&dev_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("json");
        assert_eq!(dev_json["serial_number"], "ZTEG-HTTP-001");
        assert_eq!(dev_json["mac_address"], "AA:BB:CC:11:22:33");
        let dev_id = dev_json["id"].as_str().expect("dev_id");

        let dup_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/inventory/devices")
                    .header(header::AUTHORIZATION, &wh_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(format!(
                        r#"{{"item_id":"{ont_id}","warehouse_id":"{wh_id}","serial_number":"ZTEG-HTTP-001"}}"#
                    )))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(dup_resp.status(), StatusCode::CONFLICT);

        let res_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/inventory/devices/{dev_id}/transition"))
                    .header(header::AUTHORIZATION, &wh_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"to_status":"reserved"}"#))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(res_resp.status(), StatusCode::OK);

        let hist_resp = build_router(state)
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/inventory/devices/{dev_id}/history"))
                    .header(header::AUTHORIZATION, &aud_bearer)
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(hist_resp.status(), StatusCode::OK);
        let hist_json: Vec<serde_json::Value> =
            serde_json::from_slice(&hist_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("json");
        assert_eq!(hist_json.len(), 2);
        assert_eq!(hist_json[0]["to_status"], "in_warehouse");
        assert_eq!(hist_json[1]["to_status"], "reserved");
    }

    #[sqlx::test(migrations = "../../crates/db/migrations")]
    async fn procurement_pr_po_gr_dismantle_and_auditor_rbac(pool: PgPool) {
        use telcore_core::hash_password;

        let jwt = test_jwt_service();
        let state = AppState::with_default_limiter(
            Some(pool.clone()),
            None,
            test_metrics_handle(),
            Some(jwt),
        );
        let wh_hash = hash_password(&SecretString::new("ProcWh!2026").expect("pw")).expect("hash");
        let aud_hash =
            hash_password(&SecretString::new("ProcAud!2026").expect("pw")).expect("hash");

        AuthRepo::create_user(
            &pool,
            CreateUserInput {
                username: "proc_wh".to_string(),
                email: "proc_wh@telcore.local".to_string(),
                password_hash: wh_hash,
                full_name: "Procurement Admin".to_string(),
                role_slugs: vec!["warehouse_procurement".to_string()],
                branch_ids: vec![],
                all_branches: true,
            },
        )
        .await
        .expect("wh user");
        AuthRepo::create_user(
            &pool,
            CreateUserInput {
                username: "proc_aud".to_string(),
                email: "proc_aud@telcore.local".to_string(),
                password_hash: aud_hash,
                full_name: "Procurement Auditor".to_string(),
                role_slugs: vec!["auditor".to_string()],
                branch_ids: vec![],
                all_branches: true,
            },
        )
        .await
        .expect("aud user");

        let login = |identifier: &'static str, password: &'static str| {
            let st = state.clone();
            async move {
                let resp = build_router(st)
                    .oneshot(
                        Request::builder()
                            .method("POST")
                            .uri("/api/v1/auth/login")
                            .header(header::CONTENT_TYPE, "application/json")
                            .body(Body::from(format!(
                                r#"{{"identifier":"{identifier}","password":"{password}"}}"#
                            )))
                            .expect("req"),
                    )
                    .await
                    .expect("resp");
                assert_eq!(resp.status(), StatusCode::OK);
                let tok: TokenResponse = serde_json::from_slice(
                    &resp.into_body().collect().await.expect("b").to_bytes(),
                )
                .expect("tok");
                format!("Bearer {}", tok.access_token)
            }
        };

        let wh_bearer = login("proc_wh", "ProcWh!2026").await;
        let aud_bearer = login("proc_aud", "ProcAud!2026").await;

        // Auditor can read PRs (200) and dismantle orders (200), but CANNOT create PR (403)
        let aud_get = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/procurement/purchase-requests")
                    .header(header::AUTHORIZATION, &aud_bearer)
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(aud_get.status(), StatusCode::OK);

        let aud_dsm_get = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/inventory/dismantle-orders")
                    .header(header::AUTHORIZATION, &aud_bearer)
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(aud_dsm_get.status(), StatusCode::OK);

        // Setup warehouse & serialized ONT item
        let wh_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/inventory/warehouses")
                    .header(header::AUTHORIZATION, &wh_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        r#"{"code":"WH-PR-HTTP","name":"Gudang PR","warehouse_kind":"central"}"#,
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(wh_resp.status(), StatusCode::CREATED);
        let wh_json: serde_json::Value =
            serde_json::from_slice(&wh_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("json");
        let wh_id = wh_json["id"].as_str().expect("wh_id");

        let item_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/inventory/items")
                    .header(header::AUTHORIZATION, &wh_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        r#"{"sku":"ONT-PR-HTTP","name":"ONT HTTP","item_kind":"serialized","category":"ont","standard_unit_cost":"380000.0000"}"#,
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(item_resp.status(), StatusCode::CREATED);
        let item_json: serde_json::Value =
            serde_json::from_slice(&item_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("json");
        let item_id = item_json["id"].as_str().expect("item_id");

        let aud_post = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/procurement/purchase-requests")
                    .header(header::AUTHORIZATION, &aud_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(format!(
                        r#"{{"target_warehouse_id":"{wh_id}","item_id":"{item_id}","requested_qty":"2"}}"#
                    )))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(aud_post.status(), StatusCode::FORBIDDEN);

        // PR -> Submit -> Approve -> PO -> Goods Receipt with bulk SN/MAC
        let pr_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/procurement/purchase-requests")
                    .header(header::AUTHORIZATION, &wh_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(format!(
                        r#"{{"target_warehouse_id":"{wh_id}","item_id":"{item_id}","requested_qty":"2"}}"#
                    )))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(pr_resp.status(), StatusCode::CREATED);
        let pr_json: serde_json::Value =
            serde_json::from_slice(&pr_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("json");
        let pr_id = pr_json["id"].as_str().expect("pr_id");

        for st in ["submitted", "approved"] {
            let tr = build_router(state.clone())
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri(format!(
                            "/api/v1/procurement/purchase-requests/{pr_id}/transition"
                        ))
                        .header(header::AUTHORIZATION, &wh_bearer)
                        .header(header::CONTENT_TYPE, "application/json")
                        .body(Body::from(format!(r#"{{"to_status":"{st}"}}"#)))
                        .expect("req"),
                )
                .await
                .expect("resp");
            assert_eq!(tr.status(), StatusCode::OK);
        }

        let po_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/procurement/purchase-orders")
                    .header(header::AUTHORIZATION, &wh_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(format!(
                        r#"{{"purchase_request_id":"{pr_id}","vendor_name":"PT Vendor Fiber"}}"#
                    )))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(po_resp.status(), StatusCode::CREATED);
        let po_json: serde_json::Value =
            serde_json::from_slice(&po_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("json");
        let po_id = po_json["id"].as_str().expect("po_id");

        let gr_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/procurement/goods-receipts")
                    .header(header::AUTHORIZATION, &wh_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(format!(
                        r#"{{"purchase_order_id":"{po_id}","received_qty":"2","ownership":"loaned","serials":[{{"serial_number":"http-sn-01","mac_address":"aa-bb-cc-99-00-01"}},{{"serial_number":"http-sn-02","mac_address":"aa-bb-cc-99-00-02"}}]}}"#
                    )))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(gr_resp.status(), StatusCode::CREATED);
        let gr_json: serde_json::Value =
            serde_json::from_slice(&gr_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("json");
        assert_eq!(gr_json["purchase_order_status"], "received");
        assert_eq!(gr_json["created_serial_numbers"][0], "HTTP-SN-01");
        assert_eq!(gr_json["created_serial_numbers"][1], "HTTP-SN-02");

        // Verify devices are queryable as in_warehouse
        let dev_resp = build_router(state)
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!(
                        "/api/v1/inventory/devices?status=in_warehouse&warehouse_id={wh_id}"
                    ))
                    .header(header::AUTHORIZATION, &aud_bearer)
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(dev_resp.status(), StatusCode::OK);
        let devs: Vec<serde_json::Value> =
            serde_json::from_slice(&dev_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("json");
        assert_eq!(devs.len(), 2);
    }

    #[sqlx::test(migrations = "../../crates/db/migrations")]
    async fn ticketing_itsm_sla_comments_attachments_and_auditor_rbac(pool: PgPool) {
        use telcore_core::hash_password;

        let jwt = test_jwt_service();
        let state = AppState::with_default_limiter(
            Some(pool.clone()),
            None,
            test_metrics_handle(),
            Some(jwt),
        );
        let noc_hash = hash_password(&SecretString::new("TktNoc!2026").expect("pw")).expect("hash");
        let aud_hash = hash_password(&SecretString::new("TktAud!2026").expect("pw")).expect("hash");

        AuthRepo::create_user(
            &pool,
            CreateUserInput {
                username: "tkt_noc".to_string(),
                email: "tkt_noc@telcore.local".to_string(),
                password_hash: noc_hash,
                full_name: "NOC Engineer".to_string(),
                role_slugs: vec!["noc_engineer".to_string()],
                branch_ids: vec![],
                all_branches: true,
            },
        )
        .await
        .expect("noc user");
        AuthRepo::create_user(
            &pool,
            CreateUserInput {
                username: "tkt_aud".to_string(),
                email: "tkt_aud@telcore.local".to_string(),
                password_hash: aud_hash,
                full_name: "Ticketing Auditor".to_string(),
                role_slugs: vec!["auditor".to_string()],
                branch_ids: vec![],
                all_branches: true,
            },
        )
        .await
        .expect("aud user");

        let login = |identifier: &'static str, password: &'static str| {
            let st = state.clone();
            async move {
                let resp = build_router(st)
                    .oneshot(
                        Request::builder()
                            .method("POST")
                            .uri("/api/v1/auth/login")
                            .header(header::CONTENT_TYPE, "application/json")
                            .body(Body::from(format!(
                                r#"{{"identifier":"{identifier}","password":"{password}"}}"#
                            )))
                            .expect("req"),
                    )
                    .await
                    .expect("resp");
                assert_eq!(resp.status(), StatusCode::OK);
                let tok: TokenResponse = serde_json::from_slice(
                    &resp.into_body().collect().await.expect("b").to_bytes(),
                )
                .expect("tok");
                format!("Bearer {}", tok.access_token)
            }
        };

        let noc_bearer = login("tkt_noc", "TktNoc!2026").await;
        let aud_bearer = login("tkt_aud", "TktAud!2026").await;

        // Auditor can read tickets (200) but CANNOT create ticket (403)
        let aud_get = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/ticketing/tickets")
                    .header(header::AUTHORIZATION, &aud_bearer)
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(aud_get.status(), StatusCode::OK);

        let aud_post = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/ticketing/tickets")
                    .header(header::AUTHORIZATION, &aud_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        r#"{"ticket_type":"incident","category":"fiber_cut","subject":"Blocked","description":"Blocked","impact":"high","urgency":"high"}"#,
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(aud_post.status(), StatusCode::FORBIDDEN);

        // NOC creates P1 Incident (high x high)
        let create_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/ticketing/tickets")
                    .header(header::AUTHORIZATION, &noc_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        r#"{"ticket_type":"incident","category":"fiber_cut","subject":"Kabel putus ODP-09","description":"Redaman LOS","impact":"high","urgency":"high"}"#,
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(create_resp.status(), StatusCode::CREATED);
        let tkt_json: serde_json::Value = serde_json::from_slice(
            &create_resp
                .into_body()
                .collect()
                .await
                .expect("b")
                .to_bytes(),
        )
        .expect("json");
        assert_eq!(tkt_json["priority"], "p1");
        let tkt_id = tkt_json["id"].as_str().expect("tkt_id");

        // Add internal note -> customer_notified == false
        let int_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/ticketing/tickets/{tkt_id}/comments"))
                    .header(header::AUTHORIZATION, &noc_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        r#"{"visibility":"internal","body":"Internal NOC note"}"#,
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(int_resp.status(), StatusCode::CREATED);
        let int_json: serde_json::Value =
            serde_json::from_slice(&int_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("json");
        assert_eq!(int_json["customer_notified"], false);

        // Add public comment -> customer_notified == true
        let pub_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/ticketing/tickets/{tkt_id}/comments"))
                    .header(header::AUTHORIZATION, &noc_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        r#"{"visibility":"public","body":"Teknisi sedang menuju lokasi"}"#,
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(pub_resp.status(), StatusCode::CREATED);
        let pub_json: serde_json::Value =
            serde_json::from_slice(&pub_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("json");
        assert_eq!(pub_json["customer_notified"], true);

        // Check SLA evaluation endpoint
        let sla_resp = build_router(state)
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/ticketing/tickets/{tkt_id}/sla"))
                    .header(header::AUTHORIZATION, &aud_bearer)
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(sla_resp.status(), StatusCode::OK);
    }

    #[sqlx::test(migrations = "../../crates/db/migrations")]
    async fn field_service_work_order_visibility_isolation_and_auditor_rbac(pool: PgPool) {
        use telcore_core::hash_password;

        let jwt = test_jwt_service();
        let state = AppState::with_default_limiter(
            Some(pool.clone()),
            None,
            test_metrics_handle(),
            Some(jwt),
        );

        let noc_hash = hash_password(&SecretString::new("FsNoc!2026").expect("pw")).expect("hash");
        let tech_a_hash =
            hash_password(&SecretString::new("FsTechA!2026").expect("pw")).expect("hash");
        let tech_b_hash =
            hash_password(&SecretString::new("FsTechB!2026").expect("pw")).expect("hash");
        let aud_hash = hash_password(&SecretString::new("FsAud!2026").expect("pw")).expect("hash");

        AuthRepo::create_user(
            &pool,
            CreateUserInput {
                username: "fs_noc".to_string(),
                email: "fs_noc@telcore.local".to_string(),
                password_hash: noc_hash,
                full_name: "FS NOC".to_string(),
                role_slugs: vec!["noc_engineer".to_string()],
                branch_ids: vec![],
                all_branches: true,
            },
        )
        .await
        .expect("noc");
        let tech_a = AuthRepo::create_user(
            &pool,
            CreateUserInput {
                username: "fs_tech_a".to_string(),
                email: "fs_tech_a@telcore.local".to_string(),
                password_hash: tech_a_hash,
                full_name: "Tech A".to_string(),
                role_slugs: vec!["field_technician".to_string()],
                branch_ids: vec![],
                all_branches: true,
            },
        )
        .await
        .expect("tech_a");
        let _tech_b = AuthRepo::create_user(
            &pool,
            CreateUserInput {
                username: "fs_tech_b".to_string(),
                email: "fs_tech_b@telcore.local".to_string(),
                password_hash: tech_b_hash,
                full_name: "Tech B".to_string(),
                role_slugs: vec!["field_technician".to_string()],
                branch_ids: vec![],
                all_branches: true,
            },
        )
        .await
        .expect("tech_b");
        AuthRepo::create_user(
            &pool,
            CreateUserInput {
                username: "fs_aud".to_string(),
                email: "fs_aud@telcore.local".to_string(),
                password_hash: aud_hash,
                full_name: "FS Auditor".to_string(),
                role_slugs: vec!["auditor".to_string()],
                branch_ids: vec![],
                all_branches: true,
            },
        )
        .await
        .expect("aud");

        let login = |identifier: &'static str, password: &'static str| {
            let st = state.clone();
            async move {
                let resp = build_router(st)
                    .oneshot(
                        Request::builder()
                            .method("POST")
                            .uri("/api/v1/auth/login")
                            .header(header::CONTENT_TYPE, "application/json")
                            .body(Body::from(format!(
                                r#"{{"identifier":"{identifier}","password":"{password}"}}"#
                            )))
                            .expect("req"),
                    )
                    .await
                    .expect("resp");
                assert_eq!(resp.status(), StatusCode::OK);
                let tok: TokenResponse = serde_json::from_slice(
                    &resp.into_body().collect().await.expect("b").to_bytes(),
                )
                .expect("tok");
                format!("Bearer {}", tok.access_token)
            }
        };

        let noc_bearer = login("fs_noc", "FsNoc!2026").await;
        let tech_a_bearer = login("fs_tech_a", "FsTechA!2026").await;
        let tech_b_bearer = login("fs_tech_b", "FsTechB!2026").await;
        let aud_bearer = login("fs_aud", "FsAud!2026").await;

        let bid: Uuid = sqlx::query_scalar!(
            "INSERT INTO branches (code, name) VALUES ('FS-HTTP', 'Medan FS') RETURNING id"
        )
        .fetch_one(&pool)
        .await
        .expect("branch");
        let cid: Uuid = sqlx::query_scalar!(
            "INSERT INTO customers (customer_code, customer_type, full_name, phone, billing_address)
             VALUES ('CUST-FS-HTTP', 'residential', 'Pelanggan HTTP', '0812111222', 'Medan') RETURNING id"
        )
        .fetch_one(&pool)
        .await
        .expect("cust");
        let loc_id: Uuid = sqlx::query_scalar!(
            "INSERT INTO customer_service_locations (customer_id, branch_id, site_label, installation_address)
             VALUES ($1, $2, 'Home', 'Medan') RETURNING id",
            cid,
            bid
        )
        .fetch_one(&pool)
        .await
        .expect("loc");
        let pkg_id: Uuid = sqlx::query_scalar!(
            "INSERT INTO service_packages (code, name, download_mbps, upload_mbps, currency, otc_amount, mrc_amount, sla_tier, radius_profile)
             VALUES ('PKG-FS-HTTP', 'Fiber 50', 50, 50, 'IDR', 100000, 300000, 'silver', 'prof-50') RETURNING id"
        )
        .fetch_one(&pool)
        .await
        .expect("pkg");
        let sub_id: Uuid = sqlx::query_scalar!(
            "INSERT INTO subscriptions (subscription_code, customer_id, service_location_id, package_id, status)
             VALUES ('SUB-FS-HTTP', $1, $2, $3, 'pending_install') RETURNING id",
            cid,
            loc_id,
            pkg_id
        )
        .fetch_one(&pool)
        .await
        .expect("sub");

        // Auditor CANNOT create WO (403)
        let aud_post = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/field-service/work-orders")
                    .header(header::AUTHORIZATION, &aud_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(format!(
                        r#"{{"wo_kind":"psb_installation","subscription_id":"{sub_id}","assigned_technician_id":"{}","scheduled_at":"2026-12-20T09:00:00Z"}}"#,
                        tech_a.id
                    )))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(aud_post.status(), StatusCode::FORBIDDEN);

        // NOC assigns WO to Tech A
        let wo_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/field-service/work-orders")
                    .header(header::AUTHORIZATION, &noc_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(format!(
                        r#"{{"wo_kind":"psb_installation","branch_id":"{bid}","subscription_id":"{sub_id}","assigned_technician_id":"{}","scheduled_at":"2026-12-20T09:00:00Z"}}"#,
                        tech_a.id
                    )))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(wo_resp.status(), StatusCode::CREATED);
        let wo_json: serde_json::Value =
            serde_json::from_slice(&wo_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("json");
        let wo_id = wo_json["id"].as_str().expect("wo_id");

        // Tech A sees 1 WO; Tech B sees 0 WOs (strict visibility isolation!)
        let list_a = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/field-service/work-orders")
                    .header(header::AUTHORIZATION, &tech_a_bearer)
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(list_a.status(), StatusCode::OK);
        let rows_a: Vec<serde_json::Value> =
            serde_json::from_slice(&list_a.into_body().collect().await.expect("b").to_bytes())
                .expect("json");
        assert_eq!(rows_a.len(), 1);

        let list_b = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/field-service/work-orders")
                    .header(header::AUTHORIZATION, &tech_b_bearer)
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(list_b.status(), StatusCode::OK);
        let rows_b: Vec<serde_json::Value> =
            serde_json::from_slice(&list_b.into_body().collect().await.expect("b").to_bytes())
                .expect("json");
        assert_eq!(rows_b.len(), 0);

        // Tech A accepts & GPS check-in
        let acc = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/field-service/work-orders/{wo_id}/accept"))
                    .header(header::AUTHORIZATION, &tech_a_bearer)
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(acc.status(), StatusCode::OK);

        let ci = build_router(state)
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/field-service/work-orders/{wo_id}/checkin"))
                    .header(header::AUTHORIZATION, &tech_a_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"latitude":3.5952,"longitude":98.6722}"#))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(ci.status(), StatusCode::OK);
    }

    #[sqlx::test(migrations = "../../crates/db/migrations")]
    async fn executive_analytics_kpis_http_filters_branch_scope_and_rbac(pool: PgPool) {
        let jwt = JwtService::new(
            SecretString::new("analytics-test-secret-0123456789".to_string()).expect("secret"),
            900,
        )
        .expect("jwt");
        let state = AppState::with_default_limiter(
            Some(pool.clone()),
            None,
            test_metrics_handle(),
            Some(jwt),
        );

        let bid_a = Uuid::new_v4();
        let bid_b = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO branches (id, code, name, is_active) VALUES ($1, 'ANHA', 'Branch A', true), ($2, 'ANHB', 'Branch B', true)",
        )
        .bind(bid_a)
        .bind(bid_b)
        .execute(&pool)
        .await
        .expect("branches");

        let pw_hash =
            telcore_core::hash_password(&SecretString::new("Pass12345!".to_string()).expect("pw"))
                .expect("hash");
        AuthRepo::create_user(
            &pool,
            CreateUserInput {
                username: "an_auditor".into(),
                email: "an_auditor@telcore.local".into(),
                password_hash: pw_hash.clone(),
                full_name: "Auditor Analytics".into(),
                role_slugs: vec!["auditor".into()],
                branch_ids: vec![bid_a],
                all_branches: false,
            },
        )
        .await
        .expect("auditor");
        AuthRepo::create_user(
            &pool,
            CreateUserInput {
                username: "an_tech".into(),
                email: "an_tech@telcore.local".into(),
                password_hash: pw_hash,
                full_name: "Field Tech".into(),
                role_slugs: vec!["field_technician".into()],
                branch_ids: vec![],
                all_branches: true,
            },
        )
        .await
        .expect("tech");

        let login = |u: &str| {
            let st = state.clone();
            let u = u.to_string();
            async move {
                let r = build_router(st)
                    .oneshot(
                        Request::builder()
                            .method("POST")
                            .uri("/api/v1/auth/login")
                            .header(header::CONTENT_TYPE, "application/json")
                            .body(Body::from(format!(
                                r#"{{"identifier":"{u}","password":"Pass12345!"}}"#
                            )))
                            .expect("req"),
                    )
                    .await
                    .expect("resp");
                assert_eq!(r.status(), StatusCode::OK);
                let body: serde_json::Value =
                    serde_json::from_slice(&r.into_body().collect().await.expect("b").to_bytes())
                        .expect("json");
                format!("Bearer {}", body["access_token"].as_str().expect("tok"))
            }
        };

        let aud_bearer = login("an_auditor").await;
        let tech_bearer = login("an_tech").await;

        // Field technician without analytics:read gets 403
        let tech_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/analytics/executive-kpis")
                    .header(header::AUTHORIZATION, &tech_bearer)
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(tech_resp.status(), StatusCode::FORBIDDEN);

        // Auditor scoped to bid_a cannot query bid_b (403)
        let forbidden_branch = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!(
                        "/api/v1/analytics/executive-kpis?branch_id={bid_b}"
                    ))
                    .header(header::AUTHORIZATION, &aud_bearer)
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(forbidden_branch.status(), StatusCode::FORBIDDEN);

        // Invalid customer_segment gets 400
        let bad_seg = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/analytics/executive-kpis?customer_segment=unknown")
                    .header(header::AUTHORIZATION, &aud_bearer)
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(bad_seg.status(), StatusCode::BAD_REQUEST);

        // Auditor scoped to bid_a gets 200 with valid KPI payload and only bid_a in branch_breakdown
        let ok_resp = build_router(state)
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!(
                        "/api/v1/analytics/executive-kpis?branch_id={bid_a}&customer_segment=residential"
                    ))
                    .header(header::AUTHORIZATION, &aud_bearer)
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(ok_resp.status(), StatusCode::OK);
        let kpi: serde_json::Value =
            serde_json::from_slice(&ok_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("json");
        assert_eq!(kpi["customer_segment"], "residential");
        assert_eq!(kpi["currency"], "IDR");
        assert_eq!(kpi["branch_breakdown"].as_array().expect("arr").len(), 1);
        assert!(kpi["query_duration_ms"].as_i64().unwrap_or(999) < 200);
    }

    #[sqlx::test(migrations = "../../crates/db/migrations")]
    async fn olt_autoprovisioning_from_wo_and_one_click_diagnostics_http(pool: PgPool) {
        let bid_a = Uuid::new_v4();
        let bid_b = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO branches (id, code, name, is_active) VALUES ($1, 'OLA1', 'Cabang A', true), ($2, 'OLB1', 'Cabang B', true)",
        )
        .bind(bid_a)
        .bind(bid_b)
        .execute(&pool)
        .await
        .expect("branches");

        let pop_id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO network_pops (id, branch_id, code, name) VALUES ($1, $2, 'POP-HW1', 'POP Huawei')",
        )
        .bind(pop_id)
        .bind(bid_a)
        .execute(&pool)
        .await
        .expect("pop");

        let olt_id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO network_devices (id, pop_id, code, name, role, vendor, management_ip) VALUES ($1, $2, 'OLT-HW-01', 'Huawei MA5800', 'olt', 'Huawei', '10.88.1.10'::inet)",
        )
        .bind(olt_id)
        .bind(pop_id)
        .execute(&pool)
        .await
        .expect("olt");

        let cust_id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO customers (id, customer_code, customer_type, full_name, nik, phone, email, billing_address) VALUES ($1, 'CUST-DIAG-1', 'residential', 'Rina Optical', '3201010101010099', '081200001111', 'rina@example.id', 'Jl. Sudirman 88')",
        )
        .bind(cust_id)
        .execute(&pool)
        .await
        .expect("cust");

        let loc_id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO customer_service_locations (id, customer_id, branch_id, site_label, installation_address) VALUES ($1, $2, $3, 'Rumah', 'Jl. Sudirman 88')",
        )
        .bind(loc_id)
        .bind(cust_id)
        .bind(bid_a)
        .execute(&pool)
        .await
        .expect("loc");

        let pkg_id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO service_packages (id, code, name, download_mbps, upload_mbps, currency, otc_amount, mrc_amount, sla_tier, radius_profile) VALUES ($1, 'PKG-200', 'Fiber 200Mbps', 200, 100, 'IDR', 200000.0000, 500000.0000, 'gold', 'prof-200m')",
        )
        .bind(pkg_id)
        .execute(&pool)
        .await
        .expect("pkg");

        let sub_id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO subscriptions (id, subscription_code, customer_id, service_location_id, package_id, status, billing_cycle_type, billing_model) VALUES ($1, 'SUB-DIAG-1', $2, $3, $4, 'active', 'calendar_first', 'prepaid')",
        )
        .bind(sub_id)
        .bind(cust_id)
        .bind(loc_id)
        .bind(pkg_id)
        .execute(&pool)
        .await
        .expect("sub");

        sqlx::query(
            "INSERT INTO subscription_radius_accounts (subscription_id, username, access_method, sync_status) VALUES ($1, 'rina.pppoe@telcore.id', 'pppoe', 'synced')",
        )
        .bind(sub_id)
        .execute(&pool)
        .await
        .expect("radius acc");

        let pw_hash =
            telcore_core::hash_password(&SecretString::new("OltPass#2026".to_string()).unwrap())
                .expect("hash");

        let noc = AuthRepo::create_user(
            &pool,
            telcore_db::auth::CreateUserInput {
                username: "noc_olt_http".into(),
                email: "noc_olt@telcore.local".into(),
                password_hash: pw_hash.clone(),
                full_name: "NOC OLT".into(),
                role_slugs: vec!["noc_engineer".into()],
                branch_ids: vec![],
                all_branches: true,
            },
        )
        .await
        .expect("noc");

        let cs = AuthRepo::create_user(
            &pool,
            telcore_db::auth::CreateUserInput {
                username: "cs_diag_http".into(),
                email: "cs_diag@telcore.local".into(),
                password_hash: pw_hash.clone(),
                full_name: "CS Diag".into(),
                role_slugs: vec!["sales_cs".into()],
                branch_ids: vec![bid_a],
                all_branches: false,
            },
        )
        .await
        .expect("cs");

        let auditor_b = AuthRepo::create_user(
            &pool,
            telcore_db::auth::CreateUserInput {
                username: "aud_olt_b".into(),
                email: "aud_olt_b@telcore.local".into(),
                password_hash: pw_hash,
                full_name: "Auditor B".into(),
                role_slugs: vec!["auditor".into()],
                branch_ids: vec![bid_b],
                all_branches: false,
            },
        )
        .await
        .expect("auditor");

        let jwt = JwtService::new(
            SecretString::new("super-long-test-jwt-secret-for-issue-24-olt-diag".to_string())
                .unwrap(),
            900,
        )
        .expect("jwt");
        let state = AppState::with_default_limiter(
            Some(pool.clone()),
            None,
            test_metrics_handle(),
            Some(jwt),
        );

        async fn login_bearer(state: &AppState, username: &str) -> String {
            let resp = build_router(state.clone())
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/api/v1/auth/login")
                        .header(header::CONTENT_TYPE, "application/json")
                        .body(Body::from(
                            serde_json::json!({
                                "identifier": username,
                                "password": "OltPass#2026"
                            })
                            .to_string(),
                        ))
                        .expect("req"),
                )
                .await
                .expect("resp");
            assert_eq!(resp.status(), StatusCode::OK);
            let tok: TokenResponse =
                serde_json::from_slice(&resp.into_body().collect().await.expect("b").to_bytes())
                    .expect("tok");
            format!("Bearer {}", tok.access_token)
        }

        let noc_bearer = login_bearer(&state, &noc.username).await;
        let cs_bearer = login_bearer(&state, &cs.username).await;
        let aud_b_bearer = login_bearer(&state, &auditor_b.username).await;

        // 1. Auditor cannot run OLT auto-provisioning (403)
        let aud_prov = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/olt/unconfigured-onts/discover")
                    .header(header::AUTHORIZATION, &aud_b_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "olt_device_id": olt_id,
                            "raw_olt_output": "F/S/P: 0/2/4  ONT-SN: HWTC11223344  Model: HG8245H5"
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(aud_prov.status(), StatusCode::FORBIDDEN);

        // 2. NOC discovers unconfigured Huawei ONT
        let disc_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/olt/unconfigured-onts/discover")
                    .header(header::AUTHORIZATION, &noc_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "olt_device_id": olt_id,
                            "raw_olt_output": "F/S/P: 0/2/4  ONT-SN: HWTC11223344  Model: HG8245H5"
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(disc_resp.status(), StatusCode::OK);

        // 3. NOC executes multi-vendor OLT auto-provisioning with initial optical reading
        let prov_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/olt/auto-provision")
                    .header(header::AUTHORIZATION, &noc_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "olt_device_id": olt_id,
                            "subscription_id": sub_id,
                            "pon_slot": 2,
                            "pon_port": 4,
                            "onu_id": 7,
                            "onu_serial": "HWTC11223344",
                            "vlan_id": 310,
                            "tcont_id": 1,
                            "gem_port_id": 1,
                            "line_profile": "LP-200M",
                            "service_profile": "SP-FTTH-GOLD",
                            "description": "Rina Optical",
                            "initial_optical_raw": "status=online rx_dbm=-20.15 tx_dbm=2.30 temp_c=40.2 volt_v=3.30"
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(prov_resp.status(), StatusCode::CREATED);
        let prov_json: serde_json::Value =
            serde_json::from_slice(&prov_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("json");
        assert_eq!(prov_json["vendor"], "huawei");
        assert_eq!(prov_json["status"], "succeeded");

        // 4. Record traffic sample
        let traf_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!(
                        "/api/v1/subscriptions/{sub_id}/diagnostics/traffic"
                    ))
                    .header(header::AUTHORIZATION, &noc_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({ "rx_mbps": "85.50", "tx_mbps": "24.10" }).to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(traf_resp.status(), StatusCode::CREATED);

        // 5. CS in branch A opens One-Click Service Diagnostics panel -> 200 OK with optical + PPPoE + traffic
        let cs_diag = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/subscriptions/{sub_id}/diagnostics"))
                    .header(header::AUTHORIZATION, &cs_bearer)
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(cs_diag.status(), StatusCode::OK);
        let diag_json: serde_json::Value =
            serde_json::from_slice(&cs_diag.into_body().collect().await.expect("b").to_bytes())
                .expect("diag");
        assert_eq!(diag_json["customer_name"], "Rina Optical");
        assert_eq!(diag_json["optical"]["health"], "optimal");
        assert_eq!(diag_json["optical"]["rx_power_dbm"], "-20.15");
        assert_eq!(
            diag_json["pppoe_session"]["username"],
            "rina.pppoe@telcore.id"
        );
        assert_eq!(
            diag_json["traffic_samples"].as_array().expect("arr").len(),
            1
        );
        assert_eq!(
            diag_json["recent_provisioning_logs"]
                .as_array()
                .expect("logs")
                .len(),
            1
        );

        // 6. Auditor scoped only to branch B gets 403 on branch A subscription diagnostics
        let aud_b_diag = build_router(state)
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/subscriptions/{sub_id}/diagnostics"))
                    .header(header::AUTHORIZATION, &aud_b_bearer)
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(aud_b_diag.status(), StatusCode::FORBIDDEN);
    }

    #[sqlx::test(migrations = "../../crates/db/migrations")]
    async fn monitoring_alert_bridge_impact_and_parent_child_nats_cascade_http(pool: PgPool) {
        let bid = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO branches (id, code, name, is_active) VALUES ($1, 'MONH', 'Cabang Mon HTTP', true)",
        )
        .bind(bid)
        .execute(&pool)
        .await
        .expect("branch");

        let pop_id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO network_pops (id, branch_id, code, name) VALUES ($1, $2, 'POP-MONH', 'POP MonH')",
        )
        .bind(pop_id)
        .bind(bid)
        .execute(&pool)
        .await
        .expect("pop");

        let olt_id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO network_devices (id, pop_id, code, name, role, vendor, management_ip) VALUES ($1, $2, 'OLT-MONH-01', 'Huawei MonH', 'olt', 'Huawei', '10.66.1.1'::inet)",
        )
        .bind(olt_id)
        .bind(pop_id)
        .execute(&pool)
        .await
        .expect("olt");

        let pon_id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO olt_pon_ports (id, olt_device_id, slot_number, port_number, label) VALUES ($1, $2, 2, 5, 'GPON 2/5')",
        )
        .bind(pon_id)
        .bind(olt_id)
        .execute(&pool)
        .await
        .expect("pon");

        let odc_id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO odc_cabinets (id, pop_id, olt_pon_port_id, code, name) VALUES ($1, $2, $3, 'ODC-MONH-1', 'ODC MonH')",
        )
        .bind(odc_id)
        .bind(pop_id)
        .bind(pon_id)
        .execute(&pool)
        .await
        .expect("odc");

        let odp_id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO odp_boxes (id, odc_id, code, name, port_capacity) VALUES ($1, $2, 'ODP-MONH-1', 'ODP MonH', 8)",
        )
        .bind(odp_id)
        .bind(odc_id)
        .execute(&pool)
        .await
        .expect("odp");

        let pkg_id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO service_packages (id, code, name, download_mbps, upload_mbps, currency, otc_amount, mrc_amount, sla_tier, radius_profile) VALUES ($1, 'PKG-MH', 'Fiber 100M', 100, 50, 'IDR', 100000, 300000, 'silver', 'prof-100')",
        )
        .bind(pkg_id)
        .execute(&pool)
        .await
        .expect("pkg");

        let mut child_ids = Vec::new();
        for idx in 1..=2i32 {
            let cid = Uuid::new_v4();
            sqlx::query(
                "INSERT INTO customers (id, customer_code, customer_type, full_name, phone, billing_address) VALUES ($1, $2, 'residential', $3, '0812345000', 'Jl. Mon')",
            )
            .bind(cid)
            .bind(format!("CUST-MH-{idx}"))
            .bind(format!("User Mon {idx}"))
            .execute(&pool)
            .await
            .expect("cust");

            let lid = Uuid::new_v4();
            sqlx::query(
                "INSERT INTO customer_service_locations (id, customer_id, branch_id, site_label, installation_address) VALUES ($1, $2, $3, 'Rumah', 'Jl. Mon')",
            )
            .bind(lid)
            .bind(cid)
            .bind(bid)
            .execute(&pool)
            .await
            .expect("loc");

            let sid = Uuid::new_v4();
            sqlx::query(
                "INSERT INTO subscriptions (id, subscription_code, customer_id, service_location_id, package_id, status, billing_cycle_type, billing_model) VALUES ($1, $2, $3, $4, $5, 'active', 'calendar_first', 'prepaid')",
            )
            .bind(sid)
            .bind(format!("SUB-MH-{idx}"))
            .bind(cid)
            .bind(lid)
            .bind(pkg_id)
            .execute(&pool)
            .await
            .expect("sub");

            sqlx::query(
                "INSERT INTO subscription_odp_assignments (subscription_id, odp_id, port_number, onu_serial, status) VALUES ($1, $2, $3, $4, 'active')",
            )
            .bind(sid)
            .bind(odp_id)
            .bind(idx)
            .bind(format!("HWTCMH000{idx}"))
            .execute(&pool)
            .await
            .expect("odp assign");

            let child_tid: Uuid = sqlx::query_scalar(
                "INSERT INTO tickets (ticket_number, ticket_type, category, subject, description, status, impact, urgency, priority, branch_id, customer_id, subscription_id, calendar_mode, response_target_minutes, resolution_target_minutes) VALUES ($1, 'incident', 'no_internet', 'Mati Total', 'Modem LOS', 'new', 'medium', 'high', 'p2', $2, $3, $4, '24x7', 30, 480) RETURNING id",
            )
            .bind(format!("INC-MH-C{idx}"))
            .bind(bid)
            .bind(cid)
            .bind(sid)
            .fetch_one(&pool)
            .await
            .expect("child ticket");
            child_ids.push(child_tid);
        }

        let pw_hash =
            telcore_core::hash_password(&SecretString::new("MonPass#2026".to_string()).unwrap())
                .expect("hash");
        let noc = AuthRepo::create_user(
            &pool,
            telcore_db::auth::CreateUserInput {
                username: "noc_mon_http".into(),
                email: "noc_mon@telcore.local".into(),
                password_hash: pw_hash.clone(),
                full_name: "NOC Mon".into(),
                role_slugs: vec!["noc_engineer".into()],
                branch_ids: vec![],
                all_branches: true,
            },
        )
        .await
        .expect("noc");

        let aud = AuthRepo::create_user(
            &pool,
            telcore_db::auth::CreateUserInput {
                username: "aud_mon_http".into(),
                email: "aud_mon@telcore.local".into(),
                password_hash: pw_hash,
                full_name: "Auditor Mon".into(),
                role_slugs: vec!["auditor".into()],
                branch_ids: vec![],
                all_branches: true,
            },
        )
        .await
        .expect("aud");

        let jwt = JwtService::new(
            SecretString::new("super-long-test-jwt-secret-for-issue-25-monitoring".to_string())
                .unwrap(),
            900,
        )
        .expect("jwt");
        let state = AppState::with_default_limiter(
            Some(pool.clone()),
            None,
            test_metrics_handle(),
            Some(jwt),
        );

        async fn login_mon(state: &AppState, username: &str) -> String {
            let resp = build_router(state.clone())
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/api/v1/auth/login")
                        .header(header::CONTENT_TYPE, "application/json")
                        .body(Body::from(
                            serde_json::json!({
                                "identifier": username,
                                "password": "MonPass#2026"
                            })
                            .to_string(),
                        ))
                        .expect("req"),
                )
                .await
                .expect("resp");
            let tok: TokenResponse =
                serde_json::from_slice(&resp.into_body().collect().await.expect("b").to_bytes())
                    .expect("tok");
            format!("Bearer {}", tok.access_token)
        }

        let noc_bearer = login_mon(&state, &noc.username).await;
        let aud_bearer = login_mon(&state, &aud.username).await;

        // 1. Zabbix PON port alert webhook creates Parent Incident + 2 impacted customers
        let zbx_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/webhooks/monitoring/zabbix")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "event_id": "ZBX-HTTP-200",
                            "status": "PROBLEM",
                            "severity": "disaster",
                            "trigger_name": "OLT-MONH-01 GPON 2/5 LOS",
                            "olt_code": "OLT-MONH-01",
                            "pon_interface": "2/5",
                            "message": "PON port 2/5 optical signal lost"
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(zbx_resp.status(), StatusCode::ACCEPTED);
        let zbx_json: serde_json::Value =
            serde_json::from_slice(&zbx_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("json");
        assert_eq!(zbx_json["impact"]["affected_count"], 2);
        let parent_id = zbx_json["alert"]["incident_ticket_id"]
            .as_str()
            .expect("parent id")
            .to_string();

        // 2. Prometheus Alertmanager webhook for ODP outage
        let prom_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/webhooks/monitoring/prometheus")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "version": "4",
                            "alerts": [{
                                "status": "firing",
                                "fingerprint": "prom-odp-mh-1",
                                "labels": {
                                    "alertname": "OdpDown",
                                    "severity": "critical",
                                    "odp_code": "ODP-MONH-1"
                                },
                                "annotations": {
                                    "summary": "ODP-MONH-1 Down"
                                }
                            }]
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(prom_resp.status(), StatusCode::ACCEPTED);

        // 3. Auditor can read alerts (200) but cannot close parent incident (403)
        let aud_list = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/monitoring/alerts")
                    .header(header::AUTHORIZATION, &aud_bearer)
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(aud_list.status(), StatusCode::OK);

        let aud_close = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!(
                        "/api/v1/ticketing/tickets/{parent_id}/close-parent"
                    ))
                    .header(header::AUTHORIZATION, &aud_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({ "resolution_note": "Blocked" }).to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(aud_close.status(), StatusCode::FORBIDDEN);

        // 4. NOC links child tickets and closes Parent Incident -> cascades children + dispatches to real NATS JetStream
        let link_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/ticketing/tickets/{parent_id}/children"))
                    .header(header::AUTHORIZATION, &noc_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({ "child_ticket_ids": child_ids }).to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(link_resp.status(), StatusCode::OK);

        let close_resp = build_router(state)
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!(
                        "/api/v1/ticketing/tickets/{parent_id}/close-parent"
                    ))
                    .header(header::AUTHORIZATION, &noc_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "resolution_note": "Kabel distribusi PON 2/5 telah diperbaiki"
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(close_resp.status(), StatusCode::OK);
        let close_json: serde_json::Value = serde_json::from_slice(
            &close_resp
                .into_body()
                .collect()
                .await
                .expect("b")
                .to_bytes(),
        )
        .expect("json");
        assert_eq!(close_json["notifications_queued"], 2);

        // 5. Dispatch outbox to real NATS JetStream and confirm publication
        let nats_url =
            std::env::var("NATS_URL").unwrap_or_else(|_| "nats://127.0.0.1:4222".to_string());
        let bus = JetStreamBus::connect(&nats_url).await.expect("nats");
        bus.ensure_stream("TELCORE_PLATFORM", vec!["telcore.platform.>".to_string()])
            .await
            .expect("stream");
        let dispatcher = outbox_dispatcher::OutboxDispatcher::new(
            pool.clone(),
            telcore_core::OutboxRetryPolicy::default(),
        );
        let report = dispatcher
            .dispatch_once(&bus, Utc::now(), 50)
            .await
            .expect("dispatch");
        assert!(report.published >= 1);
    }

    #[sqlx::test(migrations = "../../crates/db/migrations")]
    async fn customer_portal_self_service_and_anti_idor_security_http(pool: PgPool) {
        let jwt = JwtService::new(
            SecretString::new("portal-test-secret-0123456789abcdef-long-key".to_string()).unwrap(),
            900,
        )
        .expect("jwt");
        let state = AppState::with_default_limiter(
            Some(pool.clone()),
            None,
            test_metrics_handle(),
            Some(jwt),
        );
        let app = build_router(state);

        let branch_id: Uuid = sqlx::query_scalar(
            "INSERT INTO branches (code, name) VALUES ('MDN', 'Medan') RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .expect("branch");

        let pkg_50: Uuid = sqlx::query_scalar(
            r#"
            INSERT INTO service_packages (code, name, download_mbps, upload_mbps, otc_amount, mrc_amount, sla_tier, radius_profile)
            VALUES ('PORTAL-50', 'Home 50 Mbps', 50, 25, 100000, 280000, 'silver', 'home-50')
            RETURNING id
            "#,
        )
        .fetch_one(&pool)
        .await
        .expect("pkg50");

        let pkg_100: Uuid = sqlx::query_scalar(
            r#"
            INSERT INTO service_packages (code, name, download_mbps, upload_mbps, otc_amount, mrc_amount, sla_tier, radius_profile)
            VALUES ('PORTAL-100', 'Home 100 Mbps', 100, 50, 100000, 450000, 'gold', 'home-100')
            RETURNING id
            "#,
        )
        .fetch_one(&pool)
        .await
        .expect("pkg100");

        let pw_hash =
            telcore_core::hash_password(&SecretString::new("PortalPass!123".to_string()).unwrap())
                .expect("hash");

        // Seed Customer Alice (portal user) and Customer Bob (victim of IDOR attempts)
        async fn seed_portal_customer(
            pool: &PgPool,
            tag: &str,
            pw_hash: &str,
            branch_id: Uuid,
            pkg_id: Uuid,
        ) -> (String, Uuid, Uuid, Uuid, Uuid) {
            let username = format!("cust_{tag}");
            let user_id: Uuid = sqlx::query_scalar(
                r#"
                INSERT INTO users (username, email, password_hash, full_name, is_active, all_branches)
                VALUES ($1, $2, $3, $4, TRUE, FALSE)
                RETURNING id
                "#,
            )
            .bind(&username)
            .bind(format!("{username}@example.com"))
            .bind(pw_hash)
            .bind(format!("Pelanggan {tag}"))
            .fetch_one(pool)
            .await
            .expect("user");

            let customer_id: Uuid = sqlx::query_scalar(
                r#"
                INSERT INTO customers (customer_code, customer_type, full_name, phone, email, billing_address)
                VALUES ($1, 'residential', $2, $3, $4, 'Jl. Gatot Subroto No. 10')
                RETURNING id
                "#,
            )
            .bind(format!("CUST-P-{tag}"))
            .bind(format!("Pelanggan {tag}"))
            .bind(format!("0813000{tag}"))
            .bind(format!("{username}@example.com"))
            .fetch_one(pool)
            .await
            .expect("customer");

            telcore_db::customer_portal::bind_user_to_customer_portal(pool, user_id, customer_id)
                .await
                .expect("bind");

            let loc_id: Uuid = sqlx::query_scalar(
                "INSERT INTO customer_service_locations (customer_id, branch_id, site_label, installation_address) VALUES ($1, $2, 'Rumah', 'Jl. Gatot Subroto No. 10') RETURNING id",
            )
            .bind(customer_id)
            .bind(branch_id)
            .fetch_one(pool)
            .await
            .expect("loc");

            let sub_id: Uuid = sqlx::query_scalar(
                "INSERT INTO subscriptions (subscription_code, customer_id, service_location_id, package_id, status) VALUES ($1, $2, $3, $4, 'active') RETURNING id",
            )
            .bind(format!("SUB-P-{tag}"))
            .bind(customer_id)
            .bind(loc_id)
            .bind(pkg_id)
            .fetch_one(pool)
            .await
            .expect("sub");

            let inv_id: Uuid = sqlx::query_scalar(
                r#"
                INSERT INTO invoices (
                    invoice_number, subscription_id, customer_id, idempotency_key,
                    billing_model, billing_cycle_type, period_start, period_end,
                    issue_date, due_date, subtotal_amount, discount_amount, total_amount,
                    status, is_prorated, billable_days, cycle_days
                )
                VALUES (
                    $1, $2, $3, $4,
                    'prepaid', 'calendar_first', '2026-12-01', '2026-12-31',
                    '2026-12-01', '2026-12-10', 280000.0000, 0.0000, 310800.0000,
                    'issued', FALSE, 31, 31
                )
                RETURNING id
                "#,
            )
            .bind(format!("INV-P-202612-{tag}"))
            .bind(sub_id)
            .bind(customer_id)
            .bind(format!("idem-p-{tag}"))
            .fetch_one(pool)
            .await
            .expect("inv");

            sqlx::query(
                "INSERT INTO invoice_items (invoice_id, item_kind, description, quantity, unit_amount, line_amount) VALUES ($1, 'package_mrc', 'Home 50 Mbps', 1, 280000.0000, 280000.0000)",
            )
            .bind(inv_id)
            .execute(pool)
            .await
            .expect("item");

            let tkt_id: Uuid = sqlx::query_scalar(
                r#"
                INSERT INTO tickets (
                    ticket_number, ticket_type, category, subject, description,
                    status, impact, urgency, priority, branch_id, customer_id,
                    subscription_id, calendar_mode, response_target_minutes, resolution_target_minutes
                )
                VALUES ($1, 'incident', 'connectivity_down', $2, 'Modem LOS', 'new', 'medium', 'high', 'p2', $3, $4, $5, '24x7', 30, 240)
                RETURNING id
                "#,
            )
            .bind(format!("TKT-P-{tag}"))
            .bind(format!("Gangguan {tag}"))
            .bind(branch_id)
            .bind(customer_id)
            .bind(sub_id)
            .fetch_one(pool)
            .await
            .expect("tkt");

            sqlx::query("INSERT INTO ticket_comments (ticket_id, visibility, body) VALUES ($1, 'internal', 'RAHASIA NOC')")
                .bind(tkt_id)
                .execute(pool)
                .await
                .expect("internal note");

            (username, customer_id, sub_id, inv_id, tkt_id)
        }

        let (alice_user, _alice_cust, alice_sub, alice_inv, alice_tkt) =
            seed_portal_customer(&pool, "alice", &pw_hash, branch_id, pkg_50).await;
        let (_bob_user, _bob_cust, bob_sub, bob_inv, bob_tkt) =
            seed_portal_customer(&pool, "bob", &pw_hash, branch_id, pkg_50).await;

        // Login as Alice
        let login_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/auth/login")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({ "identifier": alice_user, "password": "PortalPass!123" }).to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(login_resp.status(), StatusCode::OK);
        let login_json: serde_json::Value = serde_json::from_slice(
            &login_resp
                .into_body()
                .collect()
                .await
                .expect("b")
                .to_bytes(),
        )
        .expect("json");
        let alice_token = login_json["access_token"].as_str().expect("token");

        // 1. Alice accesses her own overview, PDF, VA/QRIS payment, ticket (internal note hidden), and upgrade
        let ov_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/portal/overview")
                    .header("authorization", format!("Bearer {alice_token}"))
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(ov_resp.status(), StatusCode::OK);
        let ov_json: serde_json::Value =
            serde_json::from_slice(&ov_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("json");
        assert_eq!(ov_json["subscriptions"].as_array().unwrap().len(), 1);
        assert_eq!(ov_json["subscriptions"][0]["connection_state"], "online");

        let pdf_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/portal/invoices/{alice_inv}/pdf"))
                    .header("authorization", format!("Bearer {alice_token}"))
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(pdf_resp.status(), StatusCode::OK);
        assert_eq!(
            pdf_resp
                .headers()
                .get("content-type")
                .and_then(|v| v.to_str().ok()),
            Some("application/pdf")
        );
        let pdf_bytes = pdf_resp.into_body().collect().await.expect("b").to_bytes();
        assert!(pdf_bytes.starts_with(b"%PDF-"));

        let pay_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/portal/invoices/{alice_inv}/pay"))
                    .header("authorization", format!("Bearer {alice_token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({ "channel": "qris" }).to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(pay_resp.status(), StatusCode::CREATED);

        let tkt_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/portal/tickets/{alice_tkt}"))
                    .header("authorization", format!("Bearer {alice_token}"))
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(tkt_resp.status(), StatusCode::OK);
        let tkt_json: serde_json::Value =
            serde_json::from_slice(&tkt_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("json");
        assert_eq!(tkt_json["comments"].as_array().unwrap().len(), 0);

        let upg_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/portal/subscriptions/{alice_sub}/upgrade"))
                    .header("authorization", format!("Bearer {alice_token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({ "target_package_id": pkg_100, "effective_mode": "next_cycle" })
                            .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(upg_resp.status(), StatusCode::CREATED);

        // 2. ANTI-IDOR SECURITY: Alice MUST receive 403 Forbidden on ALL of Bob's resources
        for (method, uri, body_opt) in [
            (
                "GET",
                format!("/api/v1/portal/invoices/{bob_inv}/pdf"),
                None,
            ),
            (
                "POST",
                format!("/api/v1/portal/invoices/{bob_inv}/pay"),
                Some(serde_json::json!({ "channel": "va_bca" }).to_string()),
            ),
            ("GET", format!("/api/v1/portal/tickets/{bob_tkt}"), None),
            (
                "POST",
                format!("/api/v1/portal/tickets/{bob_tkt}/comments"),
                Some(serde_json::json!({ "body": "IDOR attempt" }).to_string()),
            ),
            (
                "POST",
                "/api/v1/portal/tickets".to_string(),
                Some(
                    serde_json::json!({
                        "category": "slow_speed",
                        "subject": "IDOR",
                        "description": "Cross account",
                        "subscription_id": bob_sub
                    })
                    .to_string(),
                ),
            ),
            (
                "GET",
                format!("/api/v1/portal/subscriptions/{bob_sub}/upgrade-options"),
                None,
            ),
            (
                "POST",
                format!("/api/v1/portal/subscriptions/{bob_sub}/upgrade"),
                Some(serde_json::json!({ "target_package_id": pkg_100 }).to_string()),
            ),
        ] {
            let mut builder = Request::builder()
                .method(method)
                .uri(&uri)
                .header("authorization", format!("Bearer {alice_token}"));
            let req = if let Some(b) = body_opt {
                builder = builder.header("content-type", "application/json");
                builder.body(Body::from(b)).expect("req")
            } else {
                builder.body(Body::empty()).expect("req")
            };
            let resp = app.clone().oneshot(req).await.expect("resp");
            assert_eq!(
                resp.status(),
                StatusCode::FORBIDDEN,
                "anti-IDOR failed for {method} {uri}"
            );
        }

        // 3. RBAC ISOLATION: Customer portal token MUST receive 403 on internal staff endpoints
        for staff_uri in [
            "/api/v1/customers",
            "/api/v1/invoices",
            "/api/v1/ticketing/tickets",
        ] {
            let resp = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(staff_uri)
                        .header("authorization", format!("Bearer {alice_token}"))
                        .body(Body::empty())
                        .expect("req"),
                )
                .await
                .expect("resp");
            assert_eq!(
                resp.status(),
                StatusCode::FORBIDDEN,
                "customer_portal token leaked into staff route {staff_uri}"
            );
        }
    }

    #[sqlx::test(migrations = "../../crates/db/migrations")]
    async fn inventory_3way_matching_rma_reorder_alerts_opname_and_rbac_http_e2e(pool: PgPool) {
        use telcore_core::hash_password;

        let jwt = test_jwt_service();
        let state = AppState::with_default_limiter(
            Some(pool.clone()),
            None,
            test_metrics_handle(),
            Some(jwt),
        );
        let app = build_router(state.clone());

        let wh_hash = hash_password(&SecretString::new("Secret123!").expect("pw")).expect("hash");
        let aud_hash = hash_password(&SecretString::new("Secret123!").expect("pw")).expect("hash");

        AuthRepo::create_user(
            &pool,
            CreateUserInput {
                username: "wh_adv_user".to_string(),
                email: "wh_adv@telcore.local".to_string(),
                password_hash: wh_hash,
                full_name: "Warehouse Procurement Adv".to_string(),
                all_branches: true,
                role_slugs: vec!["warehouse_procurement".to_string()],
                branch_ids: vec![],
            },
        )
        .await
        .expect("wh user");
        AuthRepo::create_user(
            &pool,
            CreateUserInput {
                username: "aud_adv_user".to_string(),
                email: "aud_adv@telcore.local".to_string(),
                password_hash: aud_hash,
                full_name: "Auditor Adv".to_string(),
                all_branches: true,
                role_slugs: vec!["auditor".to_string()],
                branch_ids: vec![],
            },
        )
        .await
        .expect("auditor");

        let login = |identifier: &'static str, password: &'static str| {
            let st = state.clone();
            async move {
                let resp = build_router(st)
                    .oneshot(
                        Request::builder()
                            .method("POST")
                            .uri("/api/v1/auth/login")
                            .header(header::CONTENT_TYPE, "application/json")
                            .body(Body::from(format!(
                                r#"{{"identifier":"{identifier}","password":"{password}"}}"#
                            )))
                            .expect("req"),
                    )
                    .await
                    .expect("resp");
                assert_eq!(resp.status(), StatusCode::OK);
                let body: serde_json::Value = serde_json::from_slice(
                    &resp.into_body().collect().await.expect("b").to_bytes(),
                )
                .expect("json");
                body["access_token"].as_str().expect("token").to_string()
            }
        };

        let wh_token = login("wh_adv_user", "Secret123!").await;
        let aud_token = login("aud_adv_user", "Secret123!").await;

        // Seed warehouse, item, PR -> PO -> GR via HTTP
        let wh_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/inventory/warehouses")
                    .header("authorization", format!("Bearer {wh_token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "code": "WH-ADV-01",
                            "name": "Gudang Pusat Adv",
                            "warehouse_kind": "central"
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(wh_resp.status(), StatusCode::CREATED);
        let wh_json: serde_json::Value =
            serde_json::from_slice(&wh_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("json");
        let wh_id = Uuid::parse_str(wh_json["id"].as_str().expect("id")).expect("uuid");

        let item_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/inventory/items")
                    .header("authorization", format!("Bearer {wh_token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "sku": "ONT-ADV-ZTE",
                            "name": "ONT ZTE F670L",
                            "item_kind": "serialized",
                            "category": "ont",
                            "uom": "unit",
                            "standard_unit_cost": "350000"
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(item_resp.status(), StatusCode::CREATED);
        let item_json: serde_json::Value =
            serde_json::from_slice(&item_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("json");
        let item_id = Uuid::parse_str(item_json["id"].as_str().expect("id")).expect("uuid");

        // Create PR -> approve -> PO -> GR (2 units)
        let pr_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/procurement/purchase-requests")
                    .header("authorization", format!("Bearer {wh_token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "target_warehouse_id": wh_id,
                            "item_id": item_id,
                            "requested_qty": "2",
                            "estimated_unit_cost": "350000"
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(pr_resp.status(), StatusCode::CREATED);
        let pr_json: serde_json::Value =
            serde_json::from_slice(&pr_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("json");
        let pr_id = Uuid::parse_str(pr_json["id"].as_str().expect("id")).expect("uuid");

        for st in ["submitted", "approved"] {
            let app_pr = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri(format!(
                            "/api/v1/procurement/purchase-requests/{pr_id}/transition"
                        ))
                        .header("authorization", format!("Bearer {wh_token}"))
                        .header("content-type", "application/json")
                        .body(Body::from(
                            serde_json::json!({ "to_status": st }).to_string(),
                        ))
                        .expect("req"),
                )
                .await
                .expect("resp");
            assert_eq!(app_pr.status(), StatusCode::OK);
        }

        let po_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/procurement/purchase-orders")
                    .header("authorization", format!("Bearer {wh_token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "purchase_request_id": pr_id,
                            "vendor_name": "PT Distribusi Fiber",
                            "unit_cost": "350000"
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(po_resp.status(), StatusCode::CREATED);
        let po_json: serde_json::Value =
            serde_json::from_slice(&po_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("json");
        let po_id = Uuid::parse_str(po_json["id"].as_str().expect("id")).expect("uuid");

        let gr_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/procurement/goods-receipts")
                    .header("authorization", format!("Bearer {wh_token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "purchase_order_id": po_id,
                            "received_qty": "2",
                            "serials": [
                                { "serial_number": "ZTE-HTTP-001", "mac_address": "AA:BB:CC:11:22:01" },
                                { "serial_number": "ZTE-HTTP-002", "mac_address": "AA:BB:CC:11:22:02" }
                            ]
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(gr_resp.status(), StatusCode::CREATED);

        // 1. RBAC: auditor forbidden on POST vendor-bills
        let aud_forbid = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/procurement/vendor-bills")
                    .header("authorization", format!("Bearer {aud_token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "bill_number": "BILL-AUD-01",
                            "purchase_order_id": po_id,
                            "billed_qty": "2",
                            "billed_unit_cost": "350000"
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(aud_forbid.status(), StatusCode::FORBIDDEN);

        // 2. 3-Way Matching: price mismatch -> needs_review, then review -> approved
        let bill_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/procurement/vendor-bills")
                    .header("authorization", format!("Bearer {wh_token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "bill_number": "BILL-ADV-001",
                            "purchase_order_id": po_id,
                            "billed_qty": "2",
                            "billed_unit_cost": "390000",
                            "price_tolerance_percent": "2"
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(bill_resp.status(), StatusCode::CREATED);
        let bill_json: serde_json::Value =
            serde_json::from_slice(&bill_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("json");
        assert_eq!(bill_json["match_status"], "needs_review");
        let bill_id = Uuid::parse_str(bill_json["id"].as_str().expect("id")).expect("uuid");

        let rev_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/procurement/vendor-bills/{bill_id}/review"))
                    .header("authorization", format!("Bearer {wh_token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "approve": true,
                            "review_notes": "Disetujui Finance karena kurs"
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(rev_resp.status(), StatusCode::OK);
        let rev_json: serde_json::Value =
            serde_json::from_slice(&rev_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("json");
        assert_eq!(rev_json["match_status"], "approved_for_payment");

        // Auditor CAN read vendor price history
        let hist_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/v1/procurement/vendor-price-history?item_id={item_id}"
                    ))
                    .header("authorization", format!("Bearer {aud_token}"))
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(hist_resp.status(), StatusCode::OK);
        let hist_json: serde_json::Value =
            serde_json::from_slice(&hist_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("json");
        assert_eq!(hist_json.as_array().expect("arr").len(), 1);

        // 3. Warranty + RMA lifecycle
        let device_id: Uuid = sqlx::query_scalar!(
            "SELECT id FROM serialized_devices WHERE serial_number = 'ZTE-HTTP-001'"
        )
        .fetch_one(&pool)
        .await
        .expect("dev");

        let war_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/inventory/devices/{device_id}/warranty"))
                    .header("authorization", format!("Bearer {wh_token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "warranty_start_date": "2026-01-01",
                            "warranty_end_date": "2028-12-31",
                            "manufacturer_name": "ZTE",
                            "distributor_name": "PT Distribusi Fiber"
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(war_resp.status(), StatusCode::OK);

        let rma_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/inventory/rma")
                    .header("authorization", format!("Bearer {wh_token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "serialized_device_id": device_id,
                            "fault_description": "PON LOS permanen"
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(rma_resp.status(), StatusCode::CREATED);
        let rma_json: serde_json::Value =
            serde_json::from_slice(&rma_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("json");
        let rma_id = Uuid::parse_str(rma_json["id"].as_str().expect("id")).expect("uuid");

        for (st, rep_sn) in [
            ("shipped_to_distributor", None),
            ("replacement_received", Some("ZTE-HTTP-REPL-001")),
        ] {
            let tr = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri(format!("/api/v1/inventory/rma/{rma_id}/transition"))
                        .header("authorization", format!("Bearer {wh_token}"))
                        .header("content-type", "application/json")
                        .body(Body::from(
                            serde_json::json!({
                                "to_status": st,
                                "replacement_serial_number": rep_sn
                            })
                            .to_string(),
                        ))
                        .expect("req"),
                )
                .await
                .expect("resp");
            assert_eq!(tr.status(), StatusCode::OK);
        }

        // 4. Reorder Policy + Alert Evaluation + NATS JetStream Outbox Dispatch
        let pol_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/inventory/reorder-policies")
                    .header("authorization", format!("Bearer {wh_token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "warehouse_id": wh_id,
                            "item_id": item_id,
                            "min_stock_qty": "5",
                            "reorder_qty": "20"
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(pol_resp.status(), StatusCode::OK);

        let eval_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/inventory/reorder-alerts/evaluate")
                    .header("authorization", format!("Bearer {wh_token}"))
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(eval_resp.status(), StatusCode::OK);
        let eval_json: serde_json::Value =
            serde_json::from_slice(&eval_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("json");
        assert_eq!(eval_json.as_array().expect("arr").len(), 1);

        let alerts_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/inventory/reorder-alerts?status=open")
                    .header("authorization", format!("Bearer {aud_token}"))
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(alerts_resp.status(), StatusCode::OK);

        // Dispatch outbox to real NATS JetStream
        let nats_url =
            std::env::var("NATS_URL").unwrap_or_else(|_| "nats://127.0.0.1:4222".to_string());
        let bus = JetStreamBus::connect(&nats_url).await.expect("nats");
        bus.ensure_stream("TELCORE_PLATFORM", vec!["telcore.platform.>".to_string()])
            .await
            .expect("stream");
        let dispatcher = outbox_dispatcher::OutboxDispatcher::new(
            pool.clone(),
            telcore_core::OutboxRetryPolicy::default(),
        );
        let report = dispatcher
            .dispatch_once(&bus, Utc::now(), 50)
            .await
            .expect("dispatch");
        assert!(report.published >= 1);

        // 5. Barcode Stock Opname with shortage -> balanced adjustment journal
        let op_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/inventory/stock-opname")
                    .header("authorization", format!("Bearer {wh_token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "warehouse_id": wh_id,
                            "notes": "Opname bulanan gudang pusat",
                            "lines": [
                                {
                                    "item_id": item_id,
                                    "scanned_barcodes": ["ZTE-HTTP-002"],
                                    "counted_qty": "1"
                                }
                            ]
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(op_resp.status(), StatusCode::CREATED);
        let op_json: serde_json::Value =
            serde_json::from_slice(&op_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("json");
        assert!(op_json["journal_entry_id"].is_string());
    }

    #[sqlx::test(migrations = "../../crates/db/migrations")]
    async fn totp_2fa_login_challenge_recovery_oidc_sso_and_session_revocation_http(pool: PgPool) {
        use telcore_core::{encode_oidc_hs256_token, generate_totp_code, OidcIdTokenClaims};

        let bid_jkt = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO branches (id, code, name, is_active) VALUES ($1, 'SSO1', 'Jakarta SSO', true)",
        )
        .bind(bid_jkt)
        .execute(&pool)
        .await
        .expect("branch");

        let pw_hash =
            telcore_core::hash_password(&SecretString::new("Admin2fa#2026".to_string()).unwrap())
                .expect("hash");
        let admin = AuthRepo::create_user(
            &pool,
            telcore_db::auth::CreateUserInput {
                username: "admin_2fa_http".into(),
                email: "admin_2fa_http@telcore.local".into(),
                password_hash: pw_hash.clone(),
                full_name: "Admin 2FA".into(),
                role_slugs: vec!["super_admin".into()],
                branch_ids: vec![],
                all_branches: true,
            },
        )
        .await
        .expect("admin");

        let auditor = AuthRepo::create_user(
            &pool,
            telcore_db::auth::CreateUserInput {
                username: "aud_sso_http".into(),
                email: "aud_sso_http@telcore.local".into(),
                password_hash: pw_hash,
                full_name: "Auditor SSO".into(),
                role_slugs: vec!["auditor".into()],
                branch_ids: vec![bid_jkt],
                all_branches: false,
            },
        )
        .await
        .expect("auditor");

        let jwt = JwtService::new(
            SecretString::new("super-long-test-jwt-secret-for-issue-23-mfa-sso".to_string())
                .unwrap(),
            900,
        )
        .expect("jwt");
        let state = AppState::with_default_limiter(
            Some(pool.clone()),
            None,
            test_metrics_handle(),
            Some(jwt),
        );

        // 1. Initial password login for super_admin flags mfa_enrollment_required = true
        let login_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/auth/login")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "identifier": admin.username,
                            "password": "Admin2fa#2026"
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(login_resp.status(), StatusCode::OK);
        let initial_tok: TokenResponse = serde_json::from_slice(
            &login_resp
                .into_body()
                .collect()
                .await
                .expect("b")
                .to_bytes(),
        )
        .expect("tok");
        assert!(initial_tok.mfa_enrollment_required);
        let admin_bearer = format!("Bearer {}", initial_tok.access_token);

        // 2. Enroll TOTP and confirm with live RFC 6238 code
        let enroll_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/auth/2fa/enroll")
                    .header(header::AUTHORIZATION, &admin_bearer)
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(enroll_resp.status(), StatusCode::CREATED);
        let enroll_json: serde_json::Value = serde_json::from_slice(
            &enroll_resp
                .into_body()
                .collect()
                .await
                .expect("b")
                .to_bytes(),
        )
        .expect("json");
        let secret_b32 = enroll_json["secret_base32"].as_str().expect("secret");
        let recovery_codes: Vec<String> = enroll_json["recovery_codes"]
            .as_array()
            .expect("codes")
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        assert_eq!(recovery_codes.len(), 8);

        let totp_code = generate_totp_code(
            &SecretString::new(secret_b32.to_string()).unwrap(),
            Utc::now().timestamp(),
            30,
            6,
        )
        .expect("totp");

        let confirm_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/auth/2fa/confirm")
                    .header(header::AUTHORIZATION, &admin_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({ "totp_code": totp_code }).to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(confirm_resp.status(), StatusCode::OK);

        // 3. Subsequent password login now returns mfa_required challenge (not access_token)
        let challenge_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/auth/login")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "identifier": admin.username,
                            "password": "Admin2fa#2026"
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(challenge_resp.status(), StatusCode::OK);
        let challenge_json: serde_json::Value = serde_json::from_slice(
            &challenge_resp
                .into_body()
                .collect()
                .await
                .expect("b")
                .to_bytes(),
        )
        .expect("json");
        assert_eq!(challenge_json["mfa_required"], true);
        let challenge_token = challenge_json["mfa_challenge_token"]
            .as_str()
            .expect("challenge token");

        // 4. Verify challenge using encrypted recovery code -> issues full access token
        let verify_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/auth/2fa/verify")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "mfa_challenge_token": challenge_token,
                            "recovery_code": recovery_codes[0]
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(verify_resp.status(), StatusCode::OK);
        let verified_tok: TokenResponse = serde_json::from_slice(
            &verify_resp
                .into_body()
                .collect()
                .await
                .expect("b")
                .to_bytes(),
        )
        .expect("tok");
        let verified_bearer = format!("Bearer {}", verified_tok.access_token);

        // 5. Mandatory 2FA policy blocks disabling 2FA for super_admin without force override
        let blocked_disable = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/auth/2fa/disable")
                    .header(header::AUTHORIZATION, &verified_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({ "recovery_code": recovery_codes[1] }).to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(blocked_disable.status(), StatusCode::FORBIDDEN);

        // 6. Auditor cannot manage SSO providers (403)
        let aud_login = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/auth/login")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "identifier": auditor.username,
                            "password": "Admin2fa#2026"
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        let aud_tok: TokenResponse =
            serde_json::from_slice(&aud_login.into_body().collect().await.expect("b").to_bytes())
                .expect("tok");
        assert!(!aud_tok.mfa_enrollment_required);

        let aud_sso = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/auth/sso/providers")
                    .header(
                        header::AUTHORIZATION,
                        format!("Bearer {}", aud_tok.access_token),
                    )
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "provider_slug": "google_workspace",
                            "display_name": "Google Workspace",
                            "issuer": "https://accounts.google.com",
                            "client_id": "client-1",
                            "hosted_domain": "telcore.co.id",
                            "signing_alg": "HS256",
                            "verification_key": "secret-1234567890"
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(aud_sso.status(), StatusCode::FORBIDDEN);

        // 7. Super Admin registers Google Workspace OIDC provider & group -> role/branch mapping
        let oidc_secret = "google-workspace-http-secret-0123456789";
        let create_prov = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/auth/sso/providers")
                    .header(header::AUTHORIZATION, &verified_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "provider_slug": "google_workspace",
                            "display_name": "Google Workspace Telcore",
                            "issuer": "https://accounts.google.com",
                            "client_id": "telcore-sso-client",
                            "hosted_domain": "telcore.co.id",
                            "signing_alg": "HS256",
                            "verification_key": oidc_secret
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(create_prov.status(), StatusCode::CREATED);

        let create_map = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/auth/sso/mappings")
                    .header(header::AUTHORIZATION, &verified_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "provider_slug": "google_workspace",
                            "match_type": "group",
                            "match_value": "noc-team@telcore.co.id",
                            "role_slug": "noc_engineer",
                            "branch_id": bid_jkt,
                            "all_branches": false
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(create_map.status(), StatusCode::CREATED);

        // 8. OIDC SSO callback logs in user, maps RBAC role & branch, and flags mandatory 2FA
        let claims = OidcIdTokenClaims {
            iss: "https://accounts.google.com".into(),
            sub: "gws-noc-001".into(),
            aud: "telcore-sso-client".into(),
            exp: (Utc::now().timestamp() + 600) as usize,
            email: "budi.noc@telcore.co.id".into(),
            email_verified: true,
            name: Some("Budi NOC".into()),
            hd: Some("telcore.co.id".into()),
            groups: vec!["noc-team@telcore.co.id".into()],
        };
        let id_token = encode_oidc_hs256_token(&claims, oidc_secret).expect("id_token");
        let sso_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/auth/sso/oidc/callback")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "provider_slug": "google_workspace",
                            "id_token": id_token
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(sso_resp.status(), StatusCode::OK);
        let sso_tok: TokenResponse =
            serde_json::from_slice(&sso_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("tok");
        assert!(sso_tok.mfa_enrollment_required);

        let me_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/auth/me")
                    .header(
                        header::AUTHORIZATION,
                        format!("Bearer {}", sso_tok.access_token),
                    )
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(me_resp.status(), StatusCode::OK);
        let me_json: serde_json::Value =
            serde_json::from_slice(&me_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("me");
        assert_eq!(me_json["roles"], serde_json::json!(["noc_engineer"]));
        assert_eq!(me_json["branch_ids"], serde_json::json!([bid_jkt]));

        // 9. Force-disabling 2FA revokes all active sessions for admin
        let disable_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/auth/2fa/disable")
                    .header(header::AUTHORIZATION, &verified_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "recovery_code": recovery_codes[1],
                            "force": true
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(disable_resp.status(), StatusCode::OK);
        let disable_json: serde_json::Value = serde_json::from_slice(
            &disable_resp
                .into_body()
                .collect()
                .await
                .expect("b")
                .to_bytes(),
        )
        .expect("disable");
        assert!(disable_json["revoked_sessions"].as_u64().unwrap_or(0) >= 1);

        // Previous verified bearer token is now immediately rejected (401 session revoked)
        let revoked_check = build_router(state)
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/auth/me")
                    .header(header::AUTHORIZATION, &verified_bearer)
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(revoked_check.status(), StatusCode::UNAUTHORIZED);

        // 10. Audit logs capture full 2FA + SSO lifecycle
        let actions: Vec<String> =
            sqlx::query_scalar("SELECT DISTINCT action FROM audit_logs WHERE action LIKE 'auth.%'")
                .fetch_all(&pool)
                .await
                .expect("audit actions");
        for expected in [
            "auth.2fa_enrolled",
            "auth.2fa_enabled",
            "auth.login_mfa_challenge",
            "auth.2fa_verified",
            "auth.sso_provider_created",
            "auth.sso_mapping_created",
            "auth.sso_login",
            "auth.2fa_disabled",
        ] {
            assert!(
                actions.iter().any(|a| a == expected),
                "missing audit action {expected}; got {actions:?}"
            );
        }
    }

    #[sqlx::test(migrations = "../../crates/db/migrations")]
    async fn platform_multi_entity_approval_api_keys_and_webhooks_http_e2e(pool: PgPool) {
        let pw_hash =
            telcore_core::hash_password(&SecretString::new("SuperPass123!".to_string()).unwrap())
                .expect("hash");
        let _admin = AuthRepo::create_user(
            &pool,
            telcore_db::auth::CreateUserInput {
                username: "plat_admin".into(),
                email: "plat_admin@telcore.local".into(),
                password_hash: pw_hash,
                full_name: "Platform Admin".into(),
                role_slugs: vec!["super_admin".into()],
                branch_ids: vec![],
                all_branches: true,
            },
        )
        .await
        .expect("admin");

        let jwt = JwtService::new(
            SecretString::new("super-long-test-jwt-secret-for-issue-28-platform".to_string())
                .unwrap(),
            900,
        )
        .expect("jwt");
        let state = AppState::with_default_limiter(
            Some(pool.clone()),
            None,
            test_metrics_handle(),
            Some(jwt),
        );

        let login_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/auth/login")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        r#"{"identifier":"plat_admin","password":"SuperPass123!"}"#,
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(login_resp.status(), StatusCode::OK);
        let login_json: serde_json::Value = serde_json::from_slice(
            &login_resp
                .into_body()
                .collect()
                .await
                .expect("b")
                .to_bytes(),
        )
        .expect("login");
        let token = login_json["access_token"].as_str().expect("access_token");
        let bearer = format!("Bearer {token}");

        // 1. Create two isolated legal entities (subsidiary + reseller)
        let ent_a_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/platform/entities")
                    .header(header::AUTHORIZATION, &bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "code": "SUB-JKT",
                            "name": "PT Telcore Jakarta",
                            "entity_kind": "subsidiary",
                            "npwp": "01.333.444.5-011.000",
                            "tax_address": "Jakarta Selatan",
                            "invoice_prefix": "JKT"
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(ent_a_resp.status(), StatusCode::CREATED);
        let ent_a: serde_json::Value = serde_json::from_slice(
            &ent_a_resp
                .into_body()
                .collect()
                .await
                .expect("b")
                .to_bytes(),
        )
        .expect("ent_a");
        let ent_a_id = ent_a["id"].as_str().expect("id");

        let ent_b_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/platform/entities")
                    .header(header::AUTHORIZATION, &bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "code": "RES-MDN",
                            "name": "CV Mitra Medan",
                            "entity_kind": "reseller",
                            "npwp": "02.666.777.8-022.000",
                            "tax_address": "Medan Tembung",
                            "invoice_prefix": "MDN"
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(ent_b_resp.status(), StatusCode::CREATED);
        let ent_b: serde_json::Value = serde_json::from_slice(
            &ent_b_resp
                .into_body()
                .collect()
                .await
                .expect("b")
                .to_bytes(),
        )
        .expect("ent_b");
        let ent_b_id = ent_b["id"].as_str().expect("id");

        // Allocate isolated invoice numbers per entity
        let inv_a_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!(
                        "/api/v1/platform/entities/{ent_a_id}/invoice-number"
                    ))
                    .header(header::AUTHORIZATION, &bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"period_ym":"202612"}"#))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(inv_a_resp.status(), StatusCode::CREATED);
        let inv_a: serde_json::Value = serde_json::from_slice(
            &inv_a_resp
                .into_body()
                .collect()
                .await
                .expect("b")
                .to_bytes(),
        )
        .expect("inv_a");
        assert_eq!(inv_a["invoice_number"], "INV-JKT-202612-000001");

        let inv_b_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!(
                        "/api/v1/platform/entities/{ent_b_id}/invoice-number"
                    ))
                    .header(header::AUTHORIZATION, &bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"period_ym":"202612"}"#))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(inv_b_resp.status(), StatusCode::CREATED);
        let inv_b: serde_json::Value = serde_json::from_slice(
            &inv_b_resp
                .into_body()
                .collect()
                .await
                .expect("b")
                .to_bytes(),
        )
        .expect("inv_b");
        assert_eq!(inv_b["invoice_number"], "INV-MDN-202612-000001");

        // Tax report endpoint returns isolated NPWP
        let tax_a_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/platform/entities/{ent_a_id}/tax-report"))
                    .header(header::AUTHORIZATION, &bearer)
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(tax_a_resp.status(), StatusCode::OK);
        let tax_a: serde_json::Value = serde_json::from_slice(
            &tax_a_resp
                .into_body()
                .collect()
                .await
                .expect("b")
                .to_bytes(),
        )
        .expect("tax_a");
        assert_eq!(tax_a["npwp"], "013334445011000");

        // 2. Custom Approval Workflow Builder -> submit & decide multi-step
        let wf_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/platform/approval-workflows")
                    .header(header::AUTHORIZATION, &bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "legal_entity_id": ent_a_id,
                            "name": "PO Nominal Tinggi",
                            "resource_type": "purchase_order",
                            "steps": [
                                {"step_order": 1, "approver_role": "branch_manager", "min_threshold": "10000000", "max_threshold": null},
                                {"step_order": 2, "approver_role": "finance_director", "min_threshold": "50000000", "max_threshold": null}
                            ]
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(wf_resp.status(), StatusCode::CREATED);
        let wf: serde_json::Value =
            serde_json::from_slice(&wf_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("wf");
        let wf_id = wf["id"].as_str().expect("wf_id");

        let req_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/platform/approval-requests")
                    .header(header::AUTHORIZATION, &bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "legal_entity_id": ent_a_id,
                            "workflow_id": wf_id,
                            "resource_id": Uuid::new_v4(),
                            "metric_value": "75000000"
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(req_resp.status(), StatusCode::CREATED);
        let ap_req: serde_json::Value =
            serde_json::from_slice(&req_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("ap_req");
        assert_eq!(ap_req["status"], "pending");
        assert_eq!(ap_req["total_steps"], 2);
        let ap_req_id = ap_req["id"].as_str().expect("ap_req_id");

        for role in ["branch_manager", "finance_director"] {
            let dec_resp = build_router(state.clone())
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri(format!(
                            "/api/v1/platform/approval-requests/{ap_req_id}/decide"
                        ))
                        .header(header::AUTHORIZATION, &bearer)
                        .header(header::CONTENT_TYPE, "application/json")
                        .body(Body::from(
                            serde_json::json!({"approve": true, "actor_role": role}).to_string(),
                        ))
                        .expect("req"),
                )
                .await
                .expect("resp");
            assert_eq!(dec_resp.status(), StatusCode::OK);
        }

        // 3. Public OpenAPI 3.1 spec + Public API Key (X-API-Key) + revocation
        let openapi_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/public/v1/openapi.json")
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(openapi_resp.status(), StatusCode::OK);
        let spec: serde_json::Value = serde_json::from_slice(
            &openapi_resp
                .into_body()
                .collect()
                .await
                .expect("b")
                .to_bytes(),
        )
        .expect("spec");
        assert_eq!(spec["openapi"], "3.1.0");

        let key_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/platform/api-keys")
                    .header(header::AUTHORIZATION, &bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "legal_entity_id": ent_a_id,
                            "name": "ERP Connector",
                            "scopes": ["customers:read", "invoices:read"]
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(key_resp.status(), StatusCode::CREATED);
        let created_key: serde_json::Value =
            serde_json::from_slice(&key_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("key");
        let plaintext_key = created_key["plaintext_key"]
            .as_str()
            .expect("plaintext_key");
        let key_id = created_key["id"].as_str().expect("key_id");

        let status_ok = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/public/v1/status")
                    .header("X-API-Key", plaintext_key)
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(status_ok.status(), StatusCode::OK);

        let revoke_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/platform/api-keys/{key_id}/revoke"))
                    .header(header::AUTHORIZATION, &bearer)
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(revoke_resp.status(), StatusCode::OK);

        let status_revoked = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/public/v1/status")
                    .header("X-API-Key", plaintext_key)
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(status_revoked.status(), StatusCode::UNAUTHORIZED);

        // 4. Outbound Webhooks: subscribe, dispatch, fail with retry backoff, succeed, inspect logs
        let sub_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/platform/webhooks")
                    .header(header::AUTHORIZATION, &bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "legal_entity_id": ent_a_id,
                            "name": "ERP Webhook",
                            "target_url": "https://erp.example.com/webhooks/telcore",
                            "event_types": ["invoice.paid"],
                            "signing_secret": "whsec_http_e2e_secret_123",
                            "max_attempts": 3
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(sub_resp.status(), StatusCode::CREATED);
        let sub: serde_json::Value =
            serde_json::from_slice(&sub_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("sub");
        let sub_id = sub["id"].as_str().expect("sub_id");

        let disp_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/platform/webhooks/dispatch-event")
                    .header(header::AUTHORIZATION, &bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "legal_entity_id": ent_a_id,
                            "event_type": "invoice.paid",
                            "payload": {"invoice_number": "INV-JKT-202612-000001"}
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(disp_resp.status(), StatusCode::CREATED);
        let deliveries: serde_json::Value =
            serde_json::from_slice(&disp_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("deliveries");
        let del_id = deliveries[0]["id"].as_str().expect("del_id");

        let retry_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!(
                        "/api/v1/platform/webhooks/deliveries/{del_id}/attempt"
                    ))
                    .header(header::AUTHORIZATION, &bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        r#"{"http_status":503,"error_message":"service unavailable"}"#,
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(retry_resp.status(), StatusCode::OK);
        let retried: serde_json::Value = serde_json::from_slice(
            &retry_resp
                .into_body()
                .collect()
                .await
                .expect("b")
                .to_bytes(),
        )
        .expect("retried");
        assert_eq!(retried["status"], "retrying");

        let logs_resp = build_router(state)
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/platform/webhooks/{sub_id}/deliveries"))
                    .header(header::AUTHORIZATION, &bearer)
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(logs_resp.status(), StatusCode::OK);
        let logs: serde_json::Value =
            serde_json::from_slice(&logs_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("logs");
        assert_eq!(logs.as_array().expect("arr").len(), 1);
        assert_eq!(logs[0]["attempts"], 1);
    }

    #[sqlx::test(migrations = "../../crates/db/migrations")]
    async fn b2b_crm_quotation_promo_expiry_and_bank_reconciliation_http_e2e(pool: PgPool) {
        let pw_hash =
            telcore_core::hash_password(&SecretString::new("SuperPass123!".to_string()).unwrap())
                .expect("hash");
        let _admin = AuthRepo::create_user(
            &pool,
            telcore_db::auth::CreateUserInput {
                username: "b2b_admin".into(),
                email: "b2b_admin@telcore.local".into(),
                password_hash: pw_hash,
                full_name: "B2B Admin".into(),
                role_slugs: vec!["super_admin".into()],
                branch_ids: vec![],
                all_branches: true,
            },
        )
        .await
        .expect("admin");

        let jwt = JwtService::new(
            SecretString::new("super-long-test-jwt-secret-for-issue-29-b2b-billing".to_string())
                .unwrap(),
            900,
        )
        .expect("jwt");
        let state = AppState::with_default_limiter(
            Some(pool.clone()),
            None,
            test_metrics_handle(),
            Some(jwt),
        );

        let login_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/auth/login")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        r#"{"identifier":"b2b_admin","password":"SuperPass123!"}"#,
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(login_resp.status(), StatusCode::OK);
        let login_json: serde_json::Value = serde_json::from_slice(
            &login_resp
                .into_body()
                .collect()
                .await
                .expect("b")
                .to_bytes(),
        )
        .expect("login");
        let bearer = format!("Bearer {}", login_json["access_token"].as_str().unwrap());

        let branch_id: Uuid = sqlx::query_scalar(
            "INSERT INTO branches (code, name, is_active) VALUES ('B2B-HTTP', 'B2B HTTP', true) RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .expect("branch");
        let cust_id: Uuid = sqlx::query_scalar(
            "INSERT INTO customers (customer_code, customer_type, full_name, phone, billing_address)
             VALUES ('CUST-HTTP-29', 'corporate', 'PT Global Net', '081299929', 'Jakarta') RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .expect("cust");
        let loc_id: Uuid = sqlx::query_scalar(
            "INSERT INTO customer_service_locations (customer_id, branch_id, site_label, installation_address)
             VALUES ($1, $2, 'HQ', 'Jakarta') RETURNING id",
        )
        .bind(cust_id)
        .bind(branch_id)
        .fetch_one(&pool)
        .await
        .expect("loc");
        let pkg_id: Uuid = sqlx::query_scalar(
            "INSERT INTO service_packages (code, name, download_mbps, upload_mbps, otc_amount, mrc_amount, sla_tier, radius_profile)
             VALUES ('PKG-HTTP-29', 'Fiber 100', 100, 100, 0, 1000000, 'gold', 'prof-100') RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .expect("pkg");
        let sub_id: Uuid = sqlx::query_scalar(
            "INSERT INTO subscriptions (subscription_code, customer_id, service_location_id, package_id, status)
             VALUES ('SUB-HTTP-29', $1, $2, $3, 'active') RETURNING id",
        )
        .bind(cust_id)
        .bind(loc_id)
        .bind(pkg_id)
        .fetch_one(&pool)
        .await
        .expect("sub");

        // 1. Quotation -> PDF -> 1-click contract conversion
        let q_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/b2b/quotations")
                    .header(header::AUTHORIZATION, &bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "quote_number": "QT-HTTP-29",
                            "customer_id": cust_id,
                            "currency": "USD",
                            "valid_until": "2026-12-31",
                            "items": [
                                {"description": "Dedicated 100M", "quantity": 1, "unit_price": "1000", "discount_percent": "10"}
                            ]
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(q_resp.status(), StatusCode::CREATED);
        let q_json: serde_json::Value =
            serde_json::from_slice(&q_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("q");
        let q_id = q_json["id"].as_str().unwrap();

        let pdf_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/b2b/quotations/{q_id}/pdf"))
                    .header(header::AUTHORIZATION, &bearer)
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(pdf_resp.status(), StatusCode::OK);
        let pdf_bytes = pdf_resp.into_body().collect().await.expect("b").to_bytes();
        assert!(pdf_bytes.starts_with(b"%PDF-1.4"));

        let conv_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/b2b/quotations/{q_id}/convert"))
                    .header(header::AUTHORIZATION, &bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        r#"{"contract_number":"CTR-HTTP-29","start_date":"2026-12-01","end_date":"2027-11-30"}"#,
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(conv_resp.status(), StatusCode::CREATED);

        // 2. Promo 50% 3 months -> month 4 auto-expires
        let promo_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/b2b/promos")
                    .header(header::AUTHORIZATION, &bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        r#"{"code":"HALF3M","name":"50% 3 Bulan","discount_percent":"50","duration_months":3,"min_amount":"0"}"#,
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(promo_resp.status(), StatusCode::CREATED);

        let assign_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/b2b/subscriptions/{sub_id}/promos"))
                    .header(header::AUTHORIZATION, &bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"promo_code":"HALF3M"}"#))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(assign_resp.status(), StatusCode::CREATED);
        let assign_json: serde_json::Value = serde_json::from_slice(
            &assign_resp
                .into_body()
                .collect()
                .await
                .expect("b")
                .to_bytes(),
        )
        .expect("assign");
        let sp_id = assign_json["subscription_promo_id"].as_str().unwrap();

        for expected_expired in [false, false, false, true] {
            let cyc_resp = build_router(state.clone())
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri(format!(
                            "/api/v1/b2b/subscription-promos/{sp_id}/apply-cycle"
                        ))
                        .header(header::AUTHORIZATION, &bearer)
                        .header(header::CONTENT_TYPE, "application/json")
                        .body(Body::from(r#"{"base_amount":"400000"}"#))
                        .expect("req"),
                )
                .await
                .expect("resp");
            assert_eq!(cyc_resp.status(), StatusCode::OK);
            let cyc_json: serde_json::Value = serde_json::from_slice(
                &cyc_resp.into_body().collect().await.expect("b").to_bytes(),
            )
            .expect("cyc");
            assert_eq!(cyc_json["application"]["expired"], expected_expired);
        }

        // 3. Bank statement CSV import matches open invoice & Finance confirms
        let inv_id: Uuid = sqlx::query_scalar(
            "INSERT INTO invoices (invoice_number, subscription_id, customer_id, idempotency_key,
             billing_model, billing_cycle_type, period_start, period_end, issue_date, due_date, currency,
             subtotal_amount, discount_amount, total_amount, billable_days, cycle_days, status)
             VALUES ('INV-HTTP-29-001', $1, $2, 'idem-http-29', 'postpaid', 'calendar_first',
             '2026-12-01', '2026-12-31', '2026-12-01', '2026-12-15', 'IDR', 1000000, 0, 1110000, 31, 31, 'issued')
             RETURNING id",
        )
        .bind(sub_id)
        .bind(cust_id)
        .fetch_one(&pool)
        .await
        .expect("inv");

        let imp_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/b2b/bank-statements/import")
                    .header(header::AUTHORIZATION, &bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "bank_name": "Mandiri",
                            "format": "csv",
                            "filename": "mandiri_dec.csv",
                            "raw_content": "date,amount,type,reference,description
2026-12-12,1110000,CR,INV-HTTP-29-001,Transfer PT Global Net
"
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(imp_resp.status(), StatusCode::CREATED);
        let imp_json: serde_json::Value =
            serde_json::from_slice(&imp_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("imp");
        assert_eq!(imp_json["matched_lines"], 1);
        assert_eq!(
            imp_json["lines"][0]["suggested_invoice_id"],
            inv_id.to_string()
        );
        let line_id = imp_json["lines"][0]["id"].as_str().unwrap();

        let confirm_resp = build_router(state)
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!(
                        "/api/v1/b2b/bank-statements/lines/{line_id}/confirm"
                    ))
                    .header(header::AUTHORIZATION, &bearer)
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(confirm_resp.status(), StatusCode::OK);
        let confirm_json: serde_json::Value = serde_json::from_slice(
            &confirm_resp
                .into_body()
                .collect()
                .await
                .expect("b")
                .to_bytes(),
        )
        .expect("confirm");
        assert_eq!(confirm_json["status"], "confirmed");
    }

    #[sqlx::test(migrations = "../../crates/db/migrations")]
    async fn ops_carrier_autodispatch_kb_offline_sync_and_csat_http_e2e(pool: PgPool) {
        let pw_hash =
            telcore_core::hash_password(&SecretString::new("SuperPass123!".to_string()).unwrap())
                .expect("hash");
        let admin = AuthRepo::create_user(
            &pool,
            telcore_db::auth::CreateUserInput {
                username: "ops_admin_30".into(),
                email: "ops_admin_30@telcore.local".into(),
                password_hash: pw_hash,
                full_name: "Ops Admin 30".into(),
                role_slugs: vec!["super_admin".into()],
                branch_ids: vec![],
                all_branches: true,
            },
        )
        .await
        .expect("admin");

        let jwt = JwtService::new(
            SecretString::new("super-long-test-jwt-secret-for-issue-30-ops-advanced".to_string())
                .unwrap(),
            900,
        )
        .expect("jwt");
        let state = AppState::with_default_limiter(
            Some(pool.clone()),
            None,
            test_metrics_handle(),
            Some(jwt),
        );

        let login_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/auth/login")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        r#"{"identifier":"ops_admin_30","password":"SuperPass123!"}"#,
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(login_resp.status(), StatusCode::OK);
        let login_json: serde_json::Value = serde_json::from_slice(
            &login_resp
                .into_body()
                .collect()
                .await
                .expect("b")
                .to_bytes(),
        )
        .expect("login");
        let bearer = format!("Bearer {}", login_json["access_token"].as_str().unwrap());

        let branch_id: Uuid = sqlx::query_scalar(
            "INSERT INTO branches (code, name, is_active) VALUES ('OPS-HTTP', 'Ops HTTP', true) RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .expect("branch");
        let cust_id: Uuid = sqlx::query_scalar(
            "INSERT INTO customers (customer_code, customer_type, full_name, phone, billing_address)
             VALUES ('CUST-OPS-HTTP', 'corporate', 'PT Carrier HTTP', '081200031', 'Jakarta') RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .expect("cust");
        let loc_id: Uuid = sqlx::query_scalar(
            "INSERT INTO customer_service_locations (customer_id, branch_id, site_label, installation_address)
             VALUES ($1, $2, 'DC1', 'Jakarta') RETURNING id",
        )
        .bind(cust_id)
        .bind(branch_id)
        .fetch_one(&pool)
        .await
        .expect("loc");
        let pkg_id: Uuid = sqlx::query_scalar(
            "INSERT INTO service_packages (code, name, download_mbps, upload_mbps, otc_amount, mrc_amount, sla_tier, radius_profile)
             VALUES ('PKG-OPS-HTTP', 'Metro-E 1G', 1000, 1000, 0, 12000000, 'platinum', 'prof-me-1g') RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .expect("pkg");
        let sub_id: Uuid = sqlx::query_scalar(
            "INSERT INTO subscriptions (subscription_code, customer_id, service_location_id, package_id, status)
             VALUES ('SUB-OPS-HTTP', $1, $2, $3, 'active') RETURNING id",
        )
        .bind(cust_id)
        .bind(loc_id)
        .bind(pkg_id)
        .fetch_one(&pool)
        .await
        .expect("sub");

        // 1. Carrier service (ASN/BGP/VLAN/Cross-Connect)
        let car_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/ops/carrier-services")
                    .header(header::AUTHORIZATION, &bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "subscription_id": sub_id,
                            "service_type": "metro_e",
                            "asn": 65100,
                            "bgp_peer_ip": "103.50.60.1",
                            "vlan_id": 1500,
                            "bandwidth_mbps": 1000,
                            "circuit_id": "CIR-HTTP-30",
                            "dc_facility": "IDC Duren Tiga"
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(car_resp.status(), StatusCode::CREATED);

        // 2. Technician profile & Auto-Dispatch
        let prof_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/ops/technicians/profile")
                    .header(header::AUTHORIZATION, &bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "user_id": admin.id,
                            "latitude": 3.5952,
                            "longitude": 98.6722,
                            "skills": ["splicing", "bgp"],
                            "is_available": true
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(prof_resp.status(), StatusCode::OK);

        let disp_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/ops/auto-dispatch?lat=3.596&lon=98.673&skill=splicing")
                    .header(header::AUTHORIZATION, &bearer)
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(disp_resp.status(), StatusCode::OK);
        let recs: serde_json::Value =
            serde_json::from_slice(&disp_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("recs");
        assert_eq!(recs.as_array().unwrap().len(), 1);

        // 3. KB article & suggestion
        let kb_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/ops/kb/articles")
                    .header(header::AUTHORIZATION, &bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "slug": "metro-e-vlan-check",
                            "title": "Runbook Cek VLAN Metro-E",
                            "category": "incident",
                            "body_markdown": "Cek tag QinQ pada port uplink.",
                            "tags": ["vlan", "metro-e"]
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(kb_resp.status(), StatusCode::CREATED);

        let sug_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/ops/kb/suggest?category=incident&q=vlan")
                    .header(header::AUTHORIZATION, &bearer)
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(sug_resp.status(), StatusCode::OK);

        // 4. Offline WO + photo sync deduplication
        let wo_id: Uuid = sqlx::query_scalar(
            "INSERT INTO field_work_orders (wo_number, wo_kind, subscription_id, branch_id, assigned_technician_id, scheduled_at, status)
             VALUES ('WO-HTTP-30', 'incident_repair', $1, $2, $3, NOW(), 'checked_in') RETURNING id",
        )
        .bind(sub_id)
        .bind(branch_id)
        .bind(admin.id)
        .fetch_one(&pool)
        .await
        .expect("wo");

        let sync_body = serde_json::json!({
            "items": [{
                "client_sync_id": "pwa-sync-http-30",
                "work_order_id": wo_id,
                "notes": "Foto instalasi offline",
                "photos": [{"filename": "before.jpg", "base64Data": "abc"}]
            }]
        })
        .to_string();

        let sync1 = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/ops/offline-sync")
                    .header(header::AUTHORIZATION, &bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(sync_body.clone()))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(sync1.status(), StatusCode::OK);
        let s1: serde_json::Value =
            serde_json::from_slice(&sync1.into_body().collect().await.expect("b").to_bytes())
                .expect("s1");
        assert_eq!(s1["synced"][0]["deduplicated"], false);

        let sync2 = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/ops/offline-sync")
                    .header(header::AUTHORIZATION, &bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(sync_body))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(sync2.status(), StatusCode::OK);
        let s2: serde_json::Value =
            serde_json::from_slice(&sync2.into_body().collect().await.expect("b").to_bytes())
                .expect("s2");
        assert_eq!(s2["synced"][0]["deduplicated"], true);

        // 5. CSAT/NPS survey & per-technician operational analytics
        let ticket_id: Uuid = sqlx::query_scalar(
            "INSERT INTO tickets (ticket_number, ticket_type, category, subject, description, impact, urgency, priority, response_target_minutes, resolution_target_minutes, customer_id, subscription_id, branch_id, status)
             VALUES ('TKT-HTTP-30', 'incident', 'connectivity', 'VLAN Down', 'Packet loss', 'high', 'high', 'p1', 15, 120, $1, $2, $3, 'resolved') RETURNING id",
        )
        .bind(cust_id)
        .bind(sub_id)
        .bind(branch_id)
        .fetch_one(&pool)
        .await
        .expect("ticket");

        let csat_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/ops/csat-nps")
                    .header(header::AUTHORIZATION, &bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "ticket_id": ticket_id,
                            "technician_id": admin.id,
                            "customer_id": cust_id,
                            "channel": "whatsapp",
                            "csat_score": 5,
                            "nps_score": 10,
                            "feedback": "Mantap"
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(csat_resp.status(), StatusCode::CREATED);

        let ana_resp = build_router(state)
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!(
                        "/api/v1/ops/csat-nps/analytics?technician_id={}",
                        admin.id
                    ))
                    .header(header::AUTHORIZATION, &bearer)
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(ana_resp.status(), StatusCode::OK);
        let ana: serde_json::Value =
            serde_json::from_slice(&ana_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("ana");
        assert_eq!(ana["total_responses"], 1);
        assert_eq!(ana["nps_score"], "100");
    }

    #[sqlx::test(migrations = "../../crates/db/migrations")]
    async fn accounting_full_gl_closed_period_depreciation_and_hr_shift_http_e2e(pool: PgPool) {
        let pw_hash =
            telcore_core::hash_password(&SecretString::new("SuperPass123!".to_string()).unwrap())
                .expect("hash");
        let _admin = AuthRepo::create_user(
            &pool,
            telcore_db::auth::CreateUserInput {
                username: "acc_hr_admin_31".into(),
                email: "acc_hr_admin_31@telcore.local".into(),
                password_hash: pw_hash,
                full_name: "Accounting HR Admin".into(),
                role_slugs: vec!["super_admin".into()],
                branch_ids: vec![],
                all_branches: true,
            },
        )
        .await
        .expect("admin");

        let jwt = JwtService::new(
            SecretString::new("super-long-test-jwt-secret-for-issue-31-accounting-hr".to_string())
                .unwrap(),
            900,
        )
        .expect("jwt");
        let state = AppState::with_default_limiter(
            Some(pool.clone()),
            None,
            test_metrics_handle(),
            Some(jwt),
        );

        let login_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/auth/login")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        r#"{"identifier":"acc_hr_admin_31","password":"SuperPass123!"}"#,
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(login_resp.status(), StatusCode::OK);
        let login_json: serde_json::Value = serde_json::from_slice(
            &login_resp
                .into_body()
                .collect()
                .await
                .expect("b")
                .to_bytes(),
        )
        .expect("login");
        let bearer = format!("Bearer {}", login_json["access_token"].as_str().unwrap());

        // 1. Post initial capital manual journal
        let cap_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/accounting/manual-journals")
                    .header(header::AUTHORIZATION, &bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "entry_number": "JRN-HTTP-CAP-31",
                            "entry_date": "2026-12-01",
                            "description": "Modal awal ISP",
                            "idempotency_key": "http-cap-31",
                            "lines": [
                                {"account_code": "1110", "debit": "100000000", "credit": "0", "memo": "Kas"},
                                {"account_code": "3110", "debit": "0", "credit": "100000000", "memo": "Modal"}
                            ]
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(cap_resp.status(), StatusCode::CREATED);

        // 2. Register Fixed Asset & run monthly depreciation
        let fa_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/accounting/fixed-assets")
                    .header(header::AUTHORIZATION, &bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "asset_code": "RTR-CORE-HTTP-01",
                            "name": "Core Router Juniper MX",
                            "asset_category": "core_router",
                            "acquisition_date": "2026-12-02",
                            "acquisition_cost": "24000000",
                            "salvage_value": "0",
                            "useful_life_months": 24
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(fa_resp.status(), StatusCode::CREATED);

        let dep_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/accounting/fixed-assets/depreciate")
                    .header(header::AUTHORIZATION, &bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        r#"{"period_ym":"2026-12","depreciation_date":"2026-12-31"}"#,
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(dep_resp.status(), StatusCode::OK);
        let dep_json: serde_json::Value =
            serde_json::from_slice(&dep_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("dep");
        assert_eq!(dep_json["assets_depreciated"], 1);

        // 3. Financial statements: balance_sheet_balanced == true
        let fs_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/accounting/financial-statements")
                    .header(header::AUTHORIZATION, &bearer)
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(fs_resp.status(), StatusCode::OK);
        let fs_json: serde_json::Value =
            serde_json::from_slice(&fs_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("fs");
        assert_eq!(fs_json["balance_sheet_balanced"], true);

        // 4. Close period 2026-12 -> subsequent posting in Dec 2026 returns 409 Conflict
        let close_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/accounting/periods/close")
                    .header(header::AUTHORIZATION, &bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        r#"{"period_ym":"2026-12","start_date":"2026-12-01","end_date":"2026-12-31"}"#,
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(close_resp.status(), StatusCode::OK);

        let rejected_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/accounting/manual-journals")
                    .header(header::AUTHORIZATION, &bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "entry_number": "JRN-HTTP-CLOSED-31",
                            "entry_date": "2026-12-20",
                            "description": "Harus ditolak",
                            "idempotency_key": "http-closed-31",
                            "lines": [
                                {"account_code": "5220", "debit": "100000", "credit": "0", "memo": "x"},
                                {"account_code": "1110", "debit": "0", "credit": "100000", "memo": "y"}
                            ]
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(rejected_resp.status(), StatusCode::CONFLICT);

        // 5. HR employee + 24/7 NOC shift + attendance + payroll recap
        let emp_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/hr/employees")
                    .header(header::AUTHORIZATION, &bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "employee_code": "EMP-HTTP-31",
                            "full_name": "Budi Shift NOC",
                            "department": "noc",
                            "role_title": "NOC 24/7",
                            "base_salary": "6000000",
                            "hourly_overtime_rate": "50000",
                            "psb_incentive_rate": "100000"
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(emp_resp.status(), StatusCode::CREATED);
        let emp_json: serde_json::Value =
            serde_json::from_slice(&emp_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("emp");
        let emp_id = emp_json["id"].as_str().unwrap();

        let shift_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/hr/shifts")
                    .header(header::AUTHORIZATION, &bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "employee_id": emp_id,
                            "shift_date": "2026-12-20",
                            "shift_code": "malam",
                            "start_time": "22:00",
                            "end_time": "06:00"
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(shift_resp.status(), StatusCode::CREATED);
        let shift_json: serde_json::Value = serde_json::from_slice(
            &shift_resp
                .into_body()
                .collect()
                .await
                .expect("b")
                .to_bytes(),
        )
        .expect("shift");
        let shift_id = shift_json["shift_id"].as_str().unwrap();

        let att_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/hr/attendances")
                    .header(header::AUTHORIZATION, &bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "employee_id": emp_id,
                            "shift_schedule_id": shift_id,
                            "attendance_date": "2026-12-20",
                            "status": "present",
                            "overtime_hours": "2",
                            "psb_installations_count": 2,
                            "notes": "Shift malam lancar"
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(att_resp.status(), StatusCode::CREATED);

        let recap_resp = build_router(state)
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/hr/payroll-recap?start_date=2026-12-01&end_date=2026-12-31")
                    .header(header::AUTHORIZATION, &bearer)
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(recap_resp.status(), StatusCode::OK);
        let recap: serde_json::Value = serde_json::from_slice(
            &recap_resp
                .into_body()
                .collect()
                .await
                .expect("b")
                .to_bytes(),
        )
        .expect("recap");
        assert_eq!(recap[0]["payroll"]["gross_pay"], "6300000.00");
    }
}
