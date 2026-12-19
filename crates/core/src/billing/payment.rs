use crate::billing::{BillingError, InvoiceStatus};
use crate::money::Money;
use crate::secret::SecretString;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaymentChannel {
    VaStatic,
    VaDynamic,
    Qris,
    ManualBankTransfer,
    CustomerDeposit,
}

impl PaymentChannel {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::VaStatic => "va_static",
            Self::VaDynamic => "va_dynamic",
            Self::Qris => "qris",
            Self::ManualBankTransfer => "manual_bank_transfer",
            Self::CustomerDeposit => "customer_deposit",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, BillingError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "va_static" => Ok(Self::VaStatic),
            "va_dynamic" => Ok(Self::VaDynamic),
            "qris" => Ok(Self::Qris),
            "manual_bank_transfer" => Ok(Self::ManualBankTransfer),
            "customer_deposit" => Ok(Self::CustomerDeposit),
            other => Err(BillingError::InvalidPeriod(format!(
                "invalid payment channel: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaymentStatus {
    PendingVerification,
    Settled,
    Rejected,
}

impl PaymentStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::PendingVerification => "pending_verification",
            Self::Settled => "settled",
            Self::Rejected => "rejected",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaymentSettlement {
    pub applied_to_invoice: Money,
    pub overpayment_to_deposit: Money,
    pub new_paid_total: Money,
    pub remaining_due: Money,
    pub new_invoice_status: InvoiceStatus,
}

/// Generates a deterministic static Virtual Account number bound to a customer code.
pub fn generate_static_va_number(
    _bank_code: &str,
    _customer_code: &str,
) -> Result<String, BillingError> {
    todo!("implement generate_static_va_number for Issue #9")
}

/// Generates a deterministic dynamic Virtual Account number bound to a specific invoice.
pub fn generate_dynamic_va_number(
    _bank_code: &str,
    _invoice_number: &str,
) -> Result<String, BillingError> {
    todo!("implement generate_dynamic_va_number for Issue #9")
}

/// Generates a deterministic EMVCo-style QRIS payload string with CRC16-CCITT checksum.
pub fn generate_qris_payload(
    _merchant_name: &str,
    _invoice_number: &str,
    _amount: Money,
) -> Result<String, BillingError> {
    todo!("implement generate_qris_payload for Issue #9")
}

/// Computes lowercase hex HMAC-SHA256 signature over raw webhook payload bytes.
pub fn compute_webhook_signature(_secret: &SecretString, _payload: &[u8]) -> String {
    todo!("implement compute_webhook_signature for Issue #9")
}

/// Verifies a hex-encoded HMAC-SHA256 webhook signature in constant time.
pub fn verify_webhook_signature(
    _secret: &SecretString,
    _payload: &[u8],
    _signature_hex: &str,
) -> bool {
    todo!("implement verify_webhook_signature for Issue #9")
}

/// Calculates exact payment allocation against an invoice, supporting partial payments
/// and crediting any excess amount as customer deposit overpayment.
pub fn calculate_payment_settlement(
    _invoice_total: Money,
    _already_paid: Money,
    _payment_amount: Money,
) -> Result<PaymentSettlement, BillingError> {
    todo!("implement calculate_payment_settlement for Issue #9")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::money::Currency;

    fn idr(raw: &str) -> Money {
        Money::parse(raw, Currency::IDR).expect("valid IDR")
    }

    #[test]
    fn generates_deterministic_va_numbers_and_qris_payload() {
        let static_va = generate_static_va_number("BCA", "CUST-0001").expect("static VA");
        assert!(static_va.starts_with("8801"));
        assert!(static_va.chars().all(|c| c.is_ascii_digit()));
        assert_eq!(
            static_va,
            generate_static_va_number("bca", "cust-0001").expect("deterministic")
        );

        let dynamic_va =
            generate_dynamic_va_number("BRI", "INV-JKT-202604-000001").expect("dynamic VA");
        assert!(dynamic_va.starts_with("8802"));
        assert!(dynamic_va.chars().all(|c| c.is_ascii_digit()));
        assert_ne!(static_va, dynamic_va);

        let qris = generate_qris_payload("TELCORE ISP", "INV-JKT-202604-000001", idr("300000"))
            .expect("qris");
        assert!(qris.starts_with("000201"));
        assert!(qris.contains("INV-JKT-202604-000001"));
        assert!(qris.contains("6304"));
        assert_eq!(qris.len() > 40, true);
    }

    #[test]
    fn hmac_sha256_webhook_signature_verifies_valid_and_rejects_tampered() {
        let secret = SecretString::new("whsec_telcore_test_secret_123").expect("secret");
        let body = br#"{"invoice_id":"123","amount":"300000.0000","idempotency_key":"wh-1"}"#;

        let sig = compute_webhook_signature(&secret, body);
        assert_eq!(sig.len(), 64);
        assert!(verify_webhook_signature(&secret, body, &sig));
        assert!(verify_webhook_signature(
            &secret,
            body,
            &sig.to_ascii_uppercase()
        ));

        // Tampered payload or wrong signature must fail
        assert!(!verify_webhook_signature(
            &secret,
            br#"{"amount":"1"}"#,
            &sig
        ));
        assert!(!verify_webhook_signature(&secret, body, "deadbeef"));

        let other_secret = SecretString::new("wrong_secret").expect("wrong");
        assert!(!verify_webhook_signature(&other_secret, body, &sig));
    }

    #[test]
    fn settlement_handles_partial_exact_and_overpayment_exactly() {
        let total = idr("300000");

        // 1. Partial payment: 100k on 300k
        let s1 = calculate_payment_settlement(total, idr("0"), idr("100000")).expect("partial");
        assert_eq!(s1.applied_to_invoice.amount().to_string(), "100000.0000");
        assert_eq!(s1.overpayment_to_deposit.amount().to_string(), "0.0000");
        assert_eq!(s1.new_paid_total.amount().to_string(), "100000.0000");
        assert_eq!(s1.remaining_due.amount().to_string(), "200000.0000");
        assert_eq!(s1.new_invoice_status, InvoiceStatus::PartiallyPaid);

        // 2. Second payment with overpayment: 250k on remaining 200k -> 50k deposit
        let s2 = calculate_payment_settlement(total, s1.new_paid_total, idr("250000"))
            .expect("overpayment");
        assert_eq!(s2.applied_to_invoice.amount().to_string(), "200000.0000");
        assert_eq!(s2.overpayment_to_deposit.amount().to_string(), "50000.0000");
        assert_eq!(s2.new_paid_total.amount().to_string(), "300000.0000");
        assert_eq!(s2.remaining_due.amount().to_string(), "0.0000");
        assert_eq!(s2.new_invoice_status, InvoiceStatus::Paid);

        // 3. Payment on already-paid invoice goes 100% to deposit
        let s3 = calculate_payment_settlement(total, total, idr("75000")).expect("already paid");
        assert_eq!(s3.applied_to_invoice.amount().to_string(), "0.0000");
        assert_eq!(s3.overpayment_to_deposit.amount().to_string(), "75000.0000");
        assert_eq!(s3.new_invoice_status, InvoiceStatus::Paid);

        // 4. Zero/negative payment rejected
        assert!(calculate_payment_settlement(total, idr("0"), idr("0")).is_err());
        assert!(calculate_payment_settlement(total, idr("0"), idr("-100")).is_err());
    }
}
