use chrono::{Datelike, NaiveDate};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum CrmPipelineError {
    #[error("invalid lead status: {0}")]
    InvalidLeadStatus(String),
    #[error("illegal lead transition from {from} to {to}")]
    IllegalLeadTransition { from: String, to: String },
    #[error("lost_reason is required when marking a lead as lost")]
    MissingLostReason,
    #[error("invalid GPS coordinates: lat={lat}, lon={lon}")]
    InvalidCoordinates { lat: String, lon: String },
    #[error("invalid contract input: {0}")]
    InvalidContract(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LeadStatus {
    New,
    Survey,
    Qualified,
    Converted,
    Lost,
}

impl LeadStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::New => "new",
            Self::Survey => "survey",
            Self::Qualified => "qualified",
            Self::Converted => "converted",
            Self::Lost => "lost",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, CrmPipelineError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "new" => Ok(Self::New),
            "survey" => Ok(Self::Survey),
            "qualified" => Ok(Self::Qualified),
            "converted" => Ok(Self::Converted),
            "lost" => Ok(Self::Lost),
            other => Err(CrmPipelineError::InvalidLeadStatus(other.to_string())),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LeadChannel {
    Whatsapp,
    Web,
    WalkIn,
    Referral,
    SalesField,
    SocialMedia,
    Other,
}

impl LeadChannel {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Whatsapp => "whatsapp",
            Self::Web => "web",
            Self::WalkIn => "walk_in",
            Self::Referral => "referral",
            Self::SalesField => "sales_field",
            Self::SocialMedia => "social_media",
            Self::Other => "other",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceChangeType {
    Upgrade,
    Downgrade,
    Relocation,
    TemporarySuspend,
}

impl ServiceChangeType {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Upgrade => "upgrade",
            Self::Downgrade => "downgrade",
            Self::Relocation => "relocation",
            Self::TemporarySuspend => "temporary_suspend",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceChangeEffectiveMode {
    ImmediateProrata,
    NextCycle,
}

impl ServiceChangeEffectiveMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::ImmediateProrata => "immediate_prorata",
            Self::NextCycle => "next_cycle",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EarlyTerminationPenalty {
    pub contract_start: NaiveDate,
    pub contract_end: NaiveDate,
    pub termination_date: NaiveDate,
    pub remaining_months: u32,
    pub penalty_amount: Decimal,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BaaDocument {
    pub baa_number: String,
    pub activation_date: NaiveDate,
    pub customer_code: String,
    pub customer_name: String,
    pub subscription_code: String,
    pub installation_address: String,
    pub package_name: String,
    pub bandwidth_label: String,
    pub odp_code: Option<String>,
    pub odp_port: Option<i32>,
    pub lock_in_months: u32,
    pub technician_name: String,
    pub customer_signer_name: String,
}

pub fn validate_lead_transition(
    _from: LeadStatus,
    _to: LeadStatus,
    _lost_reason: Option<&str>,
) -> Result<(), CrmPipelineError> {
    todo!("implement validate_lead_transition")
}

pub fn haversine_distance_meters(
    _lat1: f64,
    _lon1: f64,
    _lat2: f64,
    _lon2: f64,
) -> Result<f64, CrmPipelineError> {
    todo!("implement haversine_distance_meters")
}

pub fn estimate_drop_cable_meters(_straight_line_meters: f64) -> u32 {
    todo!("implement estimate_drop_cable_meters")
}

pub fn add_contract_months(start: NaiveDate, months: u32) -> NaiveDate {
    let total_months = (start.year() * 12 + (start.month() as i32 - 1)) + months as i32;
    let year = total_months.div_euclid(12);
    let month = (total_months.rem_euclid(12) + 1) as u32;
    let max_day = crate::billing::days_in_month(year, month).expect("valid month");
    let day = start.day().min(max_day);
    NaiveDate::from_ymd_opt(year, month, day).expect("valid clamped date")
}

pub fn calculate_early_termination_penalty(
    _monthly_mrc: Decimal,
    _contract_start: NaiveDate,
    _lock_in_months: u32,
    _termination_date: NaiveDate,
    _penalty_percent: Decimal,
) -> Result<EarlyTerminationPenalty, CrmPipelineError> {
    todo!("implement calculate_early_termination_penalty")
}

pub fn render_baa_pdf(_doc: &BaaDocument) -> Vec<u8> {
    todo!("implement render_baa_pdf")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    fn dec(s: &str) -> Decimal {
        Decimal::from_str(s).expect("valid decimal")
    }

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).expect("valid date")
    }

    #[test]
    fn lead_pipeline_enforces_valid_transitions_and_lost_reason() {
        assert!(validate_lead_transition(LeadStatus::New, LeadStatus::Survey, None).is_ok());
        assert!(validate_lead_transition(LeadStatus::Survey, LeadStatus::Qualified, None).is_ok());
        assert!(
            validate_lead_transition(LeadStatus::Qualified, LeadStatus::Converted, None).is_ok()
        );
        assert!(validate_lead_transition(
            LeadStatus::Survey,
            LeadStatus::Lost,
            Some("ODP penuh di lokasi")
        )
        .is_ok());

        // Lost without reason rejected
        assert_eq!(
            validate_lead_transition(LeadStatus::New, LeadStatus::Lost, Some("   ")),
            Err(CrmPipelineError::MissingLostReason)
        );
        // Skipping directly New -> Converted rejected
        assert!(matches!(
            validate_lead_transition(LeadStatus::New, LeadStatus::Converted, None),
            Err(CrmPipelineError::IllegalLeadTransition { .. })
        ));
        // Terminal states cannot transition
        assert!(matches!(
            validate_lead_transition(LeadStatus::Converted, LeadStatus::Lost, Some("x")),
            Err(CrmPipelineError::IllegalLeadTransition { .. })
        ));
    }

    #[test]
    fn haversine_computes_accurate_odp_distance_and_cable_estimate() {
        // Two points ~111m apart in Medan (0.001 degree latitude ~= 111.2m)
        let dist = haversine_distance_meters(3.595200, 98.672200, 3.596200, 98.672200).unwrap();
        assert!((108.0..=115.0).contains(&dist), "dist was {dist}");
        let cable = estimate_drop_cable_meters(dist);
        assert!((130..=140).contains(&cable), "cable was {cable}");

        // Invalid latitude rejected
        assert!(haversine_distance_meters(95.0, 98.0, 3.5, 98.0).is_err());
    }

    #[test]
    fn early_termination_penalty_calculates_exact_decimal_and_zero_after_lock_in() {
        // 12-month lock-in starting 2026-01-01 -> ends 2027-01-01.
        // Terminating on 2026-07-01 leaves ~184 days -> ceil(184/30) = 7? Wait: 6 months remaining!
        // Let's check: 2026-07-01 to 2027-01-01 is 6 full calendar months (184 days).
        // With 100% penalty of 300,000 MRC for 6 remaining months = 1,800,000.0000
        let early = calculate_early_termination_penalty(
            dec("300000"),
            d(2026, 1, 1),
            12,
            d(2026, 7, 1),
            dec("100"),
        )
        .unwrap();
        assert_eq!(early.contract_end, d(2027, 1, 1));
        assert_eq!(early.remaining_months, 6);
        assert_eq!(early.penalty_amount, dec("1800000.0000"));

        // Terminating on or after contract_end -> 0 penalty
        let after = calculate_early_termination_penalty(
            dec("300000"),
            d(2026, 1, 1),
            12,
            d(2027, 1, 1),
            dec("100"),
        )
        .unwrap();
        assert_eq!(after.remaining_months, 0);
        assert_eq!(after.penalty_amount, dec("0"));
    }

    #[test]
    fn baa_pdf_renders_valid_pdf_with_activation_details() {
        let doc = BaaDocument {
            baa_number: "BAA/2026/12/00001".into(),
            activation_date: d(2026, 12, 20),
            customer_code: "CUST-001".into(),
            customer_name: "PT Nusantara Fiber".into(),
            subscription_code: "SUB-001".into(),
            installation_address: "Jl. Gatot Subroto No. 10, Medan".into(),
            package_name: "Fiber Business 100M".into(),
            bandwidth_label: "100/100 Mbps".into(),
            odp_code: Some("ODP-MDN-01".into()),
            odp_port: Some(3),
            lock_in_months: 12,
            technician_name: "Budi Santoso".into(),
            customer_signer_name: "Andi Wijaya".into(),
        };
        let pdf = render_baa_pdf(&doc);
        assert!(pdf.starts_with(b"%PDF-1.4\n"));
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("BERITA ACARA AKTIVASI"));
        assert!(text.contains("BAA/2026/12/00001"));
        assert!(text.contains("PT Nusantara Fiber"));
        assert!(text.contains("ODP-MDN-01"));
        assert!(text.contains("%%EOF"));
    }
}
