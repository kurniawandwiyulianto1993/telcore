use std::collections::HashSet;

use rust_decimal::prelude::ToPrimitive;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{normalize_mac_address, normalize_serial_number, CpeOwnership, InventoryItemKind};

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

pub fn validate_pr_transition(from: PrStatus, to: PrStatus) -> Result<(), ProcurementError> {
    let allowed = matches!(
        (from, to),
        (PrStatus::Draft, PrStatus::Submitted)
            | (PrStatus::Submitted, PrStatus::Approved)
            | (PrStatus::Submitted, PrStatus::Rejected)
            | (PrStatus::Approved, PrStatus::ConvertedToPo)
    );
    if !allowed {
        return Err(ProcurementError::IllegalTransition {
            from: from.as_str(),
            to: to.as_str(),
        });
    }
    Ok(())
}

pub fn resolve_po_receipt_status(
    ordered_qty: Decimal,
    total_received_qty: Decimal,
) -> Result<PoStatus, ProcurementError> {
    if ordered_qty <= Decimal::ZERO {
        return Err(ProcurementError::InvalidQuantity(
            "ordered quantity must be positive".into(),
        ));
    }
    if total_received_qty <= Decimal::ZERO {
        return Err(ProcurementError::InvalidQuantity(
            "received quantity must be positive".into(),
        ));
    }
    if total_received_qty > ordered_qty {
        return Err(ProcurementError::InvalidQuantity(format!(
            "total received ({total_received_qty}) exceeds ordered ({ordered_qty})"
        )));
    }
    if total_received_qty == ordered_qty {
        Ok(PoStatus::Received)
    } else {
        Ok(PoStatus::PartiallyReceived)
    }
}

pub fn validate_goods_receipt_serials(
    item_kind: InventoryItemKind,
    received_qty: Decimal,
    serials: &[(String, Option<String>)],
) -> Result<Vec<(String, Option<String>)>, ProcurementError> {
    if received_qty <= Decimal::ZERO {
        return Err(ProcurementError::InvalidQuantity(
            "received quantity must be positive".into(),
        ));
    }
    match item_kind {
        InventoryItemKind::Consumable => {
            if !serials.is_empty() {
                return Err(ProcurementError::InvalidSerialBatch(
                    "consumable goods receipt must not contain serial numbers".into(),
                ));
            }
            Ok(Vec::new())
        }
        InventoryItemKind::Serialized => {
            if !received_qty.fract().is_zero() {
                return Err(ProcurementError::InvalidQuantity(
                    "serialized goods receipt quantity must be a whole number".into(),
                ));
            }
            let expected = received_qty.to_usize().ok_or_else(|| {
                ProcurementError::InvalidQuantity("serialized quantity out of range".into())
            })?;
            if serials.len() != expected {
                return Err(ProcurementError::InvalidSerialBatch(format!(
                    "expected {expected} serial numbers, got {}",
                    serials.len()
                )));
            }
            let mut seen = HashSet::with_capacity(expected);
            let mut normalized = Vec::with_capacity(expected);
            for (raw_sn, raw_mac) in serials {
                let sn = normalize_serial_number(raw_sn)
                    .map_err(|e| ProcurementError::InvalidSerialBatch(e.to_string()))?;
                if !seen.insert(sn.clone()) {
                    return Err(ProcurementError::InvalidSerialBatch(format!(
                        "duplicate serial number in goods receipt batch: {sn}"
                    )));
                }
                let mac = match raw_mac.as_deref() {
                    Some(m) if !m.trim().is_empty() => Some(
                        normalize_mac_address(m)
                            .map_err(|e| ProcurementError::InvalidSerialBatch(e.to_string()))?,
                    ),
                    _ => None,
                };
                normalized.push((sn, mac));
            }
            Ok(normalized)
        }
    }
}

pub fn is_company_owned_cpe(ownership: CpeOwnership) -> bool {
    matches!(ownership, CpeOwnership::Loaned | CpeOwnership::Rented)
}

pub fn validate_dismantle_transition(
    from: DismantleStatus,
    to: DismantleStatus,
    has_warehouse: bool,
    penalty_amount: Option<Decimal>,
) -> Result<(), ProcurementError> {
    let allowed = matches!(
        (from, to),
        (DismantleStatus::Pending, DismantleStatus::Assigned)
            | (DismantleStatus::Pending, DismantleStatus::PenaltyBilled)
            | (DismantleStatus::Pending, DismantleStatus::Cancelled)
            | (DismantleStatus::Assigned, DismantleStatus::PulledInTransit)
            | (DismantleStatus::Assigned, DismantleStatus::PenaltyBilled)
            | (DismantleStatus::Assigned, DismantleStatus::Cancelled)
            | (
                DismantleStatus::PulledInTransit,
                DismantleStatus::ReturnedToWarehouse
            )
    );
    if !allowed {
        return Err(ProcurementError::IllegalTransition {
            from: from.as_str(),
            to: to.as_str(),
        });
    }
    if to == DismantleStatus::ReturnedToWarehouse && !has_warehouse {
        return Err(ProcurementError::MissingRequiredField(
            "return_warehouse_id",
        ));
    }
    if to == DismantleStatus::PenaltyBilled {
        match penalty_amount {
            Some(amt) if amt > Decimal::ZERO => {}
            _ => {
                return Err(ProcurementError::InvalidQuantity(
                    "penalty_amount must be positive when billing CPE replacement".into(),
                ));
            }
        }
    }
    Ok(())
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
                (
                    "zteg-1001".to_string(),
                    Some("aa-bb-cc-00-00-01".to_string()),
                ),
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
