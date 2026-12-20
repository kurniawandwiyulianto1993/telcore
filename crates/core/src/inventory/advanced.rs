use crate::accounting::{
    validate_journal_draft, JournalEntryDraft, JournalLineDraft, JournalReferenceType,
};
use crate::inventory::COA_INVENTORY;
use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

pub const COA_INVENTORY_OPNAME_VARIANCE: &str = "5130";

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum InventoryAdvancedError {
    #[error("input 3-way matching tidak valid: {0}")]
    InvalidThreeWayInput(String),
    #[error("transisi status RMA tidak valid: {from} -> {to}")]
    InvalidRmaTransition { from: String, to: String },
    #[error("status RMA tidak dikenal: {0}")]
    UnknownRmaStatus(String),
    #[error("kebijakan reorder point tidak valid: {0}")]
    InvalidReorderPolicy(String),
    #[error("input stock opname tidak valid: {0}")]
    InvalidOpnameInput(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThreeWayMatchStatus {
    Matched,
    NeedsReview,
    ApprovedForPayment,
    Rejected,
}

impl ThreeWayMatchStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Matched => "matched",
            Self::NeedsReview => "needs_review",
            Self::ApprovedForPayment => "approved_for_payment",
            Self::Rejected => "rejected",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreeWayMatchResult {
    pub status: ThreeWayMatchStatus,
    pub qty_variance: Decimal,
    pub unit_price_variance: Decimal,
    pub total_variance: Decimal,
    pub discrepancy_reasons: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WarrantyStatus {
    Active,
    Expired,
    Unregistered,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RmaStatus {
    Requested,
    ShippedToDistributor,
    InRepair,
    ReplacementReceived,
    Closed,
    Rejected,
}

impl RmaStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Requested => "requested",
            Self::ShippedToDistributor => "shipped_to_distributor",
            Self::InRepair => "in_repair",
            Self::ReplacementReceived => "replacement_received",
            Self::Closed => "closed",
            Self::Rejected => "rejected",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, InventoryAdvancedError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "requested" => Ok(Self::Requested),
            "shipped_to_distributor" => Ok(Self::ShippedToDistributor),
            "in_repair" => Ok(Self::InRepair),
            "replacement_received" => Ok(Self::ReplacementReceived),
            "closed" => Ok(Self::Closed),
            "rejected" => Ok(Self::Rejected),
            other => Err(InventoryAdvancedError::UnknownRmaStatus(other.to_string())),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReorderAlertProposal {
    pub current_qty: Decimal,
    pub min_stock_qty: Decimal,
    pub shortage_qty: Decimal,
    pub suggested_reorder_qty: Decimal,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StockOpnameVariance {
    pub system_qty: Decimal,
    pub counted_qty: Decimal,
    pub variance_qty: Decimal,
    pub variance_value: Decimal,
}

/// Evaluates automatic 3-Way Matching between Purchase Order, Goods Receipt, and Vendor Bill.
pub fn evaluate_three_way_match(
    po_ordered_qty: Decimal,
    gr_received_qty: Decimal,
    billed_qty: Decimal,
    po_unit_cost: Decimal,
    billed_unit_cost: Decimal,
    price_tolerance_percent: Decimal,
) -> Result<ThreeWayMatchResult, InventoryAdvancedError> {
    if po_ordered_qty <= Decimal::ZERO || billed_qty <= Decimal::ZERO {
        return Err(InventoryAdvancedError::InvalidThreeWayInput(
            "kuantitas PO dan tagihan vendor harus lebih dari nol".to_string(),
        ));
    }
    if gr_received_qty < Decimal::ZERO
        || po_unit_cost < Decimal::ZERO
        || billed_unit_cost < Decimal::ZERO
        || price_tolerance_percent < Decimal::ZERO
    {
        return Err(InventoryAdvancedError::InvalidThreeWayInput(
            "nilai GR, harga satuan, dan toleransi tidak boleh negatif".to_string(),
        ));
    }

    let qty_variance = billed_qty - gr_received_qty;
    let unit_price_variance = billed_unit_cost - po_unit_cost;
    let gr_total = gr_received_qty * po_unit_cost;
    let billed_total = billed_qty * billed_unit_cost;
    let total_variance = billed_total - gr_total;

    let mut discrepancy_reasons = Vec::new();
    if billed_qty > po_ordered_qty {
        discrepancy_reasons.push(format!(
            "kuantitas tagihan ({billed_qty}) melebihi kuantitas PO ({po_ordered_qty})"
        ));
    }
    if qty_variance != Decimal::ZERO {
        discrepancy_reasons.push(format!(
            "selisih kuantitas antara tagihan vendor ({billed_qty}) dan Goods Receipt ({gr_received_qty})"
        ));
    }

    let allowed_price_diff = (po_unit_cost * price_tolerance_percent / Decimal::new(100, 0)).abs();
    if unit_price_variance.abs() > allowed_price_diff {
        discrepancy_reasons.push(format!(
            "selisih harga satuan tagihan ({billed_unit_cost}) terhadap harga PO ({po_unit_cost})"
        ));
    }

    let status = if discrepancy_reasons.is_empty() {
        ThreeWayMatchStatus::Matched
    } else {
        ThreeWayMatchStatus::NeedsReview
    };

    Ok(ThreeWayMatchResult {
        status,
        qty_variance,
        unit_price_variance,
        total_variance,
        discrepancy_reasons,
    })
}

/// Computes vendor lead time in whole non-negative days between PO issuance and Goods Receipt.
pub fn compute_vendor_lead_time_days(
    po_issued_at: DateTime<Utc>,
    gr_received_at: DateTime<Utc>,
) -> i32 {
    let diff = (gr_received_at - po_issued_at).num_days();
    diff.max(0) as i32
}

/// Evaluates manufacturer warranty status as of `as_of_date`.
pub fn evaluate_warranty_status(
    warranty_end_date: Option<NaiveDate>,
    as_of_date: NaiveDate,
) -> WarrantyStatus {
    match warranty_end_date {
        Some(end_date) if end_date >= as_of_date => WarrantyStatus::Active,
        Some(_) => WarrantyStatus::Expired,
        None => WarrantyStatus::Unregistered,
    }
}

/// Enforces valid distributor RMA lifecycle transitions.
pub fn validate_rma_transition(
    from: RmaStatus,
    to: RmaStatus,
) -> Result<(), InventoryAdvancedError> {
    let allowed = matches!(
        (from, to),
        (RmaStatus::Requested, RmaStatus::ShippedToDistributor)
            | (RmaStatus::Requested, RmaStatus::Rejected)
            | (RmaStatus::ShippedToDistributor, RmaStatus::InRepair)
            | (
                RmaStatus::ShippedToDistributor,
                RmaStatus::ReplacementReceived
            )
            | (RmaStatus::ShippedToDistributor, RmaStatus::Rejected)
            | (RmaStatus::InRepair, RmaStatus::ReplacementReceived)
            | (RmaStatus::InRepair, RmaStatus::Rejected)
            | (RmaStatus::ReplacementReceived, RmaStatus::Closed)
    );
    if !allowed {
        return Err(InventoryAdvancedError::InvalidRmaTransition {
            from: from.as_str().to_string(),
            to: to.as_str().to_string(),
        });
    }
    Ok(())
}

/// Evaluates whether warehouse stock has dropped below the minimum reorder threshold.
pub fn evaluate_reorder_point(
    current_qty: Decimal,
    min_stock_qty: Decimal,
    reorder_qty: Decimal,
) -> Result<Option<ReorderAlertProposal>, InventoryAdvancedError> {
    if current_qty < Decimal::ZERO || min_stock_qty <= Decimal::ZERO || reorder_qty <= Decimal::ZERO
    {
        return Err(InventoryAdvancedError::InvalidReorderPolicy(
            "current_qty >= 0 serta min_stock_qty dan reorder_qty harus > 0".to_string(),
        ));
    }
    if current_qty < min_stock_qty {
        Ok(Some(ReorderAlertProposal {
            current_qty,
            min_stock_qty,
            shortage_qty: min_stock_qty - current_qty,
            suggested_reorder_qty: reorder_qty,
        }))
    } else {
        Ok(None)
    }
}

/// Computes stock opname variance in exact Decimal.
pub fn compute_stock_opname_variance(
    system_qty: Decimal,
    counted_qty: Decimal,
    unit_cost: Decimal,
) -> Result<StockOpnameVariance, InventoryAdvancedError> {
    if system_qty < Decimal::ZERO || counted_qty < Decimal::ZERO || unit_cost < Decimal::ZERO {
        return Err(InventoryAdvancedError::InvalidOpnameInput(
            "system_qty, counted_qty, dan unit_cost tidak boleh negatif".to_string(),
        ));
    }
    let variance_qty = counted_qty - system_qty;
    let variance_value = (variance_qty * unit_cost).round_dp(4);
    Ok(StockOpnameVariance {
        system_qty,
        counted_qty,
        variance_qty,
        variance_value,
    })
}

/// Builds a strictly balanced double-entry adjustment journal for a non-zero stock opname variance.
pub fn build_stock_opname_adjustment_journal(
    opname_session_id: Uuid,
    entry_date: NaiveDate,
    description: &str,
    variance: &StockOpnameVariance,
) -> Result<Option<JournalEntryDraft>, InventoryAdvancedError> {
    if variance.variance_value == Decimal::ZERO {
        return Ok(None);
    }

    let abs_amount = variance.variance_value.abs();
    let lines = if variance.variance_value < Decimal::ZERO {
        // Stock shortage: Debit Variance Expense (5130), Credit Inventory Asset (1130)
        vec![
            JournalLineDraft {
                account_code: COA_INVENTORY_OPNAME_VARIANCE.to_string(),
                debit: abs_amount,
                credit: Decimal::ZERO,
                memo: "Selisih kurang stock opname".to_string(),
            },
            JournalLineDraft {
                account_code: COA_INVENTORY.to_string(),
                debit: Decimal::ZERO,
                credit: abs_amount,
                memo: "Penurunan persediaan hasil stock opname".to_string(),
            },
        ]
    } else {
        // Stock surplus: Debit Inventory Asset (1130), Credit Variance Expense (5130)
        vec![
            JournalLineDraft {
                account_code: COA_INVENTORY.to_string(),
                debit: abs_amount,
                credit: Decimal::ZERO,
                memo: "Penambahan persediaan hasil stock opname".to_string(),
            },
            JournalLineDraft {
                account_code: COA_INVENTORY_OPNAME_VARIANCE.to_string(),
                debit: Decimal::ZERO,
                credit: abs_amount,
                memo: "Selisih lebih stock opname".to_string(),
            },
        ]
    };

    let draft = JournalEntryDraft {
        entry_date,
        reference_type: JournalReferenceType::InventoryOpnameAdjustment,
        reference_id: opname_session_id,
        customer_id: None,
        branch_id: None,
        currency: "IDR".to_string(),
        description: description.trim().to_string(),
        idempotency_key: format!("opname-adj-{opname_session_id}"),
        lines,
    };

    validate_journal_draft(&draft)
        .map_err(|e| InventoryAdvancedError::InvalidOpnameInput(e.to_string()))?;

    Ok(Some(draft))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn three_way_matching_flags_qty_and_price_discrepancies_for_review() {
        let exact = evaluate_three_way_match(
            Decimal::new(10, 0),
            Decimal::new(10, 0),
            Decimal::new(10, 0),
            Decimal::new(250000, 0),
            Decimal::new(250000, 0),
            Decimal::ZERO,
        )
        .expect("exact match");
        assert_eq!(exact.status, ThreeWayMatchStatus::Matched);
        assert!(exact.discrepancy_reasons.is_empty());

        let mismatch = evaluate_three_way_match(
            Decimal::new(10, 0),
            Decimal::new(8, 0),
            Decimal::new(10, 0),
            Decimal::new(250000, 0),
            Decimal::new(275000, 0),
            Decimal::ZERO,
        )
        .expect("mismatch");
        assert_eq!(mismatch.status, ThreeWayMatchStatus::NeedsReview);
        assert_eq!(mismatch.qty_variance, Decimal::new(2, 0));
        assert_eq!(mismatch.unit_price_variance, Decimal::new(25000, 0));
        assert!(mismatch.discrepancy_reasons.len() >= 2);

        let issued = Utc.with_ymd_and_hms(2026, 12, 1, 9, 0, 0).unwrap();
        let received = Utc.with_ymd_and_hms(2026, 12, 5, 14, 0, 0).unwrap();
        assert_eq!(compute_vendor_lead_time_days(issued, received), 4);
    }

    #[test]
    fn warranty_status_and_rma_state_machine_enforce_rules() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 20).unwrap();
        assert_eq!(
            evaluate_warranty_status(Some(NaiveDate::from_ymd_opt(2027, 6, 1).unwrap()), today),
            WarrantyStatus::Active
        );
        assert_eq!(
            evaluate_warranty_status(Some(NaiveDate::from_ymd_opt(2026, 11, 30).unwrap()), today),
            WarrantyStatus::Expired
        );
        assert_eq!(
            evaluate_warranty_status(None, today),
            WarrantyStatus::Unregistered
        );

        assert!(
            validate_rma_transition(RmaStatus::Requested, RmaStatus::ShippedToDistributor).is_ok()
        );
        assert!(validate_rma_transition(
            RmaStatus::ShippedToDistributor,
            RmaStatus::ReplacementReceived
        )
        .is_ok());
        assert!(validate_rma_transition(RmaStatus::ReplacementReceived, RmaStatus::Closed).is_ok());
        assert!(validate_rma_transition(RmaStatus::Closed, RmaStatus::InRepair).is_err());
    }

    #[test]
    fn reorder_point_triggers_alert_below_minimum_threshold() {
        let none = evaluate_reorder_point(
            Decimal::new(15, 0),
            Decimal::new(10, 0),
            Decimal::new(20, 0),
        )
        .expect("above min");
        assert!(none.is_none());

        let alert =
            evaluate_reorder_point(Decimal::new(4, 0), Decimal::new(10, 0), Decimal::new(25, 0))
                .expect("below min")
                .expect("should alert");
        assert_eq!(alert.shortage_qty, Decimal::new(6, 0));
        assert_eq!(alert.suggested_reorder_qty, Decimal::new(25, 0));
    }

    #[test]
    fn stock_opname_variance_builds_balanced_adjustment_journal() {
        let var = compute_stock_opname_variance(
            Decimal::new(20, 0),
            Decimal::new(18, 0),
            Decimal::new(150000, 0),
        )
        .expect("variance");
        assert_eq!(var.variance_qty, Decimal::new(-2, 0));
        assert_eq!(var.variance_value, Decimal::new(-300000, 0));

        let journal = build_stock_opname_adjustment_journal(
            Uuid::new_v4(),
            NaiveDate::from_ymd_opt(2026, 12, 20).unwrap(),
            "Stock opname selisih ONT",
            &var,
        )
        .expect("journal")
        .expect("non-zero journal");
        let total_debit: Decimal = journal.lines.iter().map(|l| l.debit).sum();
        let total_credit: Decimal = journal.lines.iter().map(|l| l.credit).sum();
        assert_eq!(total_debit, Decimal::new(300000, 0));
        assert_eq!(total_credit, Decimal::new(300000, 0));
    }
}
