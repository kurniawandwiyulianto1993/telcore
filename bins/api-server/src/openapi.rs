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
        crate::healthz_handler,
        crate::platform_enterprise::public_openapi_handler,
        crate::platform_enterprise::public_api_status_handler,
        crate::auth::login_handler,
        crate::auth::refresh_handler,
        crate::auth::me_handler,
        crate::auth::logout_handler,
        crate::branches::create_branch_handler,
        crate::branches::list_branches_handler,
        crate::billing::run_billing_handler,
        crate::payments::create_payment_channel_handler,
        crate::payments::create_manual_payment_handler,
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
        )
    ),
    tags(
        (name = "System", description = "Health check and observability endpoints"),
        (name = "Public API", description = "Public API key-authenticated endpoints and OpenAPI 3.1 specification"),
        (name = "Auth", description = "JWT authentication, refresh token rotation, and user profile"),
        (name = "Branches", description = "Multi-branch organization management"),
        (name = "Billing", description = "Recurring billing runs and invoicing"),
        (name = "Payments", description = "Payment channels, gateways, and manual transfer verification")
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
        assert!(paths.contains_key("/healthz"));
        assert!(paths.contains_key("/api/public/v1/openapi.json"));
        assert!(paths.contains_key("/api/public/v1/status"));
        assert!(paths.contains_key("/api/v1/auth/login"));
        assert!(paths.contains_key("/api/v1/auth/refresh"));
        assert!(paths.contains_key("/api/v1/auth/me"));
        assert!(paths.contains_key("/api/v1/branches"));
        assert!(paths.contains_key("/api/v1/billing/run"));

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
