use chrono::{Datelike, NaiveDate};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;

const EARTH_RADIUS_METERS: f64 = 6_371_000.0;
const DROP_CABLE_ROUTING_FACTOR: f64 = 1.20;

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

/// Validates lead pipeline state transitions (`New -> Survey -> Qualified -> Converted/Lost`).
pub fn validate_lead_transition(
    from: LeadStatus,
    to: LeadStatus,
    lost_reason: Option<&str>,
) -> Result<(), CrmPipelineError> {
    let allowed = matches!(
        (from, to),
        (LeadStatus::New, LeadStatus::Survey)
            | (LeadStatus::New, LeadStatus::Qualified)
            | (LeadStatus::New, LeadStatus::Lost)
            | (LeadStatus::Survey, LeadStatus::Qualified)
            | (LeadStatus::Survey, LeadStatus::Lost)
            | (LeadStatus::Qualified, LeadStatus::Converted)
            | (LeadStatus::Qualified, LeadStatus::Lost)
    );

    if !allowed {
        return Err(CrmPipelineError::IllegalLeadTransition {
            from: from.as_str().to_string(),
            to: to.as_str().to_string(),
        });
    }

    if to == LeadStatus::Lost && lost_reason.map(str::trim).unwrap_or("").is_empty() {
        return Err(CrmPipelineError::MissingLostReason);
    }

    Ok(())
}

/// Computes great-circle Haversine distance in meters between two WGS84 GPS coordinates.
pub fn haversine_distance_meters(
    lat1: f64,
    lon1: f64,
    lat2: f64,
    lon2: f64,
) -> Result<f64, CrmPipelineError> {
    for (lat, lon) in [(lat1, lon1), (lat2, lon2)] {
        if !lat.is_finite()
            || !lon.is_finite()
            || !(-90.0..=90.0).contains(&lat)
            || !(-180.0..=180.0).contains(&lon)
        {
            return Err(CrmPipelineError::InvalidCoordinates {
                lat: lat.to_string(),
                lon: lon.to_string(),
            });
        }
    }

    let d_lat = (lat2 - lat1).to_radians();
    let d_lon = (lon2 - lon1).to_radians();
    let lat1_rad = lat1.to_radians();
    let lat2_rad = lat2.to_radians();

    let a =
        (d_lat / 2.0).sin().powi(2) + lat1_rad.cos() * lat2_rad.cos() * (d_lon / 2.0).sin().powi(2);
    let c = 2.0 * a.sqrt().atan2((1.0 - a).sqrt());
    Ok(EARTH_RADIUS_METERS * c)
}

/// Estimates fiber drop-cable length in meters from straight-line distance (20% routing/slack factor).
pub fn estimate_drop_cable_meters(straight_line_meters: f64) -> u32 {
    if !straight_line_meters.is_finite() || straight_line_meters <= 0.0 {
        return 0;
    }
    (straight_line_meters * DROP_CABLE_ROUTING_FACTOR).ceil() as u32
}

pub fn add_contract_months(start: NaiveDate, months: u32) -> NaiveDate {
    let total_months = (start.year() * 12 + (start.month() as i32 - 1)) + months as i32;
    let year = total_months.div_euclid(12);
    let month = (total_months.rem_euclid(12) + 1) as u32;
    let max_day = crate::billing::days_in_month(year, month).expect("valid month");
    let day = start.day().min(max_day);
    NaiveDate::from_ymd_opt(year, month, day).expect("valid clamped date")
}

/// Calculates exact `Decimal` early termination penalty for a lock-in contract.
pub fn calculate_early_termination_penalty(
    monthly_mrc: Decimal,
    contract_start: NaiveDate,
    lock_in_months: u32,
    termination_date: NaiveDate,
    penalty_percent: Decimal,
) -> Result<EarlyTerminationPenalty, CrmPipelineError> {
    if monthly_mrc < Decimal::ZERO {
        return Err(CrmPipelineError::InvalidContract(
            "monthly_mrc cannot be negative".into(),
        ));
    }
    if penalty_percent < Decimal::ZERO || penalty_percent > Decimal::from(100) {
        return Err(CrmPipelineError::InvalidContract(
            "penalty_percent must be in [0, 100]".into(),
        ));
    }

    let contract_end = add_contract_months(contract_start, lock_in_months);
    if lock_in_months == 0 || termination_date >= contract_end {
        return Ok(EarlyTerminationPenalty {
            contract_start,
            contract_end,
            termination_date,
            remaining_months: 0,
            penalty_amount: Decimal::ZERO,
        });
    }

    // Calendar months remaining between termination_date and contract_end (rounded up for partial months)
    let effective_start = termination_date.max(contract_start);
    let mut months = (contract_end.year() - effective_start.year()) * 12
        + (contract_end.month() as i32 - effective_start.month() as i32);
    if contract_end.day() > effective_start.day() {
        months += 1;
    }
    let remaining_months = (months.max(1) as u32).min(lock_in_months);

    let penalty_amount = (monthly_mrc * Decimal::from(remaining_months) * penalty_percent
        / Decimal::from(100))
    .round_dp(4);

    Ok(EarlyTerminationPenalty {
        contract_start,
        contract_end,
        termination_date,
        remaining_months,
        penalty_amount,
    })
}

fn pdf_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '(' => out.push_str("\\("),
            ')' => out.push_str("\\)"),
            c if c.is_ascii() && !c.is_ascii_control() => out.push(c),
            _ => out.push(' '),
        }
    }
    out
}

/// Computes a lowercase 64-character SHA-256 hex digest.
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// Encodes bytes as standard base64.
pub fn encode_base64(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// Renders a valid single-page PDF 1.4 Berita Acara Aktivasi (BAA) digital certificate.
pub fn render_baa_pdf(doc: &BaaDocument) -> Vec<u8> {
    let odp_label = match (&doc.odp_code, doc.odp_port) {
        (Some(code), Some(port)) => format!("{code} / Port {port}"),
        (Some(code), None) => code.clone(),
        _ => "-".to_string(),
    };

    let lines = vec![
        "BERITA ACARA AKTIVASI (BAA) LAYANAN INTERNET".to_string(),
        format!("Nomor BAA        : {}", doc.baa_number),
        format!("Tanggal Aktivasi : {}", doc.activation_date),
        "------------------------------------------------------------".to_string(),
        format!("Kode Pelanggan   : {}", doc.customer_code),
        format!("Nama Pelanggan   : {}", doc.customer_name),
        format!("Kode Langganan   : {}", doc.subscription_code),
        format!("Alamat Instalasi : {}", doc.installation_address),
        format!("Paket Layanan    : {}", doc.package_name),
        format!("Bandwidth        : {}", doc.bandwidth_label),
        format!("ODP / Port       : {}", odp_label),
        format!("Kontrak Minimum  : {} bulan", doc.lock_in_months),
        "------------------------------------------------------------".to_string(),
        "Dengan ini dinyatakan layanan telah aktif dan diuji dengan baik.".to_string(),
        format!(
            "Teknisi: {}   |   Pelanggan: {}",
            doc.technician_name, doc.customer_signer_name
        ),
    ];

    let mut content = String::from("BT\n/F1 11 Tf\n50 770 Td\n16 TL\n");
    for (idx, line) in lines.iter().enumerate() {
        if idx == 0 {
            content.push_str(&format!("({}) Tj\n", pdf_escape(line)));
        } else {
            content.push_str(&format!("T* ({}) Tj\n", pdf_escape(line)));
        }
    }
    content.push_str("ET\n");

    let mut pdf = Vec::new();
    pdf.extend_from_slice(b"%PDF-1.4\n");

    let objects = [
        "1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n".to_string(),
        "2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n".to_string(),
        "3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>\nendobj\n".to_string(),
        format!(
            "4 0 obj\n<< /Length {} >>\nstream\n{}endstream\nendobj\n",
            content.len(),
            content
        ),
        "5 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /Courier >>\nendobj\n".to_string(),
    ];

    let mut offsets = Vec::with_capacity(objects.len());
    for obj in &objects {
        offsets.push(pdf.len());
        pdf.extend_from_slice(obj.as_bytes());
    }

    let xref_offset = pdf.len();
    pdf.extend_from_slice(format!("xref\n0 {}\n", objects.len() + 1).as_bytes());
    pdf.extend_from_slice(b"0000000000 65535 f \n");
    for off in offsets {
        pdf.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    pdf.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{}\n%%EOF\n",
            objects.len() + 1,
            xref_offset
        )
        .as_bytes(),
    );
    pdf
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
