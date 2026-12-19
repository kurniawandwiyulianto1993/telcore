use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{CpeOwnership, InventoryItemKind};

/// COA 1120: Piutang Usaha (AR) for CPE replacement penalty billing.
pub const COA_ACCOUNTS_RECEIVABLE_PENALTY: &str = "1120";
/// COA 4210: Pendapatan Denda Penggantian Perangkat CPE.
pub const COA_CPE_REPLACEMENT_PENALTY_REVENUE: &str = "4210";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrStatus {
    Draft,
    Submitted,
    Approved,
    Rejected,
    ConvertedToPo,
}

impl PrStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Submitted => "submitted",
            Self::Approved => "approved",
            Self::Rejected => "rejected",
            Self::ConvertedToPo => "converted_to_po",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, ProcurementError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "draft" => Ok(Self::Draft),
            "submitted" => Ok(Self::Submitted),
            "approved" => Ok(Self::Approved),
            "rejected" => Ok(Self::Rejected),
            "converted_to_po" => Ok(Self::ConvertedToPo),
            other => Err(ProcurementError::InvalidStatus(other.to_string())),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PoStatus {
    Issued,
    PartiallyReceived,
    Received,
    Cancelled,
}

impl PoStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Issued => "issued",
            Self::PartiallyReceived => "partially_received",
            Self::Received => "received",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, ProcurementError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "issued" => Ok(Self::Issued),
            "partially_received" => Ok(Self::PartiallyReceived),
            "received" => Ok(Self::Received),
            "cancelled" => Ok(Self::Cancelled),
            other => Err(ProcurementError::InvalidStatus(other.to_string())),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DismantleStatus {
    Pending,
    Assigned,
    PulledInTransit,
    ReturnedToWarehouse,
    PenaltyBilled,
    Cancelled,
}

impl DismantleStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Assigned => "assigned",
            Self::PulledInTransit => "pulled_in_transit",
            Self::ReturnedToWarehouse => "returned_to_warehouse",
            Self::PenaltyBilled => "penalty_billed",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, ProcurementError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "pending" => Ok(Self::Pending),
            "assigned" => Ok(Self::Assigned),
            "pulled_in_transit" => Ok(Self::PulledInTransit),
            "returned_to_warehouse" => Ok(Self::ReturnedToWarehouse),
            "penalty_billed" => Ok(Self::PenaltyBilled),
            "cancelled" => Ok(Self::Cancelled),
            other => Err(ProcurementError::InvalidStatus(other.to_string())),
        }
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ProcurementError {
    #[error("invalid procurement/dismantle status: {0}")]
    InvalidStatus(String),
    #[error("illegal transition from {from} to {to}")]
    IllegalTransition {
        from: &'static str,
        to: &'static str,
    },
    #[error("invalid quantity: {0}")]
    InvalidQuantity(String),
    #[error("serial validation failed: {0}")]
    InvalidSerialBatch(String),
    #[error("missing required field: {0}")]
    MissingRequiredField(&'static str),
}

pub fn validate_pr_transition(_from: PrStatus, _to: PrStatus) -> Result<(), ProcurementError> {
    todo!("implement PR transition matrix")
}

pub fn resolve_po_receipt_status(
    _ordered_qty: Decimal,
    _total_received_qty: Decimal,
) -> Result<PoStatus, ProcurementError> {
    todo!("implement PO receipt status resolution")
}

pub fn validate_goods_receipt_serials(
    _item_kind: InventoryItemKind,
    _received_qty: Decimal,
    _serials: &[(String, Option<String>)],
) -> Result<Vec<(String, Option<String>)>, ProcurementError> {
    todo!("implement bulk SN/MAC goods receipt validation")
}

pub fn is_company_owned_cpe(_ownership: CpeOwnership) -> bool {
    todo!("implement company-owned CPE predicate")
}

pub fn validate_dismantle_transition(
    _from: DismantleStatus,
    _to: DismantleStatus,
    _has_warehouse: bool,
    _penalty_amount: Option<Decimal>,
) -> Result<(), ProcurementError> {
    todo!("implement CPE dismantle transition validation")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    #[test]
    fn pr_and_po_state_machines_enforce_approval_and_receipt_bounds() {
        assert!(validate_pr_transition(PrStatus::Draft, PrStatus::Submitted).is_ok());
        assert!(validate_pr_transition(PrStatus::Submitted, PrStatus::Approved).is_ok());
        assert!(validate_pr_transition(PrStatus::Approved, PrStatus::ConvertedToPo).is_ok());
        assert!(validate_pr_transition(PrStatus::Draft, PrStatus::ConvertedToPo).is_err());
        assert!(validate_pr_transition(PrStatus::Rejected, PrStatus::Approved).is_err());

        assert_eq!(
            resolve_po_receipt_status(
                Decimal::from_str("10").unwrap(),
                Decimal::from_str("4").unwrap()
            )
            .unwrap(),
            PoStatus::PartiallyReceived
        );
        assert_eq!(
            resolve_po_receipt_status(
                Decimal::from_str("10").unwrap(),
                Decimal::from_str("10").unwrap()
            )
            .unwrap(),
            PoStatus::Received
        );
        assert!(resolve_po_receipt_status(
            Decimal::from_str("10").unwrap(),
            Decimal::from_str("11").unwrap()
        )
        .is_err());
    }

    #[test]
    fn goods_receipt_bulk_serials_normalize_and_reject_mismatches_or_duplicates() {
        let normalized = validate_goods_receipt_serials(
            InventoryItemKind::Serialized,
            Decimal::from_str("2").unwrap(),
            &[
                ("zteg-1001".to_string(), Some("aa-bb-cc-00-00-01".to_string())),
                ("zteg-1002".to_string(), Some("aabbcc000002".to_string())),
            ],
        )
        .expect("valid serialized batch");
        assert_eq!(normalized[0].0, "ZTEG-1001");
        assert_eq!(normalized[0].1.as_deref(), Some("AA:BB:CC:00:00:01"));
        assert_eq!(normalized[1].0, "ZTEG-1002");
        assert_eq!(normalized[1].1.as_deref(), Some("AA:BB:CC:00:00:02"));

        // Duplicate SN in same batch rejected
        assert!(validate_goods_receipt_serials(
            InventoryItemKind::Serialized,
            Decimal::from_str("2").unwrap(),
            &[
                ("zteg-1001".to_string(), None),
                ("ZTEG-1001".to_string(), None),
            ],
        )
        .is_err());

        // Count mismatch rejected
        assert!(validate_goods_receipt_serials(
            InventoryItemKind::Serialized,
            Decimal::from_str("3").unwrap(),
            &[("zteg-1001".to_string(), None)],
        )
        .is_err());

        // Consumable rejects serials and allows fractional meters
        assert!(validate_goods_receipt_serials(
            InventoryItemKind::Consumable,
            Decimal::from_str("125.5").unwrap(),
            &[],
        )
        .is_ok());
        assert!(validate_goods_receipt_serials(
            InventoryItemKind::Consumable,
            Decimal::from_str("10").unwrap(),
            &[("SN-1".to_string(), None)],
        )
        .is_err());
    }

    #[test]
    fn dismantle_state_machine_and_company_ownership_rules_are_enforced() {
        assert!(is_company_owned_cpe(CpeOwnership::Loaned));
        assert!(is_company_owned_cpe(CpeOwnership::Rented));
        assert!(!is_company_owned_cpe(CpeOwnership::Purchased));

        assert!(validate_dismantle_transition(
            DismantleStatus::Pending,
            DismantleStatus::Assigned,
            false,
            None,
        )
        .is_ok());
        assert!(validate_dismantle_transition(
            DismantleStatus::Assigned,
            DismantleStatus::PulledInTransit,
            false,
            None,
        )
        .is_ok());
        assert!(validate_dismantle_transition(
            DismantleStatus::PulledInTransit,
            DismantleStatus::ReturnedToWarehouse,
            false,
            None,
        )
        .is_err());
        assert!(validate_dismantle_transition(
            DismantleStatus::PulledInTransit,
            DismantleStatus::ReturnedToWarehouse,
            true,
            None,
        )
        .is_ok());
        assert!(validate_dismantle_transition(
            DismantleStatus::Assigned,
            DismantleStatus::PenaltyBilled,
            false,
            Some(Decimal::from_str("450000").unwrap()),
        )
        .is_ok());
        assert!(validate_dismantle_transition(
            DismantleStatus::Assigned,
            DismantleStatus::PenaltyBilled,
            false,
            Some(Decimal::ZERO),
        )
        .is_err());
        assert!(validate_dismantle_transition(
            DismantleStatus::ReturnedToWarehouse,
            DismantleStatus::Assigned,
            false,
            None,
        )
        .is_err());
    }
}
