pub mod b2b_finance;
pub mod catalog;
pub use b2b_finance::*;

pub mod adjustment_tax;
pub mod dunning;
pub mod payment;
pub mod pdf;

pub use adjustment_tax::{
    build_coretax_export, calculate_sla_restitution, calculate_tax_breakdown,
    determine_adjustment_initial_status, validate_coretax_xml, AdjustmentStatus, AdjustmentType,
    CoretaxExportSummary, DppMode, FlexibleTaxBreakdown, SlaRestitutionCalculation,
    SlaRestitutionInput, TaxMode, TaxRule, TaxSubledgerEntry,
};
pub use dunning::{
    calculate_late_fee, evaluate_circuit_breaker, evaluate_dunning_candidate,
    format_reminder_stage, CircuitBreakerDecision, DunningAction, DunningCandidate, DunningChannel,
    DunningEvaluation, DunningPolicyConfig,
};
pub use payment::{
    calculate_payment_settlement, compute_webhook_signature, generate_dynamic_va_number,
    generate_qris_payload, generate_static_va_number, verify_webhook_signature, PaymentChannel,
    PaymentSettlement, PaymentStatus,
};
pub use pdf::{
    format_sequential_invoice_number, invoice_pdf_storage_key, render_invoice_pdf,
    InvoicePdfDocument, InvoicePdfLineItem,
};

use crate::money::{Currency, Money, MoneyError};
use crate::trace::{IdempotencyKey, TraceError};
use chrono::{Datelike, Duration, NaiveDate};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BillingModel {
    Prepaid,
    Postpaid,
}

impl BillingModel {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Prepaid => "prepaid",
            Self::Postpaid => "postpaid",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, BillingError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "prepaid" => Ok(Self::Prepaid),
            "postpaid" => Ok(Self::Postpaid),
            other => Err(BillingError::InvalidBillingModel(other.to_string())),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BillingCycleType {
    CalendarFirst,
    Anniversary,
}

impl BillingCycleType {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::CalendarFirst => "calendar_first",
            Self::Anniversary => "anniversary",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, BillingError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "calendar_first" => Ok(Self::CalendarFirst),
            "anniversary" => Ok(Self::Anniversary),
            other => Err(BillingError::InvalidBillingCycle(other.to_string())),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InvoiceStatus {
    Issued,
    PartiallyPaid,
    Paid,
    Overdue,
    Void,
}

impl InvoiceStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Issued => "issued",
            Self::PartiallyPaid => "partially_paid",
            Self::Paid => "paid",
            Self::Overdue => "overdue",
            Self::Void => "void",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InvoiceLineKind {
    PackageMrc,
    PackageOtc,
    AddonMrc,
    AddonOtc,
    Discount,
}

impl InvoiceLineKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::PackageMrc => "package_mrc",
            Self::PackageOtc => "package_otc",
            Self::AddonMrc => "addon_mrc",
            Self::AddonOtc => "addon_otc",
            Self::Discount => "discount",
        }
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum BillingError {
    #[error("invalid billing model: {0}")]
    InvalidBillingModel(String),
    #[error("invalid billing cycle type: {0}")]
    InvalidBillingCycle(String),
    #[error("invalid billing period: {0}")]
    InvalidPeriod(String),
    #[error("invalid quantity: {0}")]
    InvalidQuantity(i32),
    #[error("invalid billing input: {0}")]
    InvalidInput(String),
    #[error("monetary calculation error: {0}")]
    Money(#[from] MoneyError),
    #[error("idempotency key error: {0}")]
    Trace(#[from] TraceError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BillingPeriod {
    pub start: NaiveDate,
    pub end: NaiveDate,
    pub cycle_days: u32,
}

impl BillingPeriod {
    pub fn period_key(&self) -> String {
        format!(
            "{}..{}",
            self.start.format("%Y-%m-%d"),
            self.end.format("%Y-%m-%d")
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BillableAddon {
    pub addon_id: Uuid,
    pub name: String,
    pub quantity: i32,
    pub mrc_unit: Money,
    pub otc_unit: Money,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubscriptionBillableItem {
    pub subscription_id: Uuid,
    pub customer_id: Uuid,
    pub currency: Currency,
    pub billing_model: BillingModel,
    pub billing_cycle_type: BillingCycleType,
    pub activation_date: NaiveDate,
    pub package_name: String,
    pub package_mrc: Money,
    pub package_otc: Money,
    pub discount_amount: Money,
    pub addons: Vec<BillableAddon>,
    pub include_otc: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InvoiceLineDraft {
    pub kind: InvoiceLineKind,
    pub description: String,
    pub quantity: i32,
    pub unit_amount: Money,
    pub line_amount: Money,
    pub is_prorated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InvoiceDraft {
    pub subscription_id: Uuid,
    pub customer_id: Uuid,
    pub idempotency_key: IdempotencyKey,
    pub billing_model: BillingModel,
    pub billing_cycle_type: BillingCycleType,
    pub period: BillingPeriod,
    pub issue_date: NaiveDate,
    pub due_date: NaiveDate,
    pub currency: Currency,
    pub subtotal_amount: Money,
    pub discount_amount: Money,
    pub total_amount: Money,
    pub is_prorated: bool,
    pub billable_days: u32,
    pub include_otc: bool,
    pub items: Vec<InvoiceLineDraft>,
}

fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0)
}

fn shift_month(year: i32, month: u32, delta: i32) -> (i32, u32) {
    let total_months = year * 12 + (month as i32 - 1) + delta;
    let new_year = total_months.div_euclid(12);
    let new_month = (total_months.rem_euclid(12) + 1) as u32;
    (new_year, new_month)
}

fn clamped_date(year: i32, month: u32, day: u32) -> Result<NaiveDate, BillingError> {
    let max_day = days_in_month(year, month)?;
    let clamped = day.min(max_day);
    NaiveDate::from_ymd_opt(year, month, clamped).ok_or_else(|| {
        BillingError::InvalidPeriod(format!("invalid date {year}-{month:02}-{clamped:02}"))
    })
}

/// Returns the exact number of calendar days in `(year, month)` (28, 29, 30, or 31).
pub fn days_in_month(year: i32, month: u32) -> Result<u32, BillingError> {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => Ok(31),
        4 | 6 | 9 | 11 => Ok(30),
        2 => Ok(if is_leap_year(year) { 29 } else { 28 }),
        _ => Err(BillingError::InvalidPeriod(format!(
            "month out of range: {month}"
        ))),
    }
}

/// Generates the deterministic idempotency key for `(subscription_id, billing_period)`.
pub fn billing_idempotency_key(
    subscription_id: Uuid,
    period: &BillingPeriod,
) -> Result<IdempotencyKey, BillingError> {
    let raw = format!("inv:{}:{}", subscription_id, period.period_key());
    Ok(IdempotencyKey::parse(&raw)?)
}

/// Resolves the target `BillingPeriod` for a subscription on `billing_run_date`.
/// Returns `Ok(None)` when the subscription is not yet eligible for billing on `billing_run_date`.
pub fn resolve_billing_period(
    model: BillingModel,
    cycle_type: BillingCycleType,
    activation_date: NaiveDate,
    billing_run_date: NaiveDate,
) -> Result<Option<BillingPeriod>, BillingError> {
    let (run_y, run_m) = (billing_run_date.year(), billing_run_date.month());

    match cycle_type {
        BillingCycleType::CalendarFirst => {
            let (target_y, target_m) = match model {
                BillingModel::Prepaid => (run_y, run_m),
                BillingModel::Postpaid => shift_month(run_y, run_m, -1),
            };
            let cycle_days = days_in_month(target_y, target_m)?;
            let start = NaiveDate::from_ymd_opt(target_y, target_m, 1)
                .ok_or_else(|| BillingError::InvalidPeriod("invalid month start".to_string()))?;
            let end = NaiveDate::from_ymd_opt(target_y, target_m, cycle_days)
                .ok_or_else(|| BillingError::InvalidPeriod("invalid month end".to_string()))?;

            if activation_date > end {
                return Ok(None);
            }

            Ok(Some(BillingPeriod {
                start,
                end,
                cycle_days,
            }))
        }
        BillingCycleType::Anniversary => {
            let anchor_day = activation_date.day();
            let cand_this_month = clamped_date(run_y, run_m, anchor_day)?;

            let (curr_start, next_start, prev_start) = if billing_run_date >= cand_this_month {
                let (ny, nm) = shift_month(run_y, run_m, 1);
                let (py, pm) = shift_month(run_y, run_m, -1);
                (
                    cand_this_month,
                    clamped_date(ny, nm, anchor_day)?,
                    clamped_date(py, pm, anchor_day)?,
                )
            } else {
                let (py, pm) = shift_month(run_y, run_m, -1);
                let (p2y, p2m) = shift_month(run_y, run_m, -2);
                (
                    clamped_date(py, pm, anchor_day)?,
                    cand_this_month,
                    clamped_date(p2y, p2m, anchor_day)?,
                )
            };

            let (start, end) = match model {
                BillingModel::Prepaid => {
                    if billing_run_date < activation_date {
                        return Ok(None);
                    }
                    (curr_start, next_start - Duration::days(1))
                }
                BillingModel::Postpaid => {
                    if billing_run_date <= activation_date {
                        return Ok(None);
                    }
                    (prev_start, curr_start - Duration::days(1))
                }
            };

            if activation_date > end || end < start {
                return Ok(None);
            }

            let cycle_days = (end - start).num_days() as u32 + 1;
            Ok(Some(BillingPeriod {
                start,
                end,
                cycle_days,
            }))
        }
    }
}

/// Calculates daily prorated amount using exact `rust_decimal` arithmetic
/// (`NUMERIC(18,4)` with `MidpointAwayFromZero` rounding).
pub fn calculate_prorata(
    monthly_amount: Money,
    billable_days: u32,
    cycle_days: u32,
) -> Result<Money, BillingError> {
    if cycle_days == 0 {
        return Err(BillingError::InvalidPeriod(
            "cycle_days must be greater than zero".to_string(),
        ));
    }
    if billable_days > cycle_days {
        return Err(BillingError::InvalidPeriod(format!(
            "billable_days ({billable_days}) exceeds cycle_days ({cycle_days})"
        )));
    }
    if billable_days == 0 {
        return Ok(Money::zero(monthly_amount.currency()));
    }
    if billable_days == cycle_days {
        return Ok(monthly_amount);
    }

    let numerator = monthly_amount
        .amount()
        .checked_mul(Decimal::from(billable_days))
        .ok_or(MoneyError::Overflow)?;
    let raw = numerator
        .checked_div(Decimal::from(cycle_days))
        .ok_or(MoneyError::Overflow)?;
    Ok(Money::new(raw, monthly_amount.currency())?)
}

/// Builds a complete invoice draft with prorated package/add-on MRC, optional OTC,
/// prorated discount (capped at subtotal), and deterministic idempotency key.
pub fn calculate_invoice_draft(
    item: &SubscriptionBillableItem,
    period: BillingPeriod,
    issue_date: NaiveDate,
    due_days: u32,
) -> Result<InvoiceDraft, BillingError> {
    if period.cycle_days == 0 || period.end < period.start {
        return Err(BillingError::InvalidPeriod(
            "invalid billing period bounds".to_string(),
        ));
    }

    let effective_start = period.start.max(item.activation_date);
    if effective_start > period.end {
        return Err(BillingError::InvalidPeriod(
            "activation_date is after billing period end".to_string(),
        ));
    }

    let billable_days = (period.end - effective_start).num_days() as u32 + 1;
    let is_prorated = billable_days < period.cycle_days;
    let idempotency_key = billing_idempotency_key(item.subscription_id, &period)?;

    let mut items = Vec::with_capacity(2 + item.addons.len() * 2);
    let mut subtotal = Money::zero(item.currency);

    // 1. Package MRC (prorated)
    let pkg_mrc = calculate_prorata(item.package_mrc, billable_days, period.cycle_days)?;
    subtotal = subtotal.checked_add(pkg_mrc)?;
    items.push(InvoiceLineDraft {
        kind: InvoiceLineKind::PackageMrc,
        description: format!("{} ({})", item.package_name, period.period_key()),
        quantity: 1,
        unit_amount: item.package_mrc,
        line_amount: pkg_mrc,
        is_prorated,
    });

    // 2. Package OTC (first invoice only, never prorated)
    if item.include_otc && !item.package_otc.amount().is_zero() {
        subtotal = subtotal.checked_add(item.package_otc)?;
        items.push(InvoiceLineDraft {
            kind: InvoiceLineKind::PackageOtc,
            description: format!("{} - Installation OTC", item.package_name),
            quantity: 1,
            unit_amount: item.package_otc,
            line_amount: item.package_otc,
            is_prorated: false,
        });
    }

    // 3. Add-ons (MRC prorated, optional OTC non-prorated)
    for addon in &item.addons {
        if addon.quantity <= 0 {
            return Err(BillingError::InvalidQuantity(addon.quantity));
        }
        let qty_dec = Decimal::from(addon.quantity);

        if !addon.mrc_unit.amount().is_zero() {
            let full_mrc_raw = addon
                .mrc_unit
                .amount()
                .checked_mul(qty_dec)
                .ok_or(MoneyError::Overflow)?;
            let full_mrc = Money::new(full_mrc_raw, item.currency)?;
            let prorated_mrc = calculate_prorata(full_mrc, billable_days, period.cycle_days)?;
            subtotal = subtotal.checked_add(prorated_mrc)?;
            items.push(InvoiceLineDraft {
                kind: InvoiceLineKind::AddonMrc,
                description: format!("Add-on: {} ({})", addon.name, period.period_key()),
                quantity: addon.quantity,
                unit_amount: addon.mrc_unit,
                line_amount: prorated_mrc,
                is_prorated,
            });
        }

        if item.include_otc && !addon.otc_unit.amount().is_zero() {
            let otc_raw = addon
                .otc_unit
                .amount()
                .checked_mul(qty_dec)
                .ok_or(MoneyError::Overflow)?;
            let otc_total = Money::new(otc_raw, item.currency)?;
            subtotal = subtotal.checked_add(otc_total)?;
            items.push(InvoiceLineDraft {
                kind: InvoiceLineKind::AddonOtc,
                description: format!("Add-on OTC: {}", addon.name),
                quantity: addon.quantity,
                unit_amount: addon.otc_unit,
                line_amount: otc_total,
                is_prorated: false,
            });
        }
    }

    // 4. Recurring discount (prorated, capped at subtotal so total >= 0)
    let prorated_discount =
        calculate_prorata(item.discount_amount, billable_days, period.cycle_days)?;
    let applied_discount = if prorated_discount > subtotal {
        subtotal
    } else {
        prorated_discount
    };

    if !applied_discount.amount().is_zero() {
        items.push(InvoiceLineDraft {
            kind: InvoiceLineKind::Discount,
            description: format!("Subscription Discount ({})", period.period_key()),
            quantity: 1,
            unit_amount: applied_discount,
            line_amount: applied_discount,
            is_prorated,
        });
    }

    let total_amount = subtotal.checked_sub(applied_discount)?;
    let due_date = issue_date + Duration::days(i64::from(due_days));

    Ok(InvoiceDraft {
        subscription_id: item.subscription_id,
        customer_id: item.customer_id,
        idempotency_key,
        billing_model: item.billing_model,
        billing_cycle_type: item.billing_cycle_type,
        period,
        issue_date,
        due_date,
        currency: item.currency,
        subtotal_amount: subtotal,
        discount_amount: applied_discount,
        total_amount,
        is_prorated,
        billable_days,
        include_otc: item.include_otc,
        items,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).expect("valid date")
    }

    fn idr(raw: &str) -> Money {
        Money::parse(raw, Currency::IDR).expect("valid IDR money")
    }

    #[test]
    fn days_in_month_handles_28_29_30_31_and_leap_year_rules() {
        assert_eq!(days_in_month(2026, 2).expect("feb 2026"), 28);
        assert_eq!(days_in_month(2024, 2).expect("feb 2024 leap"), 29);
        assert_eq!(days_in_month(2000, 2).expect("feb 2000 400-yr leap"), 29);
        assert_eq!(days_in_month(2100, 2).expect("feb 2100 century"), 28);
        assert_eq!(days_in_month(2026, 4).expect("apr 2026"), 30);
        assert_eq!(days_in_month(2026, 3).expect("mar 2026"), 31);
        assert!(days_in_month(2026, 0).is_err());
        assert!(days_in_month(2026, 13).is_err());
    }

    #[test]
    fn prorata_exact_decimal_for_28_29_30_31_day_months() {
        let mrc = idr("300000");

        // 28-day month (Feb non-leap): 14/28 = exact 150000.0000
        let p28 = calculate_prorata(mrc, 14, 28).expect("28-day");
        assert_eq!(p28.amount().to_string(), "150000.0000");

        // 29-day month (Feb leap): 15/29 * 300000 = 155172.413793... -> 155172.4138
        let p29 = calculate_prorata(mrc, 15, 29).expect("29-day");
        assert_eq!(p29.amount().to_string(), "155172.4138");

        // 30-day month (Apr): 10/30 * 300000 = exact 100000.0000
        let p30 = calculate_prorata(mrc, 10, 30).expect("30-day");
        assert_eq!(p30.amount().to_string(), "100000.0000");

        // 31-day month (Mar): 17/31 * 300000 = 164516.129032... -> 164516.1290
        let p31 = calculate_prorata(mrc, 17, 31).expect("31-day");
        assert_eq!(p31.amount().to_string(), "164516.1290");

        // Full cycle returns exact amount with zero rounding drift
        let full = calculate_prorata(idr("299999.9999"), 31, 31).expect("full");
        assert_eq!(full.amount().to_string(), "299999.9999");

        // Zero days returns 0.0000
        let zero = calculate_prorata(mrc, 0, 30).expect("zero");
        assert_eq!(zero.amount().to_string(), "0.0000");

        // Invalid inputs rejected
        assert!(calculate_prorata(mrc, 10, 0).is_err());
        assert!(calculate_prorata(mrc, 32, 31).is_err());
    }

    #[test]
    fn resolve_billing_period_supports_calendar_first_prepaid_and_postpaid() {
        // CalendarFirst Prepaid on 2026-03-01 bills March 2026 (31 days)
        let pre = resolve_billing_period(
            BillingModel::Prepaid,
            BillingCycleType::CalendarFirst,
            d(2026, 3, 15),
            d(2026, 3, 1),
        )
        .expect("resolve prepaid")
        .expect("eligible");
        assert_eq!(pre.start, d(2026, 3, 1));
        assert_eq!(pre.end, d(2026, 3, 31));
        assert_eq!(pre.cycle_days, 31);

        // CalendarFirst Postpaid on 2026-03-01 bills February 2026 (28 days)
        let post_28 = resolve_billing_period(
            BillingModel::Postpaid,
            BillingCycleType::CalendarFirst,
            d(2026, 2, 15),
            d(2026, 3, 1),
        )
        .expect("resolve postpaid feb 2026")
        .expect("eligible");
        assert_eq!(post_28.start, d(2026, 2, 1));
        assert_eq!(post_28.end, d(2026, 2, 28));
        assert_eq!(post_28.cycle_days, 28);

        // CalendarFirst Postpaid on 2024-03-01 bills leap February 2024 (29 days)
        let post_29 = resolve_billing_period(
            BillingModel::Postpaid,
            BillingCycleType::CalendarFirst,
            d(2024, 2, 10),
            d(2024, 3, 1),
        )
        .expect("resolve postpaid feb 2024")
        .expect("eligible");
        assert_eq!(post_29.start, d(2024, 2, 1));
        assert_eq!(post_29.end, d(2024, 2, 29));
        assert_eq!(post_29.cycle_days, 29);

        // Subscription activated after period end is not eligible yet
        let future_sub = resolve_billing_period(
            BillingModel::Postpaid,
            BillingCycleType::CalendarFirst,
            d(2026, 3, 1),
            d(2026, 3, 1),
        )
        .expect("resolve future");
        assert!(future_sub.is_none());
    }

    #[test]
    fn resolve_billing_period_supports_anniversary_prepaid_and_postpaid_with_month_end_clamp() {
        // Activated Jan 31, 2026 -> Prepaid run on Feb 28, 2026 enters [2026-02-28 .. 2026-03-30] (31 days)
        let ann_pre = resolve_billing_period(
            BillingModel::Prepaid,
            BillingCycleType::Anniversary,
            d(2026, 1, 31),
            d(2026, 2, 28),
        )
        .expect("anniversary prepaid")
        .expect("eligible");
        assert_eq!(ann_pre.start, d(2026, 2, 28));
        assert_eq!(ann_pre.end, d(2026, 3, 30));
        assert_eq!(ann_pre.cycle_days, 31);

        // Activated Jan 31, 2026 -> Postpaid run on Feb 28, 2026 bills completed [2026-01-31 .. 2026-02-27] (28 days)
        let ann_post = resolve_billing_period(
            BillingModel::Postpaid,
            BillingCycleType::Anniversary,
            d(2026, 1, 31),
            d(2026, 2, 28),
        )
        .expect("anniversary postpaid")
        .expect("eligible");
        assert_eq!(ann_post.start, d(2026, 1, 31));
        assert_eq!(ann_post.end, d(2026, 2, 27));
        assert_eq!(ann_post.cycle_days, 28);

        // Activated Jan 31, 2024 (leap year) -> Postpaid run on Feb 29, 2024 bills [2024-01-31 .. 2024-02-28] (29 days)
        let ann_post_leap = resolve_billing_period(
            BillingModel::Postpaid,
            BillingCycleType::Anniversary,
            d(2024, 1, 31),
            d(2024, 2, 29),
        )
        .expect("anniversary postpaid leap")
        .expect("eligible");
        assert_eq!(ann_post_leap.start, d(2024, 1, 31));
        assert_eq!(ann_post_leap.end, d(2024, 2, 28));
        assert_eq!(ann_post_leap.cycle_days, 29);

        // Postpaid run on activation date itself has no completed cycle yet
        let not_ready = resolve_billing_period(
            BillingModel::Postpaid,
            BillingCycleType::Anniversary,
            d(2026, 3, 15),
            d(2026, 3, 15),
        )
        .expect("not ready");
        assert!(not_ready.is_none());
    }

    #[test]
    fn invoice_draft_calculates_prorated_package_addons_otc_discount_and_idempotency_key() {
        let sub_id = Uuid::new_v4();
        let cust_id = Uuid::new_v4();
        let ip_addon_id = Uuid::new_v4();
        let wifi_addon_id = Uuid::new_v4();

        // April 2026 (30 days), activated April 16 -> 15 billable days (16..=30) -> exact 50% prorata
        let period = BillingPeriod {
            start: d(2026, 4, 1),
            end: d(2026, 4, 30),
            cycle_days: 30,
        };

        let item = SubscriptionBillableItem {
            subscription_id: sub_id,
            customer_id: cust_id,
            currency: Currency::IDR,
            billing_model: BillingModel::Postpaid,
            billing_cycle_type: BillingCycleType::CalendarFirst,
            activation_date: d(2026, 4, 16),
            package_name: "Fiber Home 100Mbps".to_string(),
            package_mrc: idr("400000"),
            package_otc: idr("250000"),
            discount_amount: idr("40000"),
            addons: vec![
                BillableAddon {
                    addon_id: ip_addon_id,
                    name: "Static Public IPv4".to_string(),
                    quantity: 1,
                    mrc_unit: idr("100000"),
                    otc_unit: idr("50000"),
                },
                BillableAddon {
                    addon_id: wifi_addon_id,
                    name: "Managed WiFi Mesh".to_string(),
                    quantity: 2,
                    mrc_unit: idr("50000"), // 2 * 50000 = 100000 -> prorated 50% = 50000
                    otc_unit: idr("0"),
                },
            ],
            include_otc: true,
        };

        let draft = calculate_invoice_draft(&item, period, d(2026, 5, 1), 14).expect("draft");

        assert!(draft.is_prorated);
        assert_eq!(draft.billable_days, 15);
        assert_eq!(draft.issue_date, d(2026, 5, 1));
        assert_eq!(draft.due_date, d(2026, 5, 15));
        // Package MRC: 200000, Package OTC: 250000, Addon1 MRC: 50000, Addon1 OTC: 50000, Addon2 MRC: 50000
        // Subtotal = 600000.0000
        // Discount prorated 15/30 of 40000 = 20000.0000
        // Total = 580000.0000
        assert_eq!(draft.subtotal_amount.amount().to_string(), "600000.0000");
        assert_eq!(draft.discount_amount.amount().to_string(), "20000.0000");
        assert_eq!(draft.total_amount.amount().to_string(), "580000.0000");

        let expected_key = billing_idempotency_key(sub_id, &period).expect("key");
        assert_eq!(draft.idempotency_key, expected_key);
        assert!(draft.idempotency_key.as_str().contains(&sub_id.to_string()));
        assert!(draft
            .idempotency_key
            .as_str()
            .contains("2026-04-01..2026-04-30"));
    }
}
