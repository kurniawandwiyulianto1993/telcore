use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum PlatformEnterpriseError {
    #[error("kode entitas legal tidak valid: {0}")]
    InvalidEntityCode(String),
    #[error("NPWP entitas legal tidak valid: {0}")]
    InvalidNpwp(String),
    #[error("jenis entitas tidak valid: {0}")]
    InvalidEntityKind(String),
    #[error("jenis resource approval tidak valid: {0}")]
    InvalidApprovalResource(String),
    #[error("aturan approval tidak valid: {0}")]
    InvalidApprovalRule(String),
    #[error("API key tidak valid: {0}")]
    InvalidApiKey(String),
    #[error("webhook tidak valid: {0}")]
    InvalidWebhook(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntityKind {
    Parent,
    Subsidiary,
    Reseller,
}

impl EntityKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Parent => "parent",
            Self::Subsidiary => "subsidiary",
            Self::Reseller => "reseller",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, PlatformEnterpriseError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "parent" => Ok(Self::Parent),
            "subsidiary" => Ok(Self::Subsidiary),
            "reseller" => Ok(Self::Reseller),
            other => Err(PlatformEnterpriseError::InvalidEntityKind(
                other.to_string(),
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalResourceType {
    Discount,
    PurchaseOrder,
    CreditNote,
}

impl ApprovalResourceType {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Discount => "discount",
            Self::PurchaseOrder => "purchase_order",
            Self::CreditNote => "credit_note",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, PlatformEnterpriseError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "discount" => Ok(Self::Discount),
            "purchase_order" => Ok(Self::PurchaseOrder),
            "credit_note" => Ok(Self::CreditNote),
            other => Err(PlatformEnterpriseError::InvalidApprovalResource(
                other.to_string(),
            )),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalRuleStep {
    pub step_order: i32,
    pub approver_role: String,
    pub min_threshold: Decimal,
    pub max_threshold: Option<Decimal>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalRequestStatus {
    Pending,
    Approved,
    Rejected,
}

impl ApprovalRequestStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Approved => "approved",
            Self::Rejected => "rejected",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalEvaluation {
    pub requires_approval: bool,
    pub matched_steps: Vec<ApprovalRuleStep>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GeneratedApiKey {
    pub plaintext: String,
    pub key_prefix: String,
    pub key_hash: String,
}

pub fn normalize_entity_code(_raw: &str) -> Result<String, PlatformEnterpriseError> {
    todo!("implement normalize_entity_code")
}

pub fn normalize_entity_npwp(_raw: &str) -> Result<String, PlatformEnterpriseError> {
    todo!("implement normalize_entity_npwp")
}

pub fn format_entity_invoice_number(
    _invoice_prefix: &str,
    _period_ym: &str,
    _seq: i64,
) -> Result<String, PlatformEnterpriseError> {
    todo!("implement format_entity_invoice_number")
}

pub fn evaluate_approval_workflow(
    _metric_value: Decimal,
    _steps: &[ApprovalRuleStep],
) -> Result<ApprovalEvaluation, PlatformEnterpriseError> {
    todo!("implement evaluate_approval_workflow")
}

pub fn advance_approval_step(
    _current_step: i32,
    _total_steps: i32,
    _approve: bool,
) -> Result<(i32, ApprovalRequestStatus), PlatformEnterpriseError> {
    todo!("implement advance_approval_step")
}

pub fn generate_public_api_key(_prefix: &str) -> Result<GeneratedApiKey, PlatformEnterpriseError> {
    todo!("implement generate_public_api_key")
}

pub fn hash_public_api_key(_plaintext: &str) -> String {
    todo!("implement hash_public_api_key")
}

pub fn sign_outbound_webhook(_secret: &str, _timestamp_unix: i64, _payload: &[u8]) -> String {
    todo!("implement sign_outbound_webhook")
}

pub fn verify_outbound_webhook_signature(
    _secret: &str,
    _timestamp_unix: i64,
    _payload: &[u8],
    _signature: &str,
) -> bool {
    todo!("implement verify_outbound_webhook_signature")
}

pub fn compute_webhook_retry_backoff(
    _attempt: i32,
    _max_attempts: i32,
    _base_delay_secs: i64,
    _max_delay_secs: i64,
) -> Option<i64> {
    todo!("implement compute_webhook_retry_backoff")
}

pub fn build_public_openapi_spec() -> serde_json::Value {
    todo!("implement build_public_openapi_spec")
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal_macros::dec;

    #[test]
    fn multi_entity_code_npwp_and_isolated_invoice_numbering() {
        assert_eq!(normalize_entity_code(" pt-sub-01 ").unwrap(), "PT-SUB-01");
        assert!(normalize_entity_code("a").is_err());

        assert_eq!(
            normalize_entity_npwp("01.234.567.8-901.000").unwrap(),
            "012345678901000"
        );
        assert!(normalize_entity_npwp("12345").is_err());

        let inv_a = format_entity_invoice_number("ENT-A", "202612", 42).unwrap();
        let inv_b = format_entity_invoice_number("ENT-B", "202612", 42).unwrap();
        assert_eq!(inv_a, "INV-ENT-A-202612-000042");
        assert_eq!(inv_b, "INV-ENT-B-202612-000042");
        assert_ne!(inv_a, inv_b);
    }

    #[test]
    fn approval_workflow_evaluates_dynamic_thresholds_and_advances_steps() {
        let steps = vec![
            ApprovalRuleStep {
                step_order: 1,
                approver_role: "branch_manager".into(),
                min_threshold: dec!(10),
                max_threshold: None,
            },
            ApprovalRuleStep {
                step_order: 2,
                approver_role: "finance_director".into(),
                min_threshold: dec!(25),
                max_threshold: None,
            },
        ];

        // Below threshold -> no approval needed
        let eval_low = evaluate_approval_workflow(dec!(5), &steps).unwrap();
        assert!(!eval_low.requires_approval);
        assert!(eval_low.matched_steps.is_empty());

        // 15% discount -> requires step 1 only
        let eval_mid = evaluate_approval_workflow(dec!(15), &steps).unwrap();
        assert!(eval_mid.requires_approval);
        assert_eq!(eval_mid.matched_steps.len(), 1);
        assert_eq!(eval_mid.matched_steps[0].approver_role, "branch_manager");

        // 30% discount -> requires step 1 AND step 2
        let eval_high = evaluate_approval_workflow(dec!(30), &steps).unwrap();
        assert!(eval_high.requires_approval);
        assert_eq!(eval_high.matched_steps.len(), 2);

        // Multi-step progression
        assert_eq!(
            advance_approval_step(1, 2, true).unwrap(),
            (2, ApprovalRequestStatus::Pending)
        );
        assert_eq!(
            advance_approval_step(2, 2, true).unwrap(),
            (2, ApprovalRequestStatus::Approved)
        );
        assert_eq!(
            advance_approval_step(1, 2, false).unwrap(),
            (1, ApprovalRequestStatus::Rejected)
        );
    }

    #[test]
    fn public_api_key_hmac_webhook_signature_backoff_and_openapi() {
        let key = generate_public_api_key("tk_live").unwrap();
        assert!(key.plaintext.starts_with("tk_live_"));
        assert_eq!(key.key_hash, hash_public_api_key(&key.plaintext));
        assert_eq!(key.key_hash.len(), 64);

        let payload = br#"{"event":"invoice.paid","invoice_id":"123"}"#;
        let sig = sign_outbound_webhook("whsec_test123", 1734680000, payload);
        assert!(sig.starts_with("v1="));
        assert!(verify_outbound_webhook_signature(
            "whsec_test123",
            1734680000,
            payload,
            &sig
        ));
        assert!(!verify_outbound_webhook_signature(
            "whsec_wrong",
            1734680000,
            payload,
            &sig
        ));

        // Exponential retry backoff: attempt 1 -> 30s, 2 -> 60s, 3 -> 120s, 4 -> capped 180s, 5 -> None (exhausted)
        assert_eq!(compute_webhook_retry_backoff(1, 5, 30, 180), Some(30));
        assert_eq!(compute_webhook_retry_backoff(2, 5, 30, 180), Some(60));
        assert_eq!(compute_webhook_retry_backoff(3, 5, 30, 180), Some(120));
        assert_eq!(compute_webhook_retry_backoff(4, 5, 30, 180), Some(180));
        assert_eq!(compute_webhook_retry_backoff(5, 5, 30, 180), None);

        let spec = build_public_openapi_spec();
        assert_eq!(spec["openapi"], "3.1.0");
        assert!(spec["paths"]["/api/public/v1/status"].is_object());
    }
}
