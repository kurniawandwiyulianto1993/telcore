pub mod advanced;
pub mod procurement;

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const COA_INVENTORY: &str = "1130";
pub const COA_INVENTORY_GRNI: &str = "2140";
pub const COA_INSTALLATION_COGS: &str = "5110";
pub const COA_INVENTORY_SCRAP_EXPENSE: &str = "5120";

#[derive(Debug, Error, PartialEq, Eq)]
pub enum InventoryError {
    #[error("invalid serial number: {0}")]
    InvalidSerialNumber(String),
    #[error("invalid MAC address: {0}")]
    InvalidMacAddress(String),
    #[error("invalid CPE status: {0}")]
    InvalidCpeStatus(String),
    #[error("illegal CPE transition from {from} to {to}")]
    IllegalCpeTransition { from: String, to: String },
    #[error("subscription_id is required when installing CPE")]
    MissingSubscriptionForInstall,
    #[error("invalid stock quantity or unit cost: {0}")]
    InvalidValuation(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WarehouseKind {
    Central,
    BranchPop,
    VanStock,
}

impl WarehouseKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Central => "central",
            Self::BranchPop => "branch_pop",
            Self::VanStock => "van_stock",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InventoryItemKind {
    Serialized,
    Consumable,
}

impl InventoryItemKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Serialized => "serialized",
            Self::Consumable => "consumable",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CpeOwnership {
    Loaned,
    Rented,
    Purchased,
}

impl CpeOwnership {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Loaned => "loaned",
            Self::Rented => "rented",
            Self::Purchased => "purchased",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CpeStatus {
    InWarehouse,
    Reserved,
    WithTechnician,
    Installed,
    PulledReturned,
    Rma,
    Scrap,
}

impl CpeStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::InWarehouse => "in_warehouse",
            Self::Reserved => "reserved",
            Self::WithTechnician => "with_technician",
            Self::Installed => "installed",
            Self::PulledReturned => "pulled_returned",
            Self::Rma => "rma",
            Self::Scrap => "scrap",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, InventoryError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "in_warehouse" => Ok(Self::InWarehouse),
            "reserved" => Ok(Self::Reserved),
            "with_technician" => Ok(Self::WithTechnician),
            "installed" => Ok(Self::Installed),
            "pulled_returned" => Ok(Self::PulledReturned),
            "rma" => Ok(Self::Rma),
            "scrap" => Ok(Self::Scrap),
            other => Err(InventoryError::InvalidCpeStatus(other.to_string())),
        }
    }
}

/// Normalizes a device serial number (trimmed, uppercase, non-empty, ASCII printable, max 64 chars).
pub fn normalize_serial_number(raw: &str) -> Result<String, InventoryError> {
    let trimmed = raw.trim().to_ascii_uppercase();
    if trimmed.is_empty() || trimmed.len() > 64 {
        return Err(InventoryError::InvalidSerialNumber(raw.to_string()));
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return Err(InventoryError::InvalidSerialNumber(raw.to_string()));
    }
    Ok(trimmed)
}

/// Normalizes a 48-bit MAC address into canonical uppercase colon-separated form (`AA:BB:CC:DD:EE:FF`).
pub fn normalize_mac_address(raw: &str) -> Result<String, InventoryError> {
    let hex_only: String = raw
        .trim()
        .chars()
        .filter(|c| !matches!(c, ':' | '-' | '.'))
        .collect();
    if hex_only.len() != 12 || !hex_only.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(InventoryError::InvalidMacAddress(raw.to_string()));
    }
    let upper = hex_only.to_ascii_uppercase();
    let bytes = upper.as_bytes();
    let mut parts = Vec::with_capacity(6);
    for pair in bytes.as_chunks::<2>().0 {
        parts.push(std::str::from_utf8(pair).expect("ascii hex"));
    }
    Ok(parts.join(":"))
}

/// Validates CPE device lifecycle state transitions and enforces subscription binding on install.
pub fn validate_cpe_transition(
    from: CpeStatus,
    to: CpeStatus,
    subscription_id_present: bool,
) -> Result<(), InventoryError> {
    let allowed = matches!(
        (from, to),
        (CpeStatus::InWarehouse, CpeStatus::Reserved)
            | (CpeStatus::InWarehouse, CpeStatus::WithTechnician)
            | (CpeStatus::InWarehouse, CpeStatus::Rma)
            | (CpeStatus::InWarehouse, CpeStatus::Scrap)
            | (CpeStatus::Reserved, CpeStatus::WithTechnician)
            | (CpeStatus::Reserved, CpeStatus::InWarehouse)
            | (CpeStatus::WithTechnician, CpeStatus::Installed)
            | (CpeStatus::WithTechnician, CpeStatus::InWarehouse)
            | (CpeStatus::Installed, CpeStatus::PulledReturned)
            | (CpeStatus::PulledReturned, CpeStatus::InWarehouse)
            | (CpeStatus::PulledReturned, CpeStatus::Rma)
            | (CpeStatus::PulledReturned, CpeStatus::Scrap)
            | (CpeStatus::Rma, CpeStatus::InWarehouse)
            | (CpeStatus::Rma, CpeStatus::Scrap)
    );
    if !allowed {
        return Err(InventoryError::IllegalCpeTransition {
            from: from.as_str().to_string(),
            to: to.as_str().to_string(),
        });
    }
    if to == CpeStatus::Installed && !subscription_id_present {
        return Err(InventoryError::MissingSubscriptionForInstall);
    }
    Ok(())
}

/// Computes exact `Decimal` stock valuation (`quantity * unit_cost`), rounded to 4 decimal places.
pub fn calculate_stock_value(
    quantity: Decimal,
    unit_cost: Decimal,
) -> Result<Decimal, InventoryError> {
    if quantity <= Decimal::ZERO {
        return Err(InventoryError::InvalidValuation(
            "quantity must be positive".into(),
        ));
    }
    if unit_cost < Decimal::ZERO {
        return Err(InventoryError::InvalidValuation(
            "unit_cost cannot be negative".into(),
        ));
    }
    Ok((quantity * unit_cost).round_dp(4))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    fn dec(s: &str) -> Decimal {
        Decimal::from_str(s).expect("valid decimal")
    }

    #[test]
    fn serial_number_and_mac_normalize_and_validate() {
        assert_eq!(
            normalize_serial_number("  hw-ont-2026a1 ").unwrap(),
            "HW-ONT-2026A1"
        );
        assert!(normalize_serial_number("   ").is_err());

        assert_eq!(
            normalize_mac_address("aa-bb-cc-dd-ee-ff").unwrap(),
            "AA:BB:CC:DD:EE:FF"
        );
        assert_eq!(
            normalize_mac_address("aabb.ccdd.eeff").unwrap(),
            "AA:BB:CC:DD:EE:FF"
        );
        assert!(normalize_mac_address("ZZ:BB:CC:DD:EE:FF").is_err());
        assert!(normalize_mac_address("AA:BB:CC").is_err());
    }

    #[test]
    fn cpe_state_machine_enforces_lifecycle_and_subscription_binding() {
        assert!(
            validate_cpe_transition(CpeStatus::InWarehouse, CpeStatus::Reserved, false).is_ok()
        );
        assert!(
            validate_cpe_transition(CpeStatus::Reserved, CpeStatus::WithTechnician, false).is_ok()
        );
        // Installing requires subscription_id
        assert_eq!(
            validate_cpe_transition(CpeStatus::WithTechnician, CpeStatus::Installed, false),
            Err(InventoryError::MissingSubscriptionForInstall)
        );
        assert!(
            validate_cpe_transition(CpeStatus::WithTechnician, CpeStatus::Installed, true).is_ok()
        );
        assert!(
            validate_cpe_transition(CpeStatus::Installed, CpeStatus::PulledReturned, false).is_ok()
        );
        assert!(validate_cpe_transition(CpeStatus::PulledReturned, CpeStatus::Rma, false).is_ok());
        assert!(validate_cpe_transition(CpeStatus::Rma, CpeStatus::Scrap, false).is_ok());

        // Scrap is terminal
        assert!(matches!(
            validate_cpe_transition(CpeStatus::Scrap, CpeStatus::InWarehouse, false),
            Err(InventoryError::IllegalCpeTransition { .. })
        ));
        // Direct InWarehouse -> Installed is illegal (must go via technician)
        assert!(matches!(
            validate_cpe_transition(CpeStatus::InWarehouse, CpeStatus::Installed, true),
            Err(InventoryError::IllegalCpeTransition { .. })
        ));
    }

    #[test]
    fn stock_value_computes_exact_decimal_and_rejects_negatives() {
        assert_eq!(
            calculate_stock_value(dec("125.5"), dec("2400")).unwrap(),
            dec("301200.0000")
        );
        assert!(calculate_stock_value(dec("-1"), dec("1000")).is_err());
        assert!(calculate_stock_value(dec("10"), dec("-500")).is_err());
    }
}
