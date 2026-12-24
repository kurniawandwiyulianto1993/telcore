use crate::billing::{BillingError, InvoiceStatus};
use crate::money::Money;
use crate::secret::SecretString;
use hmac::{Hmac, KeyInit, Mac};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

type HmacSha256 = Hmac<Sha256>;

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

fn bank_va_prefix(bank_code: &str) -> Result<&'static str, BillingError> {
    let normalized = bank_code.trim().to_ascii_uppercase();
    if normalized.is_empty() || normalized.len() > 16 {
        return Err(BillingError::InvalidPeriod(format!(
            "invalid bank code: {bank_code}"
        )));
    }
    Ok(match normalized.as_str() {
        "BCA" => "8801",
        "BRI" => "8802",
        "MANDIRI" => "8803",
        "BNI" => "8804",
        _ => "8809",
    })
}

fn deterministic_12_digits(seed: &str) -> String {
    let digest = Sha256::digest(seed.as_bytes());
    let mut val: u64 = 0;
    for b in &digest[..8] {
        val = (val << 8) | u64::from(*b);
    }
    let digits = val % 1_000_000_000_000_u64;
    format!("{digits:012}")
}

/// Generates a deterministic static Virtual Account number bound to a customer code.
pub fn generate_static_va_number(
    bank_code: &str,
    customer_code: &str,
) -> Result<String, BillingError> {
    let prefix = bank_va_prefix(bank_code)?;
    let cust = customer_code.trim().to_ascii_uppercase();
    if cust.is_empty() {
        return Err(BillingError::InvalidPeriod(
            "customer_code cannot be empty".to_string(),
        ));
    }
    let seed = format!("STATIC:{}:{cust}", bank_code.trim().to_ascii_uppercase());
    Ok(format!("{prefix}{}", deterministic_12_digits(&seed)))
}

/// Generates a deterministic dynamic Virtual Account number bound to a specific invoice.
pub fn generate_dynamic_va_number(
    bank_code: &str,
    invoice_number: &str,
) -> Result<String, BillingError> {
    let prefix = bank_va_prefix(bank_code)?;
    let inv = invoice_number.trim().to_ascii_uppercase();
    if inv.is_empty() {
        return Err(BillingError::InvalidPeriod(
            "invoice_number cannot be empty".to_string(),
        ));
    }
    let seed = format!("DYNAMIC:{}:{inv}", bank_code.trim().to_ascii_uppercase());
    Ok(format!("{prefix}{}", deterministic_12_digits(&seed)))
}

fn emv_tlv(tag: &str, value: &str) -> String {
    format!("{tag}{:02}{value}", value.len())
}

fn crc16_ccitt_false(data: &[u8]) -> u16 {
    let mut crc: u16 = 0xFFFF;
    for &byte in data {
        crc ^= u16::from(byte) << 8;
        for _ in 0..8 {
            if (crc & 0x8000) != 0 {
                crc = (crc << 1) ^ 0x1021;
            } else {
                crc <<= 1;
            }
        }
    }
    crc
}

/// Generates a deterministic EMVCo-style QRIS payload string with CRC16-CCITT checksum.
pub fn generate_qris_payload(
    merchant_name: &str,
    invoice_number: &str,
    amount: Money,
) -> Result<String, BillingError> {
    let merchant = merchant_name.trim();
    let inv = invoice_number.trim();
    if merchant.is_empty() || inv.is_empty() {
        return Err(BillingError::InvalidPeriod(
            "merchant_name and invoice_number are required for QRIS".to_string(),
        ));
    }
    if amount.amount() <= Decimal::ZERO {
        return Err(BillingError::InvalidPeriod(
            "QRIS amount must be positive".to_string(),
        ));
    }

    let amount_str = amount.amount().normalize().to_string();
    let merchant_capped: String = merchant.chars().take(25).collect();
    let inv_capped: String = inv.chars().take(32).collect();

    let mut body = String::new();
    body.push_str(&emv_tlv("00", "01")); // Payload Format Indicator
    body.push_str(&emv_tlv("01", "12")); // Dynamic QRIS
    body.push_str(&emv_tlv("52", "4814")); // Telecom MCC
    body.push_str(&emv_tlv("53", "360")); // IDR ISO 4217
    body.push_str(&emv_tlv("54", &amount_str));
    body.push_str(&emv_tlv("58", "ID"));
    body.push_str(&emv_tlv("59", &merchant_capped));
    body.push_str(&emv_tlv("62", &emv_tlv("01", &inv_capped)));
    body.push_str("6304");

    let crc = crc16_ccitt_false(body.as_bytes());
    body.push_str(&format!("{crc:04X}"));
    Ok(body)
}

/// Computes lowercase hex HMAC-SHA256 signature over raw webhook payload bytes.
pub fn compute_webhook_signature(secret: &SecretString, payload: &[u8]) -> String {
    let mut mac = HmacSha256::new_from_slice(secret.expose_secret().as_bytes())
        .expect("HMAC-SHA256 accepts keys of any length");
    mac.update(payload);
    hex::encode(mac.finalize().into_bytes())
}

/// Verifies a hex-encoded HMAC-SHA256 webhook signature in constant time.
pub fn verify_webhook_signature(
    secret: &SecretString,
    payload: &[u8],
    signature_hex: &str,
) -> bool {
    let cleaned = signature_hex
        .trim()
        .strip_prefix("sha256=")
        .unwrap_or(signature_hex.trim());
    let Ok(provided) = hex::decode(cleaned) else {
        return false;
    };
    let Ok(mut mac) = HmacSha256::new_from_slice(secret.expose_secret().as_bytes()) else {
        return false;
    };
    mac.update(payload);
    mac.verify_slice(&provided).is_ok()
}

/// Calculates exact payment allocation against an invoice, supporting partial payments
/// and crediting any excess amount as customer deposit overpayment.
pub fn calculate_payment_settlement(
    invoice_total: Money,
    already_paid: Money,
    payment_amount: Money,
) -> Result<PaymentSettlement, BillingError> {
    if payment_amount.amount() <= Decimal::ZERO {
        return Err(BillingError::InvalidPeriod(
            "payment_amount must be strictly positive".to_string(),
        ));
    }

    let zero = Money::zero(invoice_total.currency());
    let remaining_before = if already_paid >= invoice_total {
        zero
    } else {
        invoice_total.checked_sub(already_paid)?
    };

    let (applied_to_invoice, overpayment_to_deposit) = if payment_amount >= remaining_before {
        let over = payment_amount.checked_sub(remaining_before)?;
        (remaining_before, over)
    } else {
        (payment_amount, zero)
    };

    let new_paid_total = already_paid.checked_add(applied_to_invoice)?;
    let remaining_due = if new_paid_total >= invoice_total {
        zero
    } else {
        invoice_total.checked_sub(new_paid_total)?
    };

    let new_invoice_status = if remaining_due.amount().is_zero() {
        InvoiceStatus::Paid
    } else {
        InvoiceStatus::PartiallyPaid
    };

    Ok(PaymentSettlement {
        applied_to_invoice,
        overpayment_to_deposit,
        new_paid_total,
        remaining_due,
        new_invoice_status,
    })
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
        assert!(qris.len() > 40);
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
    fn rfc4231_hmac_sha256_test_vectors() {
        // Test Case 2
        let key2 = SecretString::new("Jefe").expect("secret");
        let sig2 = compute_webhook_signature(&key2, b"what do ya want for nothing?");
        assert_eq!(
            sig2,
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
        assert!(verify_webhook_signature(
            &key2,
            b"what do ya want for nothing?",
            &sig2
        ));

        // Test Case 6: key longer than 64-byte block size
        let mut mac = HmacSha256::new_from_slice(&[0xaa; 131]).expect("hmac");
        mac.update(b"Test Using Larger Than Block-Size Key - Hash Key First");
        assert_eq!(
            hex::encode(mac.finalize().into_bytes()),
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
        );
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
