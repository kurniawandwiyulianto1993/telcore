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
        crate::platform::enterprise::public_openapi_handler,
        crate::platform::enterprise::public_api_status_handler,
        // Auth & Audit
        crate::platform::auth::login_handler,
        crate::platform::auth::refresh_handler,
        crate::platform::auth::me_handler,
        crate::platform::auth::logout_handler,
        crate::platform::auth::list_audit_logs_handler,
        crate::platform::auth::list_outbox_dlq_handler,
        crate::platform::auth::requeue_outbox_dlq_handler,
        // Branches
        crate::platform::branches::create_branch_handler,
        crate::platform::branches::list_branches_handler,
        crate::platform::branches::get_branch_handler,
        crate::platform::branches::activate_branch_handler,
        crate::platform::branches::deactivate_branch_handler,
        // Customers
        crate::crm::customers::create_customer_handler,
        crate::crm::customers::list_customers_handler,
        crate::crm::customers::get_customer_handler,
        crate::crm::customers::update_customer_handler,
        crate::crm::customers::add_customer_service_location_handler,
        crate::crm::customers::add_customer_document_handler,
        // Catalog & Subscriptions
        crate::billing::catalog::create_package_handler,
        crate::billing::catalog::list_packages_handler,
        crate::billing::catalog::update_package_handler,
        crate::billing::catalog::create_addon_handler,
        crate::billing::catalog::list_addons_handler,
        crate::billing::catalog::create_subscription_handler,
        crate::billing::catalog::get_subscription_handler,
        crate::billing::catalog::transition_subscription_handler,
        // Billing & Payments
        crate::billing::adjustments_tax::list_invoices_handler,
        crate::billing::adjustments_tax::run_billing_handler,
        crate::billing::adjustments_tax::create_billing_adjustment_handler,
        crate::billing::adjustments_tax::export_coretax_handler,
        crate::billing::payments::create_payment_channel_handler,
        crate::billing::payments::create_manual_payment_handler,
        crate::billing::payments::verify_manual_payment_handler,
        // Network, IPAM & Provisioning
        crate::oss::network::list_pops_handler,
        crate::oss::network::create_pop_handler,
        crate::oss::network::list_devices_handler,
        crate::oss::network::create_device_handler,
        crate::oss::network::list_pon_ports_handler,
        crate::oss::network::create_pon_port_handler,
        crate::oss::network::list_odcs_handler,
        crate::oss::network::create_odc_handler,
        crate::oss::network::list_odps_handler,
        crate::oss::network::create_odp_handler,
        crate::oss::network::list_odp_assignments_handler,
        crate::oss::network::assign_odp_port_handler,
        crate::oss::network::release_odp_assignment_handler,
        crate::oss::network::list_ipam_prefixes_handler,
        crate::oss::network::create_ipam_prefix_handler,
        crate::oss::network::list_ipam_allocations_handler,
        crate::oss::network::allocate_ipam_handler,
        crate::oss::network::release_ipam_allocation_handler,
        crate::oss::provisioning::list_provisioning_jobs_handler,
        crate::oss::provisioning::manual_retry_provisioning_job_handler,
        // OLT & Diagnostics
        crate::oss::olt::discover_unconfigured_onts_handler,
        crate::oss::olt::list_unconfigured_onts_handler,
        crate::oss::olt::auto_provision_ont_handler,
        crate::oss::olt::list_olt_provisioning_logs_handler,
        crate::oss::olt::record_optical_telemetry_handler,
        crate::oss::olt::record_traffic_sample_handler,
        crate::oss::olt::get_subscription_diagnostics_handler,
        // Field Service
        crate::field_service::work_orders::list_work_orders_handler,
        crate::field_service::work_orders::create_work_order_handler,
        crate::field_service::work_orders::accept_work_order_handler,
        crate::field_service::work_orders::checkin_work_order_handler,
        crate::field_service::work_orders::complete_psb_work_order_handler,
        crate::field_service::work_orders::complete_replacement_work_order_handler,
        // Customer Portal
        crate::crm::customer_portal::portal_overview_handler,
        crate::crm::customer_portal::portal_list_invoices_handler,
        crate::crm::customer_portal::portal_invoice_pdf_handler,
        crate::crm::customer_portal::portal_initiate_payment_handler,
        crate::crm::customer_portal::portal_list_tickets_handler,
        crate::crm::customer_portal::portal_create_ticket_handler,
        crate::crm::customer_portal::portal_ticket_detail_handler,
        crate::crm::customer_portal::portal_add_ticket_comment_handler,
        crate::crm::customer_portal::portal_list_upgrade_options_handler,
        crate::crm::customer_portal::portal_submit_upgrade_handler,
        // Analytics
        crate::platform::analytics::get_executive_kpis_handler,
        // Accounting
        crate::accounting::core::list_journals_handler,
        crate::accounting::core::list_coa_handler,
        crate::accounting::core::ar_reconciliation_handler,
        crate::accounting::core::ar_aging_handler,
        crate::accounting::core::export_accounting_handler,
        // Platform Enterprise
        crate::platform::enterprise::list_legal_entities_handler,
        crate::platform::enterprise::create_legal_entity_handler,
        crate::platform::enterprise::list_approval_workflows_handler,
        crate::platform::enterprise::create_approval_workflow_handler,
        crate::platform::enterprise::create_public_api_key_handler,
        crate::platform::enterprise::revoke_public_api_key_handler,
        crate::platform::enterprise::list_webhook_subscriptions_handler,
        crate::platform::enterprise::create_webhook_subscription_handler,
        crate::accounting::gl_ap_assets::post_manual_journal_handler,
        crate::accounting::gl_ap_assets::close_accounting_period_handler,
        crate::accounting::gl_ap_assets::get_financial_statements_handler,
        crate::accounting::gl_ap_assets::create_ap_bill_handler,
        crate::accounting::gl_ap_assets::pay_ap_bill_handler,
        crate::accounting::gl_ap_assets::register_fixed_asset_handler,
        crate::accounting::gl_ap_assets::run_monthly_depreciation_handler,
        crate::hr::create_employee_handler,
        crate::hr::schedule_employee_shift_handler,
        crate::hr::record_employee_attendance_handler,
        crate::hr::get_payroll_recap_handler,
        crate::platform::auth::force_logout_handler,
        crate::crm::b2b_crm::create_quotation_handler,
        crate::crm::b2b_crm::get_quotation_pdf_handler,
        crate::crm::b2b_crm::convert_quotation_handler,
        crate::crm::b2b_crm::create_partner_handler,
        crate::crm::b2b_crm::accrue_partner_commission_handler,
        crate::crm::b2b_crm::customer_churn_risk_handler,
        crate::billing::b2b_finance::upsert_fx_rate_handler,
        crate::billing::b2b_finance::convert_fx_handler,
        crate::billing::b2b_finance::create_billing_group_handler,
        crate::billing::b2b_finance::split_billing_group_handler,
        crate::billing::b2b_finance::create_promo_handler,
        crate::billing::b2b_finance::assign_promo_handler,
        crate::billing::b2b_finance::apply_promo_cycle_handler,
        crate::billing::b2b_finance::create_autodebit_mandate_handler,
        crate::billing::b2b_finance::import_bank_statement_handler,
        crate::billing::b2b_finance::confirm_bank_statement_line_handler,
        crate::billing::adjustments_tax::get_active_tax_config_handler,
        crate::billing::adjustments_tax::upsert_tax_config_handler,
        crate::billing::adjustments_tax::get_invoice_receivable_handler,
        crate::billing::adjustments_tax::decide_billing_adjustment_handler,
        crate::platform::branches::update_branch_handler,
        crate::platform::branches::delete_branch_handler,
        crate::crm::crm_pipeline::check_odp_coverage_handler,
        crate::crm::crm_pipeline::list_leads_handler,
        crate::crm::crm_pipeline::create_lead_handler,
        crate::crm::crm_pipeline::transition_lead_handler,
        crate::crm::crm_pipeline::convert_lead_handler,
        crate::crm::crm_pipeline::list_service_changes_handler,
        crate::crm::crm_pipeline::submit_service_change_handler,
        crate::crm::crm_pipeline::early_termination_penalty_handler,
        crate::crm::crm_pipeline::list_baa_handler,
        crate::crm::crm_pipeline::generate_baa_handler,
        crate::billing::dunning::list_dunning_policies_handler,
        crate::billing::dunning::upsert_dunning_policy_handler,
        crate::billing::dunning::list_promise_to_pay_handler,
        crate::billing::dunning::create_promise_to_pay_handler,
        crate::billing::dunning::run_dunning_cycle_handler,
        crate::billing::dunning::auto_resume_subscription_handler,
        crate::billing::dunning::list_dunning_executions_handler,
        crate::inventory::core::list_warehouses_handler,
        crate::inventory::core::create_warehouse_handler,
        crate::inventory::core::list_items_handler,
        crate::inventory::core::create_item_handler,
        crate::inventory::core::list_balances_handler,
        crate::inventory::core::list_ledger_handler,
        crate::inventory::core::receive_stock_handler,
        crate::inventory::core::transfer_stock_handler,
        crate::inventory::core::consume_stock_handler,
        crate::inventory::core::list_devices_handler,
        crate::inventory::core::register_device_handler,
        crate::inventory::core::transition_device_handler,
        crate::inventory::core::list_device_history_handler,
        crate::inventory::advanced::submit_vendor_bill_handler,
        crate::inventory::advanced::review_vendor_bill_handler,
        crate::inventory::advanced::list_vendor_price_history_handler,
        crate::inventory::advanced::register_device_warranty_handler,
        crate::inventory::advanced::create_rma_ticket_handler,
        crate::inventory::advanced::transition_rma_ticket_handler,
        crate::inventory::advanced::upsert_reorder_policy_handler,
        crate::inventory::advanced::evaluate_reorder_alerts_handler,
        crate::inventory::advanced::list_reorder_alerts_handler,
        crate::inventory::advanced::finalize_stock_opname_handler,
        crate::platform::mfa_sso::verify_mfa_handler,
        crate::platform::mfa_sso::oidc_callback_handler,
        crate::platform::mfa_sso::enroll_totp_handler,
        crate::platform::mfa_sso::confirm_totp_handler,
        crate::platform::mfa_sso::disable_totp_handler,
        crate::platform::mfa_sso::list_oidc_providers_handler,
        crate::platform::mfa_sso::create_oidc_provider_handler,
        crate::platform::mfa_sso::create_oidc_mapping_handler,
        crate::oss::monitoring_outage::zabbix_webhook_handler,
        crate::oss::monitoring_outage::prometheus_webhook_handler,
        crate::oss::monitoring_outage::list_monitoring_alerts_handler,
        crate::oss::monitoring_outage::get_topology_impact_handler,
        crate::oss::monitoring_outage::link_child_tickets_handler,
        crate::oss::monitoring_outage::close_parent_incident_handler,
        crate::oss::carrier::create_carrier_service_handler,
        crate::field_service::dispatch_offline::upsert_technician_profile_handler,
        crate::field_service::dispatch_offline::recommend_auto_dispatch_handler,
        crate::ticketing::kb_csat::create_kb_article_handler,
        crate::ticketing::kb_csat::suggest_kb_handler,
        crate::field_service::dispatch_offline::offline_wo_sync_handler,
        crate::ticketing::kb_csat::submit_csat_nps_handler,
        crate::ticketing::kb_csat::csat_nps_analytics_handler,
        crate::billing::payments::payment_webhook_handler,
        crate::billing::payments::get_customer_deposit_handler,
        crate::platform::enterprise::assign_branch_to_entity_handler,
        crate::platform::enterprise::allocate_entity_invoice_number_handler,
        crate::platform::enterprise::entity_tax_report_handler,
        crate::platform::enterprise::submit_approval_request_handler,
        crate::platform::enterprise::decide_approval_request_handler,
        crate::platform::enterprise::dispatch_webhook_event_handler,
        crate::platform::enterprise::list_webhook_deliveries_handler,
        crate::platform::enterprise::record_webhook_delivery_attempt_handler,
        crate::inventory::procurement::list_purchase_requests_handler,
        crate::inventory::procurement::create_purchase_request_handler,
        crate::inventory::procurement::transition_purchase_request_handler,
        crate::inventory::procurement::list_purchase_orders_handler,
        crate::inventory::procurement::create_purchase_order_handler,
        crate::inventory::procurement::list_goods_receipts_handler,
        crate::inventory::procurement::record_goods_receipt_handler,
        crate::inventory::procurement::list_dismantle_orders_handler,
        crate::inventory::procurement::transition_dismantle_order_handler,
        crate::oss::provisioning::list_nas_coa_configs_handler,
        crate::oss::provisioning::upsert_nas_coa_config_handler,
        crate::oss::provisioning::enqueue_provisioning_job_handler,
        crate::oss::radius::list_radius_accounts_handler,
        crate::oss::radius::upsert_radius_account_handler,
        crate::oss::radius::sync_radius_account_handler,
        crate::oss::radius::list_radius_sessions_handler,
        crate::oss::radius::get_radius_usage_handler,
        crate::ticketing::tickets::list_sla_policies_handler,
        crate::ticketing::tickets::upsert_sla_policy_handler,
        crate::ticketing::tickets::upsert_sla_holiday_handler,
        crate::ticketing::tickets::list_tickets_handler,
        crate::ticketing::tickets::create_ticket_handler,
        crate::ticketing::tickets::get_ticket_handler,
        crate::ticketing::tickets::transition_ticket_handler,
        crate::ticketing::tickets::evaluate_ticket_sla_handler,
        crate::ticketing::tickets::list_ticket_comments_handler,
        crate::ticketing::tickets::add_ticket_comment_handler,
        crate::ticketing::tickets::list_ticket_attachments_handler,
        crate::ticketing::tickets::add_ticket_attachment_handler,
    ),
    components(
        schemas(
            crate::HealthResponse,
            crate::HealthChecks,
            crate::ErrorBody,
            crate::platform::auth::LoginRequest,
            crate::platform::auth::TokenResponse,
            crate::platform::auth::RefreshRequest,
            crate::platform::auth::AuthProfileResponse,
            crate::platform::auth::ForceLogoutResponse,
            crate::platform::enterprise::PublicApiStatusResponse,
            crate::platform::enterprise::CreateLegalEntityRequest,
            crate::platform::enterprise::CreatePublicApiKeyPayload,
            crate::platform::enterprise::CreateWebhookSubscriptionPayload,
            crate::platform::enterprise::DispatchWebhookEventPayload,
            crate::platform::enterprise::RecordWebhookAttemptPayload,
            crate::platform::branches::CreateBranchRequest,
            crate::platform::branches::UpdateBranchRequest,
            crate::billing::adjustments_tax::RunBillingRequest,
            crate::billing::adjustments_tax::RunBillingResponse,
            crate::billing::payments::CreatePaymentChannelRequest,
            crate::billing::payments::PaymentWebhookPayload,
            crate::billing::payments::CreateManualPaymentRequest,
            crate::billing::payments::VerifyManualPaymentRequest,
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
            telcore_db::platform::audit::AuditLogRecord,
            telcore_db::platform::outbox::OutboxEventRecord,
            telcore_db::platform::branches::BranchRecord,
            telcore_db::accounting::ChartOfAccountRecord,
            telcore_db::accounting::ArAgingReport,
            telcore_db::accounting::ArReconciliationSummary,
            telcore_db::billing::InvoiceRecord,
            telcore_db::billing::catalog::ServicePackageRecord,
            telcore_db::billing::payments::PaymentRecord,
            telcore_db::billing::payments::PaymentReconciliationResult,
            telcore_db::hr::EmployeePayrollRecapRow,
            telcore_db::oss::olt::OltProvisionLogRecord,
            telcore_db::oss::olt::OntOpticalSnapshotRecord,
            telcore_db::oss::olt::ServiceTrafficSampleRecord,
            telcore_db::oss::olt::PppoeSessionDiagnostics,
            telcore_db::oss::olt::SubscriptionDiagnosticsReport,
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
