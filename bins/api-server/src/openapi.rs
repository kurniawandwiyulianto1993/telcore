use utoipa::{
    openapi::security::{ApiKey, ApiKeyValue, HttpAuthScheme, HttpBuilder, SecurityScheme},
    Modify, OpenApi,
};

struct SecurityAddon;

impl Modify for SecurityAddon {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        let components = openapi.components.get_or_insert_with(Default::default);
        components.add_security_scheme(
            "BearerAuth",
            SecurityScheme::Http(
                HttpBuilder::new()
                    .scheme(HttpAuthScheme::Bearer)
                    .bearer_format("JWT")
                    .build(),
            ),
        );
        components.add_security_scheme(
            "ApiKeyAuth",
            SecurityScheme::ApiKey(ApiKey::Header(ApiKeyValue::new("X-API-Key"))),
        );
    }
}

#[derive(OpenApi)]
#[openapi(
    info(
        title = "Telcore ISP BSS/OSS/ERP API",
        version = "1.0.0",
        description = "Code-first OpenAPI 3.1 specification for Telcore ISP BSS/OSS/ERP REST API, Public API Key endpoints, and HMAC-SHA256 signed outbound webhooks."
    ),
    modifiers(&SecurityAddon),
    paths(
        // System & Public API
        crate::healthz_handler,
        crate::platform_enterprise::public_openapi_handler,
        crate::platform_enterprise::public_api_status_handler,
        // Auth & Audit
        crate::auth::login_handler,
        crate::auth::refresh_handler,
        crate::auth::me_handler,
        crate::auth::logout_handler,
        crate::auth::list_audit_logs_handler,
        crate::auth::list_outbox_dlq_handler,
        crate::auth::requeue_outbox_dlq_handler,
        // Branches
        crate::branches::create_branch_handler,
        crate::branches::list_branches_handler,
        crate::branches::get_branch_handler,
        crate::branches::activate_branch_handler,
        crate::branches::deactivate_branch_handler,
        // Customers
        crate::customers::create_customer_handler,
        crate::customers::list_customers_handler,
        crate::customers::get_customer_handler,
        crate::customers::update_customer_handler,
        crate::customers::add_customer_service_location_handler,
        crate::customers::add_customer_document_handler,
        // Catalog & Subscriptions
        crate::catalog::create_package_handler,
        crate::catalog::list_packages_handler,
        crate::catalog::update_package_handler,
        crate::catalog::create_addon_handler,
        crate::catalog::list_addons_handler,
        crate::catalog::create_subscription_handler,
        crate::catalog::get_subscription_handler,
        crate::catalog::transition_subscription_handler,
        // Billing & Payments
        crate::billing::list_invoices_handler,
        crate::billing::run_billing_handler,
        crate::billing::create_billing_adjustment_handler,
        crate::billing::export_coretax_handler,
        crate::payments::create_payment_channel_handler,
        crate::payments::create_manual_payment_handler,
        crate::payments::verify_manual_payment_handler,
        // Network, IPAM & Provisioning
        crate::network::list_pops_handler,
        crate::network::create_pop_handler,
        crate::network::list_devices_handler,
        crate::network::create_device_handler,
        crate::network::list_pon_ports_handler,
        crate::network::create_pon_port_handler,
        crate::network::list_odcs_handler,
        crate::network::create_odc_handler,
        crate::network::list_odps_handler,
        crate::network::create_odp_handler,
        crate::network::list_odp_assignments_handler,
        crate::network::assign_odp_port_handler,
        crate::network::release_odp_assignment_handler,
        crate::network::list_ipam_prefixes_handler,
        crate::network::create_ipam_prefix_handler,
        crate::network::list_ipam_allocations_handler,
        crate::network::allocate_ipam_handler,
        crate::network::release_ipam_allocation_handler,
        crate::provisioning::list_provisioning_jobs_handler,
        crate::provisioning::manual_retry_provisioning_job_handler,
        // OLT & Diagnostics
        crate::olt::discover_unconfigured_onts_handler,
        crate::olt::list_unconfigured_onts_handler,
        crate::olt::auto_provision_ont_handler,
        crate::olt::list_olt_provisioning_logs_handler,
        crate::olt::record_optical_telemetry_handler,
        crate::olt::record_traffic_sample_handler,
        crate::olt::get_subscription_diagnostics_handler,
        // Field Service
        crate::field_service::list_work_orders_handler,
        crate::field_service::create_work_order_handler,
        crate::field_service::accept_work_order_handler,
        crate::field_service::checkin_work_order_handler,
        crate::field_service::complete_psb_work_order_handler,
        crate::field_service::complete_replacement_work_order_handler,
        // Customer Portal
        crate::customer_portal::portal_overview_handler,
        crate::customer_portal::portal_list_invoices_handler,
        crate::customer_portal::portal_invoice_pdf_handler,
        crate::customer_portal::portal_initiate_payment_handler,
        crate::customer_portal::portal_list_tickets_handler,
        crate::customer_portal::portal_create_ticket_handler,
        crate::customer_portal::portal_ticket_detail_handler,
        crate::customer_portal::portal_add_ticket_comment_handler,
        crate::customer_portal::portal_list_upgrade_options_handler,
        crate::customer_portal::portal_submit_upgrade_handler,
        // Analytics
        crate::analytics::get_executive_kpis_handler,
        // Accounting
        crate::accounting::list_journals_handler,
        crate::accounting::list_coa_handler,
        crate::accounting::ar_reconciliation_handler,
        crate::accounting::ar_aging_handler,
        crate::accounting::export_accounting_handler,
        // Platform Enterprise
        crate::platform_enterprise::list_legal_entities_handler,
        crate::platform_enterprise::create_legal_entity_handler,
        crate::platform_enterprise::list_approval_workflows_handler,
        crate::platform_enterprise::create_approval_workflow_handler,
        crate::platform_enterprise::create_public_api_key_handler,
        crate::platform_enterprise::revoke_public_api_key_handler,
        crate::platform_enterprise::list_webhook_subscriptions_handler,
        crate::platform_enterprise::create_webhook_subscription_handler,
        crate::accounting_hr::post_manual_journal_handler,
        crate::accounting_hr::close_accounting_period_handler,
        crate::accounting_hr::get_financial_statements_handler,
        crate::accounting_hr::create_ap_bill_handler,
        crate::accounting_hr::pay_ap_bill_handler,
        crate::accounting_hr::register_fixed_asset_handler,
        crate::accounting_hr::run_monthly_depreciation_handler,
        crate::accounting_hr::create_employee_handler,
        crate::accounting_hr::schedule_employee_shift_handler,
        crate::accounting_hr::record_employee_attendance_handler,
        crate::accounting_hr::get_payroll_recap_handler,
        crate::auth::force_logout_handler,
        crate::b2b_billing::create_quotation_handler,
        crate::b2b_billing::get_quotation_pdf_handler,
        crate::b2b_billing::convert_quotation_handler,
        crate::b2b_billing::create_partner_handler,
        crate::b2b_billing::accrue_partner_commission_handler,
        crate::b2b_billing::customer_churn_risk_handler,
        crate::b2b_billing::upsert_fx_rate_handler,
        crate::b2b_billing::convert_fx_handler,
        crate::b2b_billing::create_billing_group_handler,
        crate::b2b_billing::split_billing_group_handler,
        crate::b2b_billing::create_promo_handler,
        crate::b2b_billing::assign_promo_handler,
        crate::b2b_billing::apply_promo_cycle_handler,
        crate::b2b_billing::create_autodebit_mandate_handler,
        crate::b2b_billing::import_bank_statement_handler,
        crate::b2b_billing::confirm_bank_statement_line_handler,
        crate::billing::get_active_tax_config_handler,
        crate::billing::upsert_tax_config_handler,
        crate::billing::get_invoice_receivable_handler,
        crate::billing::decide_billing_adjustment_handler,
        crate::branches::update_branch_handler,
        crate::branches::delete_branch_handler,
        crate::crm_pipeline::check_odp_coverage_handler,
        crate::crm_pipeline::list_leads_handler,
        crate::crm_pipeline::create_lead_handler,
        crate::crm_pipeline::transition_lead_handler,
        crate::crm_pipeline::convert_lead_handler,
        crate::crm_pipeline::list_service_changes_handler,
        crate::crm_pipeline::submit_service_change_handler,
        crate::crm_pipeline::early_termination_penalty_handler,
        crate::crm_pipeline::list_baa_handler,
        crate::crm_pipeline::generate_baa_handler,
        crate::dunning::list_dunning_policies_handler,
        crate::dunning::upsert_dunning_policy_handler,
        crate::dunning::list_promise_to_pay_handler,
        crate::dunning::create_promise_to_pay_handler,
        crate::dunning::run_dunning_cycle_handler,
        crate::dunning::auto_resume_subscription_handler,
        crate::dunning::list_dunning_executions_handler,
        crate::inventory::list_warehouses_handler,
        crate::inventory::create_warehouse_handler,
        crate::inventory::list_items_handler,
        crate::inventory::create_item_handler,
        crate::inventory::list_balances_handler,
        crate::inventory::list_ledger_handler,
        crate::inventory::receive_stock_handler,
        crate::inventory::transfer_stock_handler,
        crate::inventory::consume_stock_handler,
        crate::inventory::list_devices_handler,
        crate::inventory::register_device_handler,
        crate::inventory::transition_device_handler,
        crate::inventory::list_device_history_handler,
        crate::inventory_advanced::submit_vendor_bill_handler,
        crate::inventory_advanced::review_vendor_bill_handler,
        crate::inventory_advanced::list_vendor_price_history_handler,
        crate::inventory_advanced::register_device_warranty_handler,
        crate::inventory_advanced::create_rma_ticket_handler,
        crate::inventory_advanced::transition_rma_ticket_handler,
        crate::inventory_advanced::upsert_reorder_policy_handler,
        crate::inventory_advanced::evaluate_reorder_alerts_handler,
        crate::inventory_advanced::list_reorder_alerts_handler,
        crate::inventory_advanced::finalize_stock_opname_handler,
        crate::mfa_sso::verify_mfa_handler,
        crate::mfa_sso::oidc_callback_handler,
        crate::mfa_sso::enroll_totp_handler,
        crate::mfa_sso::confirm_totp_handler,
        crate::mfa_sso::disable_totp_handler,
        crate::mfa_sso::list_oidc_providers_handler,
        crate::mfa_sso::create_oidc_provider_handler,
        crate::mfa_sso::create_oidc_mapping_handler,
        crate::monitoring_outage::zabbix_webhook_handler,
        crate::monitoring_outage::prometheus_webhook_handler,
        crate::monitoring_outage::list_monitoring_alerts_handler,
        crate::monitoring_outage::get_topology_impact_handler,
        crate::monitoring_outage::link_child_tickets_handler,
        crate::monitoring_outage::close_parent_incident_handler,
        crate::ops_advanced::create_carrier_service_handler,
        crate::ops_advanced::upsert_technician_profile_handler,
        crate::ops_advanced::recommend_auto_dispatch_handler,
        crate::ops_advanced::create_kb_article_handler,
        crate::ops_advanced::suggest_kb_handler,
        crate::ops_advanced::offline_wo_sync_handler,
        crate::ops_advanced::submit_csat_nps_handler,
        crate::ops_advanced::csat_nps_analytics_handler,
        crate::payments::payment_webhook_handler,
        crate::payments::get_customer_deposit_handler,
        crate::platform_enterprise::assign_branch_to_entity_handler,
        crate::platform_enterprise::allocate_entity_invoice_number_handler,
        crate::platform_enterprise::entity_tax_report_handler,
        crate::platform_enterprise::submit_approval_request_handler,
        crate::platform_enterprise::decide_approval_request_handler,
        crate::platform_enterprise::dispatch_webhook_event_handler,
        crate::platform_enterprise::list_webhook_deliveries_handler,
        crate::platform_enterprise::record_webhook_delivery_attempt_handler,
        crate::procurement::list_purchase_requests_handler,
        crate::procurement::create_purchase_request_handler,
        crate::procurement::transition_purchase_request_handler,
        crate::procurement::list_purchase_orders_handler,
        crate::procurement::create_purchase_order_handler,
        crate::procurement::list_goods_receipts_handler,
        crate::procurement::record_goods_receipt_handler,
        crate::procurement::list_dismantle_orders_handler,
        crate::procurement::transition_dismantle_order_handler,
        crate::provisioning::list_nas_coa_configs_handler,
        crate::provisioning::upsert_nas_coa_config_handler,
        crate::provisioning::enqueue_provisioning_job_handler,
        crate::radius::list_radius_accounts_handler,
        crate::radius::upsert_radius_account_handler,
        crate::radius::sync_radius_account_handler,
        crate::radius::list_radius_sessions_handler,
        crate::radius::get_radius_usage_handler,
        crate::ticketing::list_sla_policies_handler,
        crate::ticketing::upsert_sla_policy_handler,
        crate::ticketing::upsert_sla_holiday_handler,
        crate::ticketing::list_tickets_handler,
        crate::ticketing::create_ticket_handler,
        crate::ticketing::get_ticket_handler,
        crate::ticketing::transition_ticket_handler,
        crate::ticketing::evaluate_ticket_sla_handler,
        crate::ticketing::list_ticket_comments_handler,
        crate::ticketing::add_ticket_comment_handler,
        crate::ticketing::list_ticket_attachments_handler,
        crate::ticketing::add_ticket_attachment_handler,
    ),
    components(
        schemas(
            crate::HealthResponse,
            crate::HealthChecks,
            crate::ErrorBody,
            crate::auth::LoginRequest,
            crate::auth::TokenResponse,
            crate::auth::RefreshRequest,
            crate::auth::AuthProfileResponse,
            crate::auth::ForceLogoutResponse,
            crate::platform_enterprise::PublicApiStatusResponse,
            crate::platform_enterprise::CreateLegalEntityRequest,
            crate::platform_enterprise::CreatePublicApiKeyPayload,
            crate::platform_enterprise::CreateWebhookSubscriptionPayload,
            crate::platform_enterprise::DispatchWebhookEventPayload,
            crate::platform_enterprise::RecordWebhookAttemptPayload,
            crate::branches::CreateBranchRequest,
            crate::branches::UpdateBranchRequest,
            crate::billing::RunBillingRequest,
            crate::billing::RunBillingResponse,
            crate::payments::CreatePaymentChannelRequest,
            crate::payments::PaymentWebhookPayload,
            crate::payments::CreateManualPaymentRequest,
            crate::payments::VerifyManualPaymentRequest,
            // Feature & domain response DTOs consumed by web/src/features/*/types.ts
            crate::openapi_schemas::BranchSummarySchema,
            crate::openapi_schemas::BranchOptionSchema,
            crate::openapi_schemas::CustomerRecordSchema,
            crate::openapi_schemas::ServicePackageRecordSchema,
            crate::openapi_schemas::SegmentKpiBreakdownSchema,
            crate::openapi_schemas::BranchKpiBreakdownSchema,
            crate::openapi_schemas::ExecutiveKpiReportSchema,
            crate::openapi_schemas::PortalCustomerProfileSchema,
            crate::openapi_schemas::PortalSubscriptionStatusSchema,
            crate::openapi_schemas::PortalOverviewSchema,
            crate::openapi_schemas::PortalInvoiceSummarySchema,
            crate::openapi_schemas::PortalPaymentIntentSchema,
            crate::openapi_schemas::PortalTicketSummarySchema,
            crate::openapi_schemas::PortalUpgradePackageOptionSchema,
            crate::openapi_schemas::PortalInvoiceListSchema,
            crate::openapi_schemas::PortalTicketListSchema,
            crate::openapi_schemas::PortalUpgradeOptionListSchema,
            crate::openapi_schemas::WorkOrderRecordSchema,
            crate::openapi_schemas::PsbCompletionOutcomeSchema,
            crate::openapi_schemas::IncidentReplacementOutcomeSchema,
            crate::openapi_schemas::MaterialUsagePayloadSchema,
            crate::openapi_schemas::NetworkPopSchema,
            crate::openapi_schemas::NetworkDeviceSchema,
            crate::openapi_schemas::OdcCabinetSchema,
            crate::openapi_schemas::OdpBoxSchema,
            crate::openapi_schemas::IpamPrefixSchema,
            crate::openapi_schemas::IpamAllocationSchema,
            crate::openapi_schemas::ProvisioningJobSchema,
            crate::openapi_schemas::GenericRecordSchema,
            telcore_core::AgingBucket,
            telcore_core::JournalExportRow,
            telcore_core::ArAgingRow,
            telcore_core::FinancialStatements,
            telcore_core::PayrollRecapSummary,
            telcore_core::SlaEscalationLevel,
            telcore_core::SlaClockSnapshot,
            telcore_db::audit::AuditLogRecord,
            telcore_db::outbox::OutboxEventRecord,
            telcore_db::branches::BranchRecord,
            telcore_db::accounting::ChartOfAccountRecord,
            telcore_db::accounting::ArAgingReport,
            telcore_db::accounting::ArReconciliationSummary,
            telcore_db::billing::InvoiceRecord,
            telcore_db::catalog::ServicePackageRecord,
            telcore_db::payments::PaymentRecord,
            telcore_db::payments::PaymentReconciliationResult,
            telcore_db::hr::EmployeePayrollRecapRow,
            telcore_db::olt::OltProvisionLogRecord,
            telcore_db::olt::OntOpticalSnapshotRecord,
            telcore_db::olt::ServiceTrafficSampleRecord,
            telcore_db::olt::PppoeSessionDiagnostics,
            telcore_db::olt::SubscriptionDiagnosticsReport,
            telcore_db::OdpCoverageCandidate,
            telcore_db::CrmLeadRecord,
            telcore_db::WarehouseRecord,
            telcore_db::StockBalanceRecord,
            telcore_db::SerializedDeviceRecord,
            telcore_db::PurchaseRequestRecord,
            telcore_db::PurchaseOrderRecord,
            telcore_db::TicketRecord,
            telcore_db::TicketCommentRecord,
            telcore_db::TicketSlaEvaluation,
        )
    ),
    tags(
        (name = "System", description = "Health check and observability endpoints"),
        (name = "Public API", description = "Public API key-authenticated endpoints and OpenAPI 3.1 specification"),
        (name = "Auth", description = "JWT authentication, refresh token rotation, user profile, audit logs, and DLQ"),
        (name = "Branches", description = "Multi-branch organization management"),
        (name = "Customers", description = "Customer CRM, service locations, and KYC documents"),
        (name = "Catalog", description = "Service packages, addons, and subscriptions"),
        (name = "Billing", description = "Recurring billing runs, invoicing, adjustments, and Coretax export"),
        (name = "Payments", description = "Payment channels, gateways, and manual transfer verification"),
        (name = "Network & IPAM", description = "POPs, devices, ODC/ODP topology, IPAM prefixes/allocations, and provisioning jobs"),
        (name = "OLT & Diagnostics", description = "ONT discovery, auto-provisioning, optical telemetry, and session diagnostics"),
        (name = "Field Service", description = "Technician work orders, GPS check-in, PSB completion, and CPE replacement"),
        (name = "Customer Portal", description = "Self-service customer portal endpoints"),
        (name = "Analytics", description = "Executive KPIs and branch/segment reporting"),
        (name = "Accounting", description = "General ledger journals, COA, AR reconciliation, aging, and exports"),
        (name = "Platform Enterprise", description = "Legal entities, approval workflows, public API keys, and webhooks"),
        (name = "Accounting & HR", description = "Manual journals, period closing, financial statements, AP bills, fixed assets, HR & payroll"),
        (name = "B2B Billing", description = "B2B quotations, partners, commissions, churn risk, FX rates, billing groups, promos, auto-debit & bank statements"),
        (name = "CRM Pipeline", description = "ODP coverage checks, leads pipeline, service changes, penalties & BAA"),
        (name = "Dunning", description = "Dunning policies, promise-to-pay, cycles, auto-resume & execution logs"),
        (name = "Inventory", description = "Warehouses, catalog items, stock balances, ledger & serialized devices"),
        (name = "Inventory & Procurement", description = "Purchase requests/orders, goods receipts, dismantle orders, vendor bills, RMA, reorder alerts & stock opname"),
        (name = "Monitoring & Outage", description = "Zabbix/Prometheus webhooks, alerts, topology impact & parent/child incident linking"),
        (name = "Operations", description = "Carrier services, technician profiles, auto-dispatch, KB suggestions, offline sync & CSAT/NPS"),
        (name = "RADIUS", description = "RADIUS accounts, sync, active sessions & usage reports"),
        (name = "Ticketing & SLA", description = "SLA policies/holidays, tickets, transitions, comments & attachments")
    )
)]
pub struct ApiDoc;

/// Builds the full OpenAPI 3.1 JSON document generated from Rust structs & handlers via `utoipa`,
/// enriched with OpenAPI 3.1 `webhooks` definitions for HMAC-SHA256 signed outbound events.
pub fn openapi_spec() -> serde_json::Value {
    let mut doc = serde_json::to_value(ApiDoc::openapi()).expect("utoipa OpenApi must serialize");
    if let Some(obj) = doc.as_object_mut() {
        obj.insert(
            "webhooks".to_string(),
            serde_json::json!({
                "customer.activated": {
                    "post": {
                        "summary": "Triggered when a customer subscription becomes active",
                        "description": "Signed with X-Telcore-Signature (v1=<hmac_sha256_hex>) and X-Telcore-Timestamp.",
                        "responses": {
                            "200": {
                                "description": "Webhook acknowledged by subscriber"
                            }
                        }
                    }
                },
                "invoice.paid": {
                    "post": {
                        "summary": "Triggered when an invoice is settled in full",
                        "description": "Signed with X-Telcore-Signature (v1=<hmac_sha256_hex>) and X-Telcore-Timestamp.",
                        "responses": {
                            "200": {
                                "description": "Webhook acknowledged by subscriber"
                            }
                        }
                    }
                }
            }),
        );
    }
    doc
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn openapi_spec_is_valid_3_1_structure() {
        let spec = openapi_spec();
        assert_eq!(spec["openapi"], "3.1.0");
        assert!(spec["info"]["title"].is_string());
        assert!(spec["info"]["version"].is_string());

        let paths = spec["paths"].as_object().expect("paths must be object");
        assert!(
            paths.len() >= 45,
            "expected at least 45 annotated OpenAPI paths, got {}",
            paths.len()
        );
        assert!(paths.contains_key("/healthz"));
        assert!(paths.contains_key("/api/public/v1/openapi.json"));
        assert!(paths.contains_key("/api/public/v1/status"));
        assert!(paths.contains_key("/api/v1/auth/login"));
        assert!(paths.contains_key("/api/v1/auth/refresh"));
        assert!(paths.contains_key("/api/v1/auth/me"));
        assert!(paths.contains_key("/api/v1/branches"));
        assert!(paths.contains_key("/api/v1/billing/runs"));
        assert!(paths.contains_key("/api/v1/customers"));
        assert!(paths.contains_key("/api/v1/packages"));
        assert!(paths.contains_key("/api/v1/network/pops"));
        assert!(paths.contains_key("/api/v1/ipam/prefixes"));
        assert!(paths.contains_key("/api/v1/field-service/work-orders"));
        assert!(paths.contains_key("/api/v1/portal/overview"));
        assert!(paths.contains_key("/api/v1/analytics/executive-kpis"));
        assert!(paths.contains_key("/api/v1/accounting/journals"));

        let schemas = spec["components"]["schemas"]
            .as_object()
            .expect("components.schemas must be object");
        assert!(schemas.contains_key("LoginRequest"));
        assert!(schemas.contains_key("TokenResponse"));
        assert!(schemas.contains_key("AuthProfileResponse"));
        assert!(schemas.contains_key("PublicApiStatusResponse"));
        assert!(schemas.contains_key("RunBillingRequest"));
        assert!(schemas.contains_key("RunBillingResponse"));
        assert!(schemas.contains_key("ErrorBody"));
        assert!(schemas.contains_key("ExecutiveKpiReportSchema"));
        assert!(schemas.contains_key("PortalOverviewSchema"));
        assert!(schemas.contains_key("WorkOrderRecordSchema"));
        assert!(schemas.contains_key("CustomerRecordSchema"));
        assert!(schemas.contains_key("ServicePackageRecordSchema"));
        assert!(schemas.contains_key("NetworkPopSchema"));

        let security_schemes = spec["components"]["securitySchemes"]
            .as_object()
            .expect("securitySchemes must be object");
        assert!(security_schemes.contains_key("BearerAuth"));
        assert!(security_schemes.contains_key("ApiKeyAuth"));

        let webhooks = spec["webhooks"]
            .as_object()
            .expect("webhooks must be object");
        assert!(webhooks.contains_key("customer.activated"));
        assert!(webhooks.contains_key("invoice.paid"));
    }

    #[test]
    fn web_openapi_json_is_in_sync_with_utoipa() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web/openapi.json");
        let raw = std::fs::read_to_string(&path).unwrap_or_else(|err| {
            panic!(
                "Failed to read {} ({err}). Run `just openapi-sync` to generate it.",
                path.display()
            )
        });
        let committed: serde_json::Value =
            serde_json::from_str(&raw).expect("web/openapi.json must be valid JSON");
        let generated = openapi_spec();
        assert_eq!(
            committed, generated,
            "web/openapi.json is out of sync with Rust utoipa OpenAPI spec. Run `just openapi-sync`."
        );
    }

    #[test]
    fn all_router_routes_are_documented_in_openapi() {
        const EXCLUDED_PATHS: &[&str] = &["/metrics"];

        let spec = openapi_spec();
        let paths = spec["paths"].as_object().expect("paths must be object");
        let src_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");

        let mut missing = Vec::new();
        let mut checked = 0usize;

        fn collect_rs_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
            for entry in std::fs::read_dir(dir).expect("read source dir") {
                let path = entry.expect("dir entry").path();
                if path.is_dir() {
                    collect_rs_files(&path, out);
                } else if path.extension().and_then(|s| s.to_str()) == Some("rs")
                    && path.file_name().and_then(|s| s.to_str()) != Some("openapi.rs")
                {
                    out.push(path);
                }
            }
        }

        let mut rs_files = Vec::new();
        collect_rs_files(&src_dir, &mut rs_files);
        for path in rs_files {
            let content = std::fs::read_to_string(&path).expect("read source file");
            let mut search_from = 0usize;
            while let Some(rel) = content[search_from..].find(".route(") {
                let start = search_from + rel + ".route(".len();
                let bytes = content.as_bytes();
                let mut depth = 1usize;
                let mut i = start;
                while i < bytes.len() && depth > 0 {
                    match bytes[i] {
                        b'(' => depth += 1,
                        b')' => depth -= 1,
                        _ => {}
                    }
                    i += 1;
                }
                let args = &content[start..i.saturating_sub(1)];
                search_from = i;

                let trimmed = args.trim_start();
                let Some(after_quote) = trimmed.strip_prefix('"') else {
                    continue;
                };
                let Some(end_quote) = after_quote.find('"') else {
                    continue;
                };
                let route_path = &after_quote[..end_quote];
                if EXCLUDED_PATHS.contains(&route_path) {
                    continue;
                }
                let handlers = &after_quote[end_quote + 1..];

                for method in ["get", "post", "put", "patch", "delete"] {
                    let needle = format!("{method}(");
                    if handlers.contains(&needle) {
                        checked += 1;
                        let documented = paths
                            .get(route_path)
                            .and_then(|v| v.as_object())
                            .is_some_and(|ops| ops.contains_key(method));
                        if !documented {
                            missing.push(format!(
                                "{} {route_path} ({})",
                                method.to_uppercase(),
                                path.display()
                            ));
                        }
                    }
                }
            }
        }

        assert!(
            checked >= 150,
            "expected >= 150 router operations checked, got {checked}"
        );
        assert!(
            missing.is_empty(),
            "Undocumented router routes missing from OpenAPI spec:\n{}",
            missing.join("\n")
        );
    }
}
