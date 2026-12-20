use crate::billing::{generate_dynamic_va_number, generate_qris_payload};
use crate::catalog::SubscriptionStatus;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum PortalError {
    #[error("akses ditolak: resource bukan milik akun pelanggan ini")]
    CrossTenantAccessDenied,
    #[error("saluran pembayaran tidak valid: {0}")]
    InvalidPaymentChannel(String),
    #[error("nominal pembayaran harus lebih dari nol")]
    InvalidPaymentAmount,
    #[error("input tiket tidak valid: {0}")]
    InvalidTicketInput(String),
    #[error("pengajuan upgrade tidak valid: {0}")]
    InvalidUpgradeRequest(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PortalPaymentChannel {
    VaBca,
    VaMandiri,
    VaBni,
    VaBri,
    Qris,
}

impl PortalPaymentChannel {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::VaBca => "va_bca",
            Self::VaMandiri => "va_mandiri",
            Self::VaBni => "va_bni",
            Self::VaBri => "va_bri",
            Self::Qris => "qris",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, PortalError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "va_bca" => Ok(Self::VaBca),
            "va_mandiri" => Ok(Self::VaMandiri),
            "va_bni" => Ok(Self::VaBni),
            "va_bri" => Ok(Self::VaBri),
            "qris" => Ok(Self::Qris),
            other => Err(PortalError::InvalidPaymentChannel(other.to_string())),
        }
    }

    pub fn bank_prefix(&self) -> Option<&'static str> {
        match self {
            Self::VaBca => Some("3901"),
            Self::VaMandiri => Some("8950"),
            Self::VaBni => Some("8808"),
            Self::VaBri => Some("8881"),
            Self::Qris => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortalPaymentInstruction {
    pub channel: PortalPaymentChannel,
    pub payment_code: String,
    pub qris_payload: Option<String>,
    pub amount_due: Decimal,
    pub instructions: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidatedPortalTicketInput {
    pub category: String,
    pub subject: String,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortalCommentRecord {
    pub id: Uuid,
    pub body: String,
    pub is_internal: bool,
}

/// Strict anti-IDOR ownership guard: ensures an authenticated customer can only access
/// resources owned by their own `customer_id`.
pub fn ensure_same_customer(
    actor_customer_id: Uuid,
    resource_customer_id: Uuid,
) -> Result<(), PortalError> {
    let _ = (actor_customer_id, resource_customer_id);
    todo!("implement ensure_same_customer")
}

/// Generates a deterministic VA number or QRIS payload for a customer's unpaid invoice.
pub fn build_portal_payment_instruction(
    channel: PortalPaymentChannel,
    invoice_number: &str,
    amount_due: Decimal,
    merchant_name: &str,
) -> Result<PortalPaymentInstruction, PortalError> {
    let _ = (
        channel,
        invoice_number,
        amount_due,
        merchant_name,
        generate_dynamic_va_number,
        generate_qris_payload,
    );
    todo!("implement build_portal_payment_instruction")
}

/// Validates and normalizes customer-submitted ticket inputs.
pub fn validate_portal_ticket_input(
    category: &str,
    subject: &str,
    description: &str,
) -> Result<ValidatedPortalTicketInput, PortalError> {
    let _ = (category, subject, description);
    todo!("implement validate_portal_ticket_input")
}

/// Ensures only public comments (`is_internal == false`) are ever returned to the customer portal.
pub fn filter_customer_visible_comments(
    comments: Vec<PortalCommentRecord>,
) -> Vec<PortalCommentRecord> {
    let _ = comments;
    todo!("implement filter_customer_visible_comments")
}

/// Validates that a customer self-service upgrade targets an active subscription and a higher tier.
pub fn validate_self_service_upgrade(
    subscription_status: SubscriptionStatus,
    current_package_id: Uuid,
    target_package_id: Uuid,
    current_monthly_price: Decimal,
    target_monthly_price: Decimal,
) -> Result<(), PortalError> {
    let _ = (
        subscription_status,
        current_package_id,
        target_package_id,
        current_monthly_price,
        target_monthly_price,
    );
    todo!("implement validate_self_service_upgrade")
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal_macros::dec;

    #[test]
    fn ensure_same_customer_blocks_cross_tenant_idor() {
        let alice = Uuid::new_v4();
        let bob = Uuid::new_v4();
        assert_eq!(ensure_same_customer(alice, alice), Ok(()));
        assert_eq!(
            ensure_same_customer(alice, bob),
            Err(PortalError::CrossTenantAccessDenied)
        );
    }

    #[test]
    fn portal_payment_instruction_supports_va_and_qris_and_rejects_non_positive_amount() {
        let va = build_portal_payment_instruction(
            PortalPaymentChannel::VaBca,
            "INV-202612-00001",
            dec!(350000.0000),
            "Telcore ISP",
        )
        .expect("VA instruction");
        assert!(va.payment_code.starts_with("3901"));
        assert!(va.qris_payload.is_none());

        let qris = build_portal_payment_instruction(
            PortalPaymentChannel::Qris,
            "INV-202612-00001",
            dec!(350000.0000),
            "Telcore ISP",
        )
        .expect("QRIS instruction");
        assert!(qris.qris_payload.as_deref().unwrap_or("").starts_with("000201"));

        assert_eq!(
            build_portal_payment_instruction(
                PortalPaymentChannel::Qris,
                "INV-202612-00001",
                dec!(0.0000),
                "Telcore ISP",
            ),
            Err(PortalError::InvalidPaymentAmount)
        );
    }

    #[test]
    fn portal_ticket_validation_and_internal_comment_isolation() {
        let valid = validate_portal_ticket_input(
            "connectivity_down",
            "  Modem LOS merah  ",
            "  Internet mati sejak jam 10 pagi  ",
        )
        .expect("valid ticket");
        assert_eq!(valid.category, "connectivity_down");
        assert_eq!(valid.subject, "Modem LOS merah");

        assert!(validate_portal_ticket_input("internal_admin", "x", "y").is_err());
        assert!(validate_portal_ticket_input("slow_speed", "   ", "desc").is_err());

        let comments = vec![
            PortalCommentRecord {
                id: Uuid::new_v4(),
                body: "Teknisi sedang menuju lokasi".to_string(),
                is_internal: false,
            },
            PortalCommentRecord {
                id: Uuid::new_v4(),
                body: "INTERNAL: cek ODP-04 port 2".to_string(),
                is_internal: true,
            },
        ];
        let visible = filter_customer_visible_comments(comments);
        assert_eq!(visible.len(), 1);
        assert_eq!(visible[0].body, "Teknisi sedang menuju lokasi");
    }

    #[test]
    fn self_service_upgrade_requires_active_subscription_and_higher_tier() {
        let pkg_low = Uuid::new_v4();
        let pkg_high = Uuid::new_v4();

        assert_eq!(
            validate_self_service_upgrade(
                SubscriptionStatus::Active,
                pkg_low,
                pkg_high,
                dec!(250000.0000),
                dec!(450000.0000),
            ),
            Ok(())
        );
        assert!(validate_self_service_upgrade(
            SubscriptionStatus::Suspended,
            pkg_low,
            pkg_high,
            dec!(250000.0000),
            dec!(450000.0000),
        )
        .is_err());
        assert!(validate_self_service_upgrade(
            SubscriptionStatus::Active,
            pkg_low,
            pkg_low,
            dec!(250000.0000),
            dec!(250000.0000),
        )
        .is_err());
        assert!(validate_self_service_upgrade(
            SubscriptionStatus::Active,
            pkg_high,
            pkg_low,
            dec!(450000.0000),
            dec!(250000.0000),
        )
        .is_err());
    }
}
