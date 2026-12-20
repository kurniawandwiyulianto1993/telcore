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
        (name = "Platform Enterprise", description = "Legal entities, approval workflows, public API keys, and webhooks")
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
}
