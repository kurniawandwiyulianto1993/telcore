use super::BillingError;
use crate::Currency;
use chrono::NaiveDate;
use rust_decimal::{Decimal, RoundingStrategy};
use serde::{Deserialize, Serialize};
use std::str::FromStr;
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

fn round4(val: Decimal) -> Decimal {
    let mut r = val.round_dp_with_strategy(4, RoundingStrategy::MidpointAwayFromZero);
    r.rescale(4);
    r
}

fn escape_xml(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    out
}

fn escape_csv(input: &str) -> String {
    if input.contains(',') || input.contains('"') || input.contains('\n') {
        format!("\"{}\"", input.replace('"', "\"\""))
    } else {
        input.to_string()
    }
}

/// Determines initial status and whether manager approval is required for a billing adjustment.
/// Credit Notes and SLA Restitutions exceeding `approval_threshold` MUST enter `PendingApproval`.
pub fn determine_adjustment_initial_status(
    adj_type: AdjustmentType,
    amount: Decimal,
    approval_threshold: Decimal,
) -> (AdjustmentStatus, bool) {
    match adj_type {
        AdjustmentType::CreditNote | AdjustmentType::SlaRestitution => {
            if amount > approval_threshold {
                (AdjustmentStatus::PendingApproval, true)
            } else {
                (AdjustmentStatus::Approved, false)
            }
        }
        AdjustmentType::DebitNote => (AdjustmentStatus::Approved, false),
    }
}

/// Computes exact proportional SLA restitution credit for downtime exceeding the SLA target.
pub fn calculate_sla_restitution(
    input: &SlaRestitutionInput,
) -> Result<SlaRestitutionCalculation, BillingError> {
    if input.mrc_amount < Decimal::ZERO {
        return Err(BillingError::InvalidInput(
            "mrc_amount must be non-negative".to_string(),
        ));
    }
    if input.period_total_minutes == 0 {
        return Err(BillingError::InvalidInput(
            "period_total_minutes must be > 0".to_string(),
        ));
    }
    let hundred = Decimal::from(100);
    if input.sla_target_percent <= Decimal::ZERO || input.sla_target_percent > hundred {
        return Err(BillingError::InvalidInput(
            "sla_target_percent must be in (0, 100]".to_string(),
        ));
    }

    let period_dec = Decimal::from(input.period_total_minutes);
    let downtime_dec = Decimal::from(input.downtime_minutes);
    let allowed = round4(period_dec * (hundred - input.sla_target_percent) / hundred);

    if downtime_dec <= allowed {
        return Ok(SlaRestitutionCalculation {
            allowed_downtime_minutes: allowed,
            excess_downtime_minutes: round4(Decimal::ZERO),
            restitution_amount: round4(Decimal::ZERO),
        });
    }

    let excess = round4(downtime_dec - allowed);
    let raw_restitution = (input.mrc_amount * excess) / period_dec;
    let capped = raw_restitution.min(input.mrc_amount);

    Ok(SlaRestitutionCalculation {
        allowed_downtime_minutes: allowed,
        excess_downtime_minutes: excess,
        restitution_amount: round4(capped),
    })
}

/// Computes flexible Indonesian VAT (PPN) breakdown supporting exclusive/inclusive pricing
/// and Standard vs DPP Nilai Lain (e.g. 11/12 * 12% = 11% effective per PMK 131/2024).
pub fn calculate_tax_breakdown(
    amount: Decimal,
    rule: &TaxRule,
) -> Result<FlexibleTaxBreakdown, BillingError> {
    if amount < Decimal::ZERO {
        return Err(BillingError::InvalidInput(
            "taxable amount must be non-negative".to_string(),
        ));
    }
    if rule.vat_rate < Decimal::ZERO || rule.vat_rate > Decimal::ONE {
        return Err(BillingError::InvalidInput(
            "vat_rate must be between 0 and 1".to_string(),
        ));
    }
    if rule.dpp_numerator <= 0 || rule.dpp_denominator <= 0 {
        return Err(BillingError::InvalidInput(
            "dpp_numerator and dpp_denominator must be > 0".to_string(),
        ));
    }

    let num = Decimal::from(rule.dpp_numerator);
    let den = Decimal::from(rule.dpp_denominator);

    let effective_rate = match rule.dpp_mode {
        DppMode::Standard => rule.vat_rate,
        DppMode::NilaiLain => (rule.vat_rate * num) / den,
    };

    match rule.tax_mode {
        TaxMode::Exclusive => {
            let gross_base = round4(amount);
            let dpp = match rule.dpp_mode {
                DppMode::Standard => gross_base,
                DppMode::NilaiLain => round4((gross_base * num) / den),
            };
            let vat_amount = round4(dpp * rule.vat_rate);
            let total_with_vat = round4(gross_base + vat_amount);
            Ok(FlexibleTaxBreakdown {
                gross_base,
                dpp,
                vat_amount,
                total_with_vat,
            })
        }
        TaxMode::Inclusive => {
            let total_with_vat = round4(amount);
            let gross_base = round4(total_with_vat / (Decimal::ONE + effective_rate));
            let dpp = match rule.dpp_mode {
                DppMode::Standard => gross_base,
                DppMode::NilaiLain => round4((gross_base * num) / den),
            };
            let vat_amount = round4(total_with_vat - gross_base);
            Ok(FlexibleTaxBreakdown {
                gross_base,
                dpp,
                vat_amount,
                total_with_vat,
            })
        }
    }
}

/// Builds a Coretax XML (`<TaxInvoiceBulk>`) and e-Faktur CSV export separating NPWP customers
/// (individual tax invoices) from non-NPWP customers (Digunggung summary).
pub fn build_coretax_export(
    tax_period_ym: &str,
    seller_npwp: &str,
    seller_name: &str,
    entries: &[TaxSubledgerEntry],
) -> Result<CoretaxExportSummary, BillingError> {
    let period = tax_period_ym.trim();
    if period.len() != 7 || period.as_bytes()[4] != b'-' {
        return Err(BillingError::InvalidInput(
            "tax_period_ym must follow YYYY-MM format".to_string(),
        ));
    }
    let clean_seller_npwp: String = seller_npwp.chars().filter(|c| c.is_ascii_digit()).collect();
    if clean_seller_npwp.len() != 15 && clean_seller_npwp.len() != 16 {
        return Err(BillingError::InvalidInput(
            "seller_npwp must contain 15 or 16 digits".to_string(),
        ));
    }

    let mut npwp_entries = Vec::new();
    let mut non_npwp_entries = Vec::new();

    for entry in entries {
        let clean_npwp = entry
            .customer_npwp
            .as_deref()
            .map(|s| s.chars().filter(|c| c.is_ascii_digit()).collect::<String>())
            .filter(|s| s.len() == 15 || s.len() == 16);
        if let Some(tin) = clean_npwp {
            npwp_entries.push((entry, tin));
        } else {
            non_npwp_entries.push(entry);
        }
    }

    let mut npwp_dpp_total = round4(Decimal::ZERO);
    let mut npwp_vat_total = round4(Decimal::ZERO);
    for (e, _) in &npwp_entries {
        npwp_dpp_total = round4(npwp_dpp_total + e.dpp_amount);
        npwp_vat_total = round4(npwp_vat_total + e.vat_amount);
    }

    let mut non_npwp_dpp_total = round4(Decimal::ZERO);
    let mut non_npwp_vat_total = round4(Decimal::ZERO);
    for e in &non_npwp_entries {
        non_npwp_dpp_total = round4(non_npwp_dpp_total + e.dpp_amount);
        non_npwp_vat_total = round4(non_npwp_vat_total + e.vat_amount);
    }

    let grand_dpp_total = round4(npwp_dpp_total + non_npwp_dpp_total);
    let grand_vat_total = round4(npwp_vat_total + non_npwp_vat_total);

    // Build Coretax XML
    let mut xml = String::new();
    xml.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    xml.push_str("<TaxInvoiceBulk>\n");
    xml.push_str(&format!(
        "  <TIN>{}</TIN>\n",
        escape_xml(&clean_seller_npwp)
    ));
    xml.push_str(&format!(
        "  <SellerName>{}</SellerName>\n",
        escape_xml(seller_name)
    ));
    xml.push_str(&format!(
        "  <TaxPeriod>{}</TaxPeriod>\n",
        escape_xml(period)
    ));
    xml.push_str("  <ListOfTaxInvoice>\n");
    for (e, tin) in &npwp_entries {
        xml.push_str("    <TaxInvoice>\n");
        xml.push_str(&format!(
            "      <TaxInvoiceDate>{}</TaxInvoiceDate>\n",
            e.issue_date.format("%Y-%m-%d")
        ));
        xml.push_str("      <TaxInvoiceOpt>Normal</TaxInvoiceOpt>\n");
        xml.push_str("      <TrxCode>01</TrxCode>\n");
        xml.push_str(&format!(
            "      <RefDesc>{}</RefDesc>\n",
            escape_xml(&e.invoice_number)
        ));
        xml.push_str(&format!("      <BuyerTin>{}</BuyerTin>\n", escape_xml(tin)));
        xml.push_str(&format!(
            "      <BuyerName>{}</BuyerName>\n",
            escape_xml(&e.customer_name)
        ));
        xml.push_str(&format!(
            "      <GrossBase>{}</GrossBase>\n",
            round4(e.net_base_amount)
        ));
        xml.push_str(&format!(
            "      <OtherTaxBase>{}</OtherTaxBase>\n",
            round4(e.dpp_amount)
        ));
        xml.push_str(&format!("      <VAT>{}</VAT>\n", round4(e.vat_amount)));
        xml.push_str("    </TaxInvoice>\n");
    }
    xml.push_str("  </ListOfTaxInvoice>\n");

    xml.push_str("  <DigunggungSummary>\n");
    xml.push_str("    <BuyerTin>0000000000000000</BuyerTin>\n");
    xml.push_str(&format!(
        "    <DocumentCount>{}</DocumentCount>\n",
        non_npwp_entries.len()
    ));
    xml.push_str(&format!(
        "    <TotalTaxBase>{}</TotalTaxBase>\n",
        non_npwp_dpp_total
    ));
    xml.push_str(&format!(
        "    <TotalVAT>{}</TotalVAT>\n",
        non_npwp_vat_total
    ));
    xml.push_str("  </DigunggungSummary>\n");

    xml.push_str("  <Summary>\n");
    xml.push_str(&format!(
        "    <NpwpDocumentCount>{}</NpwpDocumentCount>\n",
        npwp_entries.len()
    ));
    xml.push_str(&format!(
        "    <NonNpwpDocumentCount>{}</NonNpwpDocumentCount>\n",
        non_npwp_entries.len()
    ));
    xml.push_str(&format!(
        "    <GrandTotalTaxBase>{}</GrandTotalTaxBase>\n",
        grand_dpp_total
    ));
    xml.push_str(&format!(
        "    <GrandTotalVAT>{}</GrandTotalVAT>\n",
        grand_vat_total
    ));
    xml.push_str("  </Summary>\n");
    xml.push_str("</TaxInvoiceBulk>\n");

    // Build e-Faktur CSV
    let mut csv = String::new();
    csv.push_str("FK,KD_JENIS_TRANSAKSI,FG_PENGGANTI,NOMOR_FAKTUR,MASA_PAJAK,TAHUN_PAJAK,TANGGAL_FAKTUR,NPWP,NAMA,JUMLAH_DPP,JUMLAH_PPN,REFERENSI\n");
    let year = &period[0..4];
    let month = &period[5..7];
    for (e, tin) in &npwp_entries {
        csv.push_str(&format!(
            "FK,01,0,,{},{},{},{},{},{},{},{}\n",
            month,
            year,
            e.issue_date.format("%d/%m/%Y"),
            tin,
            escape_csv(&e.customer_name),
            round4(e.dpp_amount),
            round4(e.vat_amount),
            escape_csv(&e.invoice_number),
        ));
    }
    if !non_npwp_entries.is_empty() {
        csv.push_str(&format!(
            "DIGUNGGUNG,{},{},{},{},{}\n",
            month,
            year,
            non_npwp_entries.len(),
            non_npwp_dpp_total,
            non_npwp_vat_total,
        ));
    }

    Ok(CoretaxExportSummary {
        tax_period_ym: period.to_string(),
        seller_npwp: clean_seller_npwp,
        seller_name: seller_name.to_string(),
        npwp_entry_count: npwp_entries.len(),
        non_npwp_entry_count: non_npwp_entries.len(),
        npwp_dpp_total,
        npwp_vat_total,
        non_npwp_dpp_total,
        non_npwp_vat_total,
        grand_dpp_total,
        grand_vat_total,
        xml_payload: xml,
        efaktur_csv: csv,
    })
}

fn extract_xml_tag<'a>(xml: &'a str, tag: &str) -> Result<&'a str, BillingError> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml
        .find(&open)
        .ok_or_else(|| BillingError::InvalidInput(format!("missing XML tag <{tag}>")))?
        + open.len();
    let end = xml[start..]
        .find(&close)
        .ok_or_else(|| BillingError::InvalidInput(format!("missing closing XML tag </{tag}>")))?
        + start;
    Ok(xml[start..end].trim())
}

/// Validates Coretax XML structural schema and verifies 100% reconciliation of GrandTotalTaxBase
/// and GrandTotalVAT against the expected sub-ledger totals.
pub fn validate_coretax_xml(
    xml: &str,
    expected_dpp: Decimal,
    expected_vat: Decimal,
) -> Result<(), BillingError> {
    for required in [
        "<TaxInvoiceBulk>",
        "</TaxInvoiceBulk>",
        "<ListOfTaxInvoice>",
        "</ListOfTaxInvoice>",
        "<DigunggungSummary>",
        "</DigunggungSummary>",
        "<Summary>",
        "</Summary>",
    ] {
        if !xml.contains(required) {
            return Err(BillingError::InvalidInput(format!(
                "Coretax XML missing required element {required}"
            )));
        }
    }

    let tin = extract_xml_tag(xml, "TIN")?;
    if (tin.len() != 15 && tin.len() != 16) || !tin.chars().all(|c| c.is_ascii_digit()) {
        return Err(BillingError::InvalidInput(
            "Coretax XML <TIN> must be 15 or 16 digits".to_string(),
        ));
    }

    let dpp_str = extract_xml_tag(xml, "GrandTotalTaxBase")?;
    let vat_str = extract_xml_tag(xml, "GrandTotalVAT")?;
    let actual_dpp = Decimal::from_str(dpp_str).map_err(|e| {
        BillingError::InvalidInput(format!("invalid <GrandTotalTaxBase> decimal: {e}"))
    })?;
    let actual_vat = Decimal::from_str(vat_str)
        .map_err(|e| BillingError::InvalidInput(format!("invalid <GrandTotalVAT> decimal: {e}")))?;

    if round4(actual_dpp) != round4(expected_dpp) {
        return Err(BillingError::InvalidInput(format!(
            "Coretax XML DPP mismatch: xml={} vs subledger={}",
            round4(actual_dpp),
            round4(expected_dpp)
        )));
    }
    if round4(actual_vat) != round4(expected_vat) {
        return Err(BillingError::InvalidInput(format!(
            "Coretax XML VAT mismatch: xml={} vs subledger={}",
            round4(actual_vat),
            round4(expected_vat)
        )));
    }

    Ok(())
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

        assert!(validate_coretax_xml(
            &export.xml_payload,
            export.grand_dpp_total,
            Decimal::from_str("199000.0000").expect("bad"),
        )
        .is_err());
    }
}
