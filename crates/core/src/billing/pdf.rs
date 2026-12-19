use crate::billing::{BillingError, BillingPeriod};
use crate::money::{Money, TaxRate};
use chrono::NaiveDate;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InvoicePdfLineItem {
    pub description: String,
    pub quantity: i32,
    pub unit_amount: Money,
    pub line_amount: Money,
    pub is_prorated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InvoicePdfDocument {
    pub invoice_number: String,
    pub branch_code: String,
    pub branch_name: String,
    pub customer_name: String,
    pub customer_code: String,
    pub billing_address: String,
    pub period: BillingPeriod,
    pub issue_date: NaiveDate,
    pub due_date: NaiveDate,
    pub is_prorated: bool,
    pub billable_days: u32,
    pub subtotal_amount: Money,
    pub discount_amount: Money,
    pub dpp_amount: Money,
    pub tax_rate: TaxRate,
    pub payment_instructions: Vec<String>,
    pub items: Vec<InvoicePdfLineItem>,
}

fn normalize_branch_code(branch_code: &str) -> Result<String, BillingError> {
    let normalized = branch_code.trim().to_ascii_uppercase();
    if normalized.is_empty()
        || normalized.len() > 32
        || !normalized
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(BillingError::InvalidPeriod(format!(
            "invalid branch code for invoice numbering: {branch_code}"
        )));
    }
    Ok(normalized)
}

/// Formats a gapless sequential invoice number: `INV-<BRANCH_CODE>-<YYYYMM>-<000001>`.
pub fn format_sequential_invoice_number(
    branch_code: &str,
    period_ym: &str,
    sequence: i64,
) -> Result<String, BillingError> {
    let branch = normalize_branch_code(branch_code)?;
    let ym = period_ym.trim();
    if ym.len() != 6 || !ym.chars().all(|c| c.is_ascii_digit()) {
        return Err(BillingError::InvalidPeriod(format!(
            "period_ym must be 6 digits YYYYMM, got: {period_ym}"
        )));
    }
    if sequence <= 0 {
        return Err(BillingError::InvalidPeriod(format!(
            "invoice sequence must be positive, got: {sequence}"
        )));
    }
    Ok(format!("INV-{branch}-{ym}-{sequence:06}"))
}

/// Builds the deterministic Object Storage key for an invoice PDF:
/// `invoices/<BRANCH_CODE>/<YYYY>/<MM>/<INVOICE_NUMBER>.pdf`.
pub fn invoice_pdf_storage_key(
    branch_code: &str,
    issue_date: NaiveDate,
    invoice_number: &str,
) -> Result<String, BillingError> {
    let branch = normalize_branch_code(branch_code)?;
    let inv_num = invoice_number.trim();
    if inv_num.is_empty() || inv_num.contains('/') || inv_num.contains("..") {
        return Err(BillingError::InvalidPeriod(format!(
            "invalid invoice_number for storage key: {invoice_number}"
        )));
    }
    Ok(format!(
        "invoices/{}/{}/{}/{}.pdf",
        branch,
        issue_date.format("%Y"),
        issue_date.format("%m"),
        inv_num
    ))
}

fn pdf_escape(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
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

/// Renders a valid PDF 1.4 invoice document containing package details, prorata info,
/// add-ons, exact `rust_decimal` PPN breakdown, sequential invoice number, and payment instructions.
pub fn render_invoice_pdf(doc: &InvoicePdfDocument) -> Result<Vec<u8>, BillingError> {
    let tax_breakdown = doc.dpp_amount.calculate_tax(doc.tax_rate)?;
    let tax_pct = (doc.tax_rate.as_decimal() * Decimal::from(100)).normalize();
    let currency = format!("{:?}", doc.dpp_amount.currency());

    let mut lines: Vec<(bool, String)> = Vec::new();
    lines.push((true, "TELCORE ISP - TAGIHAN LAYANAN (INVOICE)".to_string()));
    lines.push((false, format!("Nomor Invoice : {}", doc.invoice_number)));
    lines.push((
        false,
        format!("Cabang        : {} ({})", doc.branch_name, doc.branch_code),
    ));
    lines.push((
        false,
        format!(
            "Pelanggan     : {} [{}]",
            doc.customer_name, doc.customer_code
        ),
    ));
    lines.push((false, format!("Alamat        : {}", doc.billing_address)));
    lines.push((
        false,
        format!(
            "Periode       : {} s/d {}",
            doc.period.start, doc.period.end
        ),
    ));
    lines.push((
        false,
        format!(
            "Tgl Terbit    : {} | Jatuh Tempo: {}",
            doc.issue_date, doc.due_date
        ),
    ));
    if doc.is_prorated {
        lines.push((
            true,
            format!(
                "Prorata: {}/{} hari (penyesuaian harian aktif)",
                doc.billable_days, doc.period.cycle_days
            ),
        ));
    } else {
        lines.push((
            false,
            format!("Siklus Penuh  : {} hari", doc.period.cycle_days),
        ));
    }

    lines.push((false, String::new()));
    lines.push((true, "RINCIAN PAKET & ADD-ON".to_string()));
    for item in &doc.items {
        let prorata_tag = if item.is_prorated { " [Prorata]" } else { "" };
        lines.push((
            false,
            format!(
                "- {} (qty {}) @ {} {} = {} {}{}",
                item.description,
                item.quantity,
                currency,
                item.unit_amount.amount(),
                currency,
                item.line_amount.amount(),
                prorata_tag
            ),
        ));
    }

    lines.push((false, String::new()));
    lines.push((true, "RINGKASAN TAGIHAN & PAJAK (PPN)".to_string()));
    lines.push((
        false,
        format!(
            "Subtotal      : {} {}",
            currency,
            doc.subtotal_amount.amount()
        ),
    ));
    lines.push((
        false,
        format!(
            "Diskon        : {} {}",
            currency,
            doc.discount_amount.amount()
        ),
    ));
    lines.push((
        false,
        format!(
            "DPP           : {} {}",
            currency,
            tax_breakdown.dpp.amount()
        ),
    ));
    lines.push((
        false,
        format!(
            "PPN ({tax_pct}%)     : {} {}",
            currency,
            tax_breakdown.tax.amount()
        ),
    ));
    lines.push((
        true,
        format!(
            "TOTAL TAGIHAN : {} {}",
            currency,
            tax_breakdown.total.amount()
        ),
    ));

    lines.push((false, String::new()));
    lines.push((true, "INSTRUKSI PEMBAYARAN".to_string()));
    if doc.payment_instructions.is_empty() {
        lines.push((
            false,
            format!(
                "Silakan lakukan pembayaran dengan referensi {}",
                doc.invoice_number
            ),
        ));
    } else {
        for instr in &doc.payment_instructions {
            lines.push((false, format!("* {instr}")));
        }
    }

    // Build PDF content stream using pure integer coordinates (no floats)
    let mut stream = String::new();
    stream.push_str("BT\n");
    let mut y: i32 = 800;
    for (is_bold, text) in &lines {
        if y < 40 {
            break;
        }
        if text.is_empty() {
            y -= 10;
            continue;
        }
        let font = if *is_bold { "/F2 11 Tf" } else { "/F1 10 Tf" };
        stream.push_str(font);
        stream.push('\n');
        stream.push_str(&format!("1 0 0 1 42 {y} Tm\n"));
        stream.push_str(&format!("({}) Tj\n", pdf_escape(text)));
        y -= 16;
    }
    stream.push_str("ET\n");

    let stream_bytes = stream.as_bytes();
    let objects: Vec<String> = vec![
        "1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n".to_string(),
        "2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n".to_string(),
        "3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /Font << /F1 4 0 R /F2 5 0 R >> >> /Contents 6 0 R >>\nendobj\n".to_string(),
        "4 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>\nendobj\n".to_string(),
        "5 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold >>\nendobj\n".to_string(),
        format!(
            "6 0 obj\n<< /Length {} >>\nstream\n{}endstream\nendobj\n",
            stream_bytes.len(),
            stream
        ),
    ];

    let mut pdf = Vec::with_capacity(2048 + stream_bytes.len());
    pdf.extend_from_slice(b"%PDF-1.4\n");

    let mut offsets = Vec::with_capacity(objects.len());
    for obj in &objects {
        offsets.push(pdf.len());
        pdf.extend_from_slice(obj.as_bytes());
    }

    let xref_offset = pdf.len();
    pdf.extend_from_slice(format!("xref\n0 {}\n", objects.len() + 1).as_bytes());
    pdf.extend_from_slice(b"0000000000 65535 f \n");
    for offset in offsets {
        pdf.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    pdf.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{}\n%%EOF\n",
            objects.len() + 1,
            xref_offset
        )
        .as_bytes(),
    );

    Ok(pdf)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::money::Currency;
    use rust_decimal::Decimal;
    use std::str::FromStr;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).expect("valid date")
    }

    fn idr(raw: &str) -> Money {
        Money::parse(raw, Currency::IDR).expect("valid IDR")
    }

    #[test]
    fn sequential_invoice_number_and_storage_key_format_deterministically() {
        let num = format_sequential_invoice_number("jkt-01", "202604", 42).expect("invoice number");
        assert_eq!(num, "INV-JKT-01-202604-000042");

        let key = invoice_pdf_storage_key("jkt-01", d(2026, 4, 1), &num).expect("storage key");
        assert_eq!(key, "invoices/JKT-01/2026/04/INV-JKT-01-202604-000042.pdf");

        assert!(format_sequential_invoice_number("", "202604", 1).is_err());
        assert!(format_sequential_invoice_number("JKT", "20264", 1).is_err());
        assert!(format_sequential_invoice_number("JKT", "202604", 0).is_err());
    }

    #[test]
    fn pdf_invoice_renders_valid_pdf_with_package_prorata_addons_ppn_sequence_and_payment_instructions(
    ) {
        let ppn_11 = TaxRate::from_fraction(Decimal::from_str("0.11").expect("0.11")).expect("ppn");
        let doc = InvoicePdfDocument {
            invoice_number: "INV-JKT-202604-000001".to_string(),
            branch_code: "JKT".to_string(),
            branch_name: "Jakarta Pusat".to_string(),
            customer_name: "PT Nusantara Konektif".to_string(),
            customer_code: "CUST-CORP-001".to_string(),
            billing_address: "Jl. Sudirman Kav. 10, Jakarta".to_string(),
            period: BillingPeriod {
                start: d(2026, 4, 1),
                end: d(2026, 4, 30),
                cycle_days: 30,
            },
            issue_date: d(2026, 5, 1),
            due_date: d(2026, 5, 15),
            is_prorated: true,
            billable_days: 15,
            subtotal_amount: idr("600000"),
            discount_amount: idr("20000"),
            dpp_amount: idr("580000"),
            tax_rate: ppn_11,
            payment_instructions: vec![
                "BCA Virtual Account: 880100000001".to_string(),
                "QRIS: Scan kode pada portal pelanggan Telcore".to_string(),
            ],
            items: vec![
                InvoicePdfLineItem {
                    description: "Fiber Corporate 100Mbps (2026-04-01..2026-04-30)".to_string(),
                    quantity: 1,
                    unit_amount: idr("400000"),
                    line_amount: idr("200000"),
                    is_prorated: true,
                },
                InvoicePdfLineItem {
                    description: "Add-on: Static Public IPv4 (2026-04-01..2026-04-30)".to_string(),
                    quantity: 1,
                    unit_amount: idr("100000"),
                    line_amount: idr("50000"),
                    is_prorated: true,
                },
                InvoicePdfLineItem {
                    description: "Add-on: Managed WiFi Mesh (2026-04-01..2026-04-30)".to_string(),
                    quantity: 2,
                    unit_amount: idr("50000"),
                    line_amount: idr("50000"),
                    is_prorated: true,
                },
            ],
        };

        let bytes = render_invoice_pdf(&doc).expect("render pdf");
        let text = String::from_utf8_lossy(&bytes);

        assert!(
            bytes.starts_with(b"%PDF-1.4\n"),
            "must start with PDF 1.4 header"
        );
        assert!(text.contains("xref\n"), "must contain xref table");
        assert!(text.contains("startxref\n"), "must contain startxref");
        assert!(text.trim_end().ends_with("%%EOF"), "must end with %%EOF");

        // Must contain all required invoice details verbatim
        assert!(text.contains("INV-JKT-202604-000001"));
        assert!(text.contains("PT Nusantara Konektif"));
        assert!(text.contains("Fiber Corporate 100Mbps"));
        assert!(text.contains("Prorata: 15/30 hari"));
        assert!(text.contains("Static Public IPv4"));
        assert!(text.contains("Managed WiFi Mesh"));
        // DPP 580000.0000, PPN 11% = 63800.0000, Grand Total = 643800.0000
        assert!(text.contains("580000.0000"));
        assert!(text.contains("63800.0000"));
        assert!(text.contains("643800.0000"));
        assert!(text.contains("BCA Virtual Account: 880100000001"));
        assert!(text.contains("QRIS: Scan kode pada portal pelanggan Telcore"));
    }
}
