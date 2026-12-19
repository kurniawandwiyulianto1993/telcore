use crate::billing::{BillingError, BillingPeriod};
use crate::money::{Money, TaxRate};
use chrono::NaiveDate;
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

/// Formats a gapless sequential invoice number: `INV-<BRANCH_CODE>-<YYYYMM>-<000001>`.
pub fn format_sequential_invoice_number(
    _branch_code: &str,
    _period_ym: &str,
    _sequence: i64,
) -> Result<String, BillingError> {
    todo!("implement format_sequential_invoice_number for Issue #8")
}

/// Builds the deterministic Object Storage key for an invoice PDF:
/// `invoices/<BRANCH_CODE>/<YYYY>/<MM>/<INVOICE_NUMBER>.pdf`.
pub fn invoice_pdf_storage_key(
    _branch_code: &str,
    _issue_date: NaiveDate,
    _invoice_number: &str,
) -> Result<String, BillingError> {
    todo!("implement invoice_pdf_storage_key for Issue #8")
}

/// Renders a valid PDF 1.4 invoice document containing package details, prorata info,
/// add-ons, exact `rust_decimal` PPN breakdown, sequential invoice number, and payment instructions.
pub fn render_invoice_pdf(_doc: &InvoicePdfDocument) -> Result<Vec<u8>, BillingError> {
    todo!("implement render_invoice_pdf for Issue #8")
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
