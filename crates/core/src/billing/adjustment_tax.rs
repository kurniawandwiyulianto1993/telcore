use super::BillingError;
use crate::Currency;
use chrono::NaiveDate;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdjustmentType {
    CreditNote,
    DebitNote,
    SlaRestitution,
}

impl AdjustmentType {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::CreditNote => "credit_note",
            Self::DebitNote => "debit_note",
            Self::SlaRestitution => "sla_restitution",
        }
    }

    pub fn prefix(&self) -> &'static str {
        match self {
            Self::CreditNote => "CN",
            Self::DebitNote => "DN",
            Self::SlaRestitution => "SLA",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, BillingError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "credit_note" => Ok(Self::CreditNote),
            "debit_note" => Ok(Self::DebitNote),
            "sla_restitution" => Ok(Self::SlaRestitution),
            other => Err(BillingError::InvalidInput(format!(
                "unsupported adjustment_type: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdjustmentStatus {
    PendingApproval,
    Approved,
    Rejected,
}

impl AdjustmentStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::PendingApproval => "pending_approval",
            Self::Approved => "approved",
            Self::Rejected => "rejected",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, BillingError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "pending_approval" => Ok(Self::PendingApproval),
            "approved" => Ok(Self::Approved),
            "rejected" => Ok(Self::Rejected),
            other => Err(BillingError::InvalidInput(format!(
                "unsupported adjustment status: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaxMode {
    Exclusive,
    Inclusive,
}

impl TaxMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Exclusive => "exclusive",
            Self::Inclusive => "inclusive",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, BillingError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "exclusive" => Ok(Self::Exclusive),
            "inclusive" => Ok(Self::Inclusive),
            other => Err(BillingError::InvalidInput(format!(
                "unsupported tax_mode: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DppMode {
    Standard,
    NilaiLain,
}

impl DppMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::NilaiLain => "nilai_lain",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, BillingError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "standard" => Ok(Self::Standard),
            "nilai_lain" => Ok(Self::NilaiLain),
            other => Err(BillingError::InvalidInput(format!(
                "unsupported dpp_mode: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaxRule {
    pub tax_mode: TaxMode,
    pub dpp_mode: DppMode,
    pub vat_rate: Decimal,
    pub dpp_numerator: i32,
    pub dpp_denominator: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlexibleTaxBreakdown {
    pub gross_base: Decimal,
    pub dpp: Decimal,
    pub vat_amount: Decimal,
    pub total_with_vat: Decimal,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlaRestitutionInput {
    pub mrc_amount: Decimal,
    pub currency: Currency,
    pub sla_target_percent: Decimal,
    pub downtime_minutes: u32,
    pub period_total_minutes: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlaRestitutionCalculation {
    pub allowed_downtime_minutes: Decimal,
    pub excess_downtime_minutes: Decimal,
    pub restitution_amount: Decimal,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaxSubledgerEntry {
    pub invoice_id: Uuid,
    pub invoice_number: String,
    pub issue_date: NaiveDate,
    pub customer_name: String,
    pub customer_npwp: Option<String>,
    pub net_base_amount: Decimal,
    pub dpp_amount: Decimal,
    pub vat_amount: Decimal,
    pub total_amount: Decimal,
    pub currency: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoretaxExportSummary {
    pub tax_period_ym: String,
    pub seller_npwp: String,
    pub seller_name: String,
    pub npwp_entry_count: usize,
    pub non_npwp_entry_count: usize,
    pub npwp_dpp_total: Decimal,
    pub npwp_vat_total: Decimal,
    pub non_npwp_dpp_total: Decimal,
    pub non_npwp_vat_total: Decimal,
    pub grand_dpp_total: Decimal,
    pub grand_vat_total: Decimal,
    pub xml_payload: String,
    pub efaktur_csv: String,
}

pub fn determine_adjustment_initial_status(
    _adj_type: AdjustmentType,
    _amount: Decimal,
    _approval_threshold: Decimal,
) -> (AdjustmentStatus, bool) {
    unimplemented!("determine_adjustment_initial_status not implemented yet")
}

pub fn calculate_sla_restitution(
    _input: &SlaRestitutionInput,
) -> Result<SlaRestitutionCalculation, BillingError> {
    Err(BillingError::InvalidInput(
        "calculate_sla_restitution not implemented yet".to_string(),
    ))
}

pub fn calculate_tax_breakdown(
    _amount: Decimal,
    _rule: &TaxRule,
) -> Result<FlexibleTaxBreakdown, BillingError> {
    Err(BillingError::InvalidInput(
        "calculate_tax_breakdown not implemented yet".to_string(),
    ))
}

pub fn build_coretax_export(
    _tax_period_ym: &str,
    _seller_npwp: &str,
    _seller_name: &str,
    _entries: &[TaxSubledgerEntry],
) -> Result<CoretaxExportSummary, BillingError> {
    Err(BillingError::InvalidInput(
        "build_coretax_export not implemented yet".to_string(),
    ))
}

pub fn validate_coretax_xml(
    _xml: &str,
    _expected_dpp: Decimal,
    _expected_vat: Decimal,
) -> Result<(), BillingError> {
    Err(BillingError::InvalidInput(
        "validate_coretax_xml not implemented yet".to_string(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    #[test]
    fn credit_note_above_threshold_requires_manager_approval() {
        let threshold = Decimal::from_str("500000.0000").expect("th");

        let (st_small, req_small) = determine_adjustment_initial_status(
            AdjustmentType::CreditNote,
            Decimal::from_str("250000.0000").expect("250k"),
            threshold,
        );
        assert_eq!(st_small, AdjustmentStatus::Approved);
        assert!(!req_small);

        let (st_high, req_high) = determine_adjustment_initial_status(
            AdjustmentType::CreditNote,
            Decimal::from_str("750000.0000").expect("750k"),
            threshold,
        );
        assert_eq!(st_high, AdjustmentStatus::PendingApproval);
        assert!(req_high);

        let (st_sla_high, req_sla_high) = determine_adjustment_initial_status(
            AdjustmentType::SlaRestitution,
            Decimal::from_str("600000.0000").expect("600k"),
            threshold,
        );
        assert_eq!(st_sla_high, AdjustmentStatus::PendingApproval);
        assert!(req_sla_high);

        let (st_dn, req_dn) = determine_adjustment_initial_status(
            AdjustmentType::DebitNote,
            Decimal::from_str("900000.0000").expect("900k"),
            threshold,
        );
        assert_eq!(st_dn, AdjustmentStatus::Approved);
        assert!(!req_dn);
    }

    #[test]
    fn sla_restitution_computes_exact_proportional_credit_for_excess_downtime() {
        // 30-day month = 43,200 minutes. SLA 99.5% => allowed downtime = 216 minutes.
        // Actual downtime = 1,296 minutes => excess = 1,080 minutes = 2.5% of month.
        // MRC = 1,000,000.0000 => restitution = 25,000.0000 exact.
        let calc = calculate_sla_restitution(&SlaRestitutionInput {
            mrc_amount: Decimal::from_str("1000000.0000").expect("mrc"),
            currency: Currency::IDR,
            sla_target_percent: Decimal::from_str("99.500").expect("sla"),
            downtime_minutes: 1_296,
            period_total_minutes: 43_200,
        })
        .expect("sla calc");
        assert_eq!(calc.allowed_downtime_minutes.to_string(), "216.0000");
        assert_eq!(calc.excess_downtime_minutes.to_string(), "1080.0000");
        assert_eq!(calc.restitution_amount.to_string(), "25000.0000");

        // Downtime within SLA target => 0.0000 restitution
        let within = calculate_sla_restitution(&SlaRestitutionInput {
            mrc_amount: Decimal::from_str("1000000.0000").expect("mrc"),
            currency: Currency::IDR,
            sla_target_percent: Decimal::from_str("99.500").expect("sla"),
            downtime_minutes: 200,
            period_total_minutes: 43_200,
        })
        .expect("within");
        assert_eq!(within.restitution_amount.to_string(), "0.0000");
    }

    #[test]
    fn flexible_tax_supports_exclusive_inclusive_and_dpp_nilai_lain() {
        // 1. PPN 12% Exclusive with DPP Nilai Lain (11/12) => effective 11%
        let nilai_lain = TaxRule {
            tax_mode: TaxMode::Exclusive,
            dpp_mode: DppMode::NilaiLain,
            vat_rate: Decimal::from_str("0.12").expect("12%"),
            dpp_numerator: 11,
            dpp_denominator: 12,
        };
        let b1 = calculate_tax_breakdown(
            Decimal::from_str("1200000.0000").expect("1.2m"),
            &nilai_lain,
        )
        .expect("b1");
        assert_eq!(b1.gross_base.to_string(), "1200000.0000");
        assert_eq!(b1.dpp.to_string(), "1100000.0000");
        assert_eq!(b1.vat_amount.to_string(), "132000.0000");
        assert_eq!(b1.total_with_vat.to_string(), "1332000.0000");

        // 2. PPN 11% Inclusive Standard on 1,110,000 => base 1,000,000 + VAT 110,000
        let inclusive_11 = TaxRule {
            tax_mode: TaxMode::Inclusive,
            dpp_mode: DppMode::Standard,
            vat_rate: Decimal::from_str("0.11").expect("11%"),
            dpp_numerator: 1,
            dpp_denominator: 1,
        };
        let b2 = calculate_tax_breakdown(
            Decimal::from_str("1110000.0000").expect("1.11m"),
            &inclusive_11,
        )
        .expect("b2");
        assert_eq!(b2.gross_base.to_string(), "1000000.0000");
        assert_eq!(b2.dpp.to_string(), "1000000.0000");
        assert_eq!(b2.vat_amount.to_string(), "110000.0000");
        assert_eq!(b2.total_with_vat.to_string(), "1110000.0000");
    }

    #[test]
    fn coretax_export_separates_npwp_and_digunggung_and_validates_schema() {
        let entries = vec![
            TaxSubledgerEntry {
                invoice_id: Uuid::new_v4(),
                invoice_number: "INV/JKT/202603/000001".to_string(),
                issue_date: NaiveDate::from_ymd_opt(2026, 3, 1).expect("d"),
                customer_name: "PT Korporat Maju & Co".to_string(),
                customer_npwp: Some("0123456789012345".to_string()),
                net_base_amount: Decimal::from_str("1200000.0000").expect("b"),
                dpp_amount: Decimal::from_str("1100000.0000").expect("dpp"),
                vat_amount: Decimal::from_str("132000.0000").expect("vat"),
                total_amount: Decimal::from_str("1332000.0000").expect("tot"),
                currency: "IDR".to_string(),
            },
            TaxSubledgerEntry {
                invoice_id: Uuid::new_v4(),
                invoice_number: "INV/JKT/202603/000002".to_string(),
                issue_date: NaiveDate::from_ymd_opt(2026, 3, 1).expect("d"),
                customer_name: "Budi Retail".to_string(),
                customer_npwp: None,
                net_base_amount: Decimal::from_str("600000.0000").expect("b"),
                dpp_amount: Decimal::from_str("550000.0000").expect("dpp"),
                vat_amount: Decimal::from_str("66000.0000").expect("vat"),
                total_amount: Decimal::from_str("666000.0000").expect("tot"),
                currency: "IDR".to_string(),
            },
        ];

        let export = build_coretax_export(
            "2026-03",
            "0100000000000000",
            "PT Telcore Nusantara",
            &entries,
        )
        .expect("export");

        assert_eq!(export.npwp_entry_count, 1);
        assert_eq!(export.non_npwp_entry_count, 1);
        assert_eq!(export.npwp_vat_total.to_string(), "132000.0000");
        assert_eq!(export.non_npwp_vat_total.to_string(), "66000.0000");
        assert_eq!(export.grand_dpp_total.to_string(), "1650000.0000");
        assert_eq!(export.grand_vat_total.to_string(), "198000.0000");
        assert!(export.xml_payload.contains("<TaxInvoiceBulk>"));
        assert!(export.xml_payload.contains("PT Korporat Maju &amp; Co"));
        assert!(export.xml_payload.contains("<DigunggungSummary>"));
        assert!(export.efaktur_csv.contains("FK,01,0,"));
        assert!(export.efaktur_csv.contains("DIGUNGGUNG,"));

        validate_coretax_xml(
            &export.xml_payload,
            export.grand_dpp_total,
            export.grand_vat_total,
        )
        .expect("valid xml");

        // Tampered expected VAT must fail validation
        assert!(validate_coretax_xml(
            &export.xml_payload,
            export.grand_dpp_total,
            Decimal::from_str("199000.0000").expect("bad"),
        )
        .is_err());
    }
}
