use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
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

pub fn normalize_entity_code(raw: &str) -> Result<String, PlatformEnterpriseError> {
    let trimmed = raw.trim().to_ascii_uppercase();
    if trimmed.len() < 2 || trimmed.len() > 24 {
        return Err(PlatformEnterpriseError::InvalidEntityCode(
            "panjang kode entitas harus 2..=24 karakter".to_string(),
        ));
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(PlatformEnterpriseError::InvalidEntityCode(
            "kode entitas hanya boleh berisi A-Z, 0-9, '-', atau '_'".to_string(),
        ));
    }
    Ok(trimmed)
}

pub fn normalize_entity_npwp(raw: &str) -> Result<String, PlatformEnterpriseError> {
    let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() != 15 && digits.len() != 16 {
        return Err(PlatformEnterpriseError::InvalidNpwp(
            "NPWP harus terdiri dari 15 atau 16 digit".to_string(),
        ));
    }
    Ok(digits)
}

pub fn format_entity_invoice_number(
    invoice_prefix: &str,
    period_ym: &str,
    seq: i64,
) -> Result<String, PlatformEnterpriseError> {
    let prefix = normalize_entity_code(invoice_prefix)?;
    let ym = period_ym.trim();
    if ym.len() != 6 || !ym.chars().all(|c| c.is_ascii_digit()) {
        return Err(PlatformEnterpriseError::InvalidEntityCode(
            "period_ym harus format YYYYMM".to_string(),
        ));
    }
    if seq <= 0 {
        return Err(PlatformEnterpriseError::InvalidEntityCode(
            "nomor urut invoice harus > 0".to_string(),
        ));
    }
    Ok(format!("INV-{prefix}-{ym}-{seq:06}"))
}

pub fn evaluate_approval_workflow(
    metric_value: Decimal,
    steps: &[ApprovalRuleStep],
) -> Result<ApprovalEvaluation, PlatformEnterpriseError> {
    if metric_value < Decimal::ZERO {
        return Err(PlatformEnterpriseError::InvalidApprovalRule(
            "metric_value tidak boleh negatif".to_string(),
        ));
    }

    let mut matched: Vec<ApprovalRuleStep> = steps
        .iter()
        .filter(|s| {
            let above_min = metric_value >= s.min_threshold;
            let below_max = s.max_threshold.map(|m| metric_value <= m).unwrap_or(true);
            above_min && below_max
        })
        .cloned()
        .collect();

    matched.sort_by_key(|s| s.step_order);

    Ok(ApprovalEvaluation {
        requires_approval: !matched.is_empty(),
        matched_steps: matched,
    })
}

pub fn advance_approval_step(
    current_step: i32,
    total_steps: i32,
    approve: bool,
) -> Result<(i32, ApprovalRequestStatus), PlatformEnterpriseError> {
    if total_steps <= 0 || current_step <= 0 || current_step > total_steps {
        return Err(PlatformEnterpriseError::InvalidApprovalRule(
            "posisi step approval tidak valid".to_string(),
        ));
    }
    if !approve {
        return Ok((current_step, ApprovalRequestStatus::Rejected));
    }
    if current_step < total_steps {
        Ok((current_step + 1, ApprovalRequestStatus::Pending))
    } else {
        Ok((current_step, ApprovalRequestStatus::Approved))
    }
}

pub fn generate_public_api_key(prefix: &str) -> Result<GeneratedApiKey, PlatformEnterpriseError> {
    let clean = prefix.trim().to_ascii_lowercase();
    if clean.len() < 2
        || clean.len() > 16
        || !clean.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return Err(PlatformEnterpriseError::InvalidApiKey(
            "prefix API key tidak valid".to_string(),
        ));
    }
    let mut raw_bytes = [0u8; 32];
    raw_bytes[..16].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
    raw_bytes[16..].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
    let token_hex = hex::encode(raw_bytes);
    let plaintext = format!("{clean}_{token_hex}");
    let key_prefix = format!("{clean}_{}", &token_hex[..8]);
    let key_hash = hash_public_api_key(&plaintext);
    Ok(GeneratedApiKey {
        plaintext,
        key_prefix,
        key_hash,
    })
}

pub fn hash_public_api_key(plaintext: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(plaintext.trim().as_bytes());
    hex::encode(hasher.finalize())
}

fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    const BLOCK_SIZE: usize = 64;
    let mut k_block = [0u8; BLOCK_SIZE];
    if key.len() > BLOCK_SIZE {
        let mut h = Sha256::new();
        h.update(key);
        k_block[..32].copy_from_slice(&h.finalize());
    } else {
        k_block[..key.len()].copy_from_slice(key);
    }
    let mut ipad = [0x36u8; BLOCK_SIZE];
    let mut opad = [0x5cu8; BLOCK_SIZE];
    for i in 0..BLOCK_SIZE {
        ipad[i] ^= k_block[i];
        opad[i] ^= k_block[i];
    }
    let mut inner = Sha256::new();
    inner.update(ipad);
    inner.update(msg);
    let inner_hash = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(opad);
    outer.update(inner_hash);
    let out = outer.finalize();
    let mut res = [0u8; 32];
    res.copy_from_slice(&out);
    res
}

pub fn sign_outbound_webhook(secret: &str, timestamp_unix: i64, payload: &[u8]) -> String {
    let mut msg = timestamp_unix.to_string().into_bytes();
    msg.push(b'.');
    msg.extend_from_slice(payload);
    let sig_hex = hex::encode(hmac_sha256(secret.as_bytes(), &msg));
    format!("v1={sig_hex}")
}

pub fn verify_outbound_webhook_signature(
    secret: &str,
    timestamp_unix: i64,
    payload: &[u8],
    signature: &str,
) -> bool {
    let expected = sign_outbound_webhook(secret, timestamp_unix, payload);
    if expected.len() != signature.len() {
        return false;
    }
    expected
        .as_bytes()
        .iter()
        .zip(signature.as_bytes().iter())
        .fold(0u8, |acc, (a, b)| acc | (a ^ b))
        == 0
}

pub fn compute_webhook_retry_backoff(
    attempt: i32,
    max_attempts: i32,
    base_delay_secs: i64,
    max_delay_secs: i64,
) -> Option<i64> {
    if attempt <= 0 || max_attempts <= 0 || attempt >= max_attempts {
        return None;
    }
    let exp = (attempt - 1).min(20) as u32;
    let factor = 1i64.checked_shl(exp).unwrap_or(i64::MAX);
    let delay = base_delay_secs.saturating_mul(factor);
    Some(delay.min(max_delay_secs.max(base_delay_secs)))
}

pub fn build_public_openapi_spec() -> serde_json::Value {
    serde_json::json!({
        "openapi": "3.1.0",
        "info": {
            "title": "Telcore Public REST API & Outbound Webhooks",
            "version": "1.0.0",
            "description": "Public API key-authenticated endpoints and HMAC-SHA256 signed outbound webhooks for Telcore ISP BSS/OSS/ERP."
        },
        "components": {
            "securitySchemes": {
                "ApiKeyAuth": {
                    "type": "apiKey",
                    "in": "header",
                    "name": "X-API-Key"
                }
            }
        },
        "paths": {
            "/api/public/v1/openapi.json": {
                "get": {
                    "summary": "Retrieve OpenAPI 3.1 specification"
                }
            },
            "/api/public/v1/status": {
                "get": {
                    "summary": "Validate API key and return legal entity context",
                    "security": [{ "ApiKeyAuth": [] }]
                }
            }
        },
        "webhooks": {
            "customer.activated": {
                "post": {
                    "summary": "Triggered when a customer subscription becomes active",
                    "description": "Signed with X-Telcore-Signature (v1=<hmac_sha256_hex>) and X-Telcore-Timestamp."
                }
            },
            "invoice.paid": {
                "post": {
                    "summary": "Triggered when an invoice is settled in full"
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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
                min_threshold: Decimal::from(10),
                max_threshold: None,
            },
            ApprovalRuleStep {
                step_order: 2,
                approver_role: "finance_director".into(),
                min_threshold: Decimal::from(25),
                max_threshold: None,
            },
        ];

        let eval_low = evaluate_approval_workflow(Decimal::from(5), &steps).unwrap();
        assert!(!eval_low.requires_approval);
        assert!(eval_low.matched_steps.is_empty());

        let eval_mid = evaluate_approval_workflow(Decimal::from(15), &steps).unwrap();
        assert!(eval_mid.requires_approval);
        assert_eq!(eval_mid.matched_steps.len(), 1);
        assert_eq!(eval_mid.matched_steps[0].approver_role, "branch_manager");

        let eval_high = evaluate_approval_workflow(Decimal::from(30), &steps).unwrap();
        assert!(eval_high.requires_approval);
        assert_eq!(eval_high.matched_steps.len(), 2);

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
