use chrono::NaiveDate;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum B2bBillingError {
    #[error("validation error: {0}")]
    Validation(String),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct QuotationLineItem {
    pub description: String,
    pub quantity: i32,
    pub unit_price: Decimal,
    pub discount_percent: Decimal,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct QuotationPdfInput {
    pub quote_number: String,
    pub version: i32,
    pub customer_name: String,
    pub currency: String,
    pub valid_until: NaiveDate,
    pub items: Vec<QuotationLineItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct QuotationTotals {
    pub subtotal: Decimal,
    pub discount_total: Decimal,
    pub net_total: Decimal,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ChurnRiskLevel {
    Low,
    Medium,
    High,
    Critical,
}

impl ChurnRiskLevel {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Critical => "critical",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChurnRiskEvaluation {
    pub score: i32,
    pub level: ChurnRiskLevel,
    pub tickets_30d: i32,
    pub late_payments_count: i32,
    pub max_overdue_days: i32,
}

pub fn calculate_quotation_totals(
    items: &[QuotationLineItem],
) -> Result<QuotationTotals, B2bBillingError> {
    if items.is_empty() {
        return Err(B2bBillingError::Validation(
            "quotation wajib memiliki minimal 1 item".into(),
        ));
    }

    let hundred = Decimal::from(100);
    let mut subtotal = Decimal::ZERO;
    let mut discount_total = Decimal::ZERO;

    for item in items {
        if item.description.trim().is_empty() {
            return Err(B2bBillingError::Validation(
                "deskripsi item quotation wajib diisi".into(),
            ));
        }
        if item.quantity <= 0 || item.unit_price < Decimal::ZERO {
            return Err(B2bBillingError::Validation(
                "quantity harus > 0 dan unit_price tidak boleh negatif".into(),
            ));
        }
        if item.discount_percent < Decimal::ZERO || item.discount_percent > hundred {
            return Err(B2bBillingError::Validation(
                "discount_percent harus berada di antara 0 dan 100".into(),
            ));
        }
        let line_gross = item.unit_price * Decimal::from(item.quantity);
        let line_disc = (line_gross * item.discount_percent / hundred).round_dp(2);
        subtotal += line_gross;
        discount_total += line_disc;
    }

    let net_total = (subtotal - discount_total).max(Decimal::ZERO);
    Ok(QuotationTotals {
        subtotal: subtotal.round_dp(2),
        discount_total: discount_total.round_dp(2),
        net_total: net_total.round_dp(2),
    })
}

fn pdf_escape(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('(', "\\(")
        .replace(')', "\\)")
}

pub fn render_quotation_pdf(input: &QuotationPdfInput) -> Result<Vec<u8>, B2bBillingError> {
    if input.quote_number.trim().is_empty() || input.customer_name.trim().is_empty() {
        return Err(B2bBillingError::Validation(
            "quote_number dan customer_name wajib diisi".into(),
        ));
    }
    if input.version <= 0 {
        return Err(B2bBillingError::Validation(
            "versi quotation harus >= 1".into(),
        ));
    }
    let totals = calculate_quotation_totals(&input.items)?;

    let mut lines = vec![
        format!(
            "TELCORE B2B QUOTATION {} (v{})",
            input.quote_number.trim(),
            input.version
        ),
        format!("Customer: {}", input.customer_name.trim()),
        format!(
            "Currency: {} | Valid Until: {}",
            input.currency.trim().to_uppercase(),
            input.valid_until
        ),
        "------------------------------------------------------------".to_string(),
    ];
    for (idx, item) in input.items.iter().enumerate() {
        lines.push(format!(
            "{}. {} x{} @ {} (Disc {}%)",
            idx + 1,
            item.description.trim(),
            item.quantity,
            item.unit_price,
            item.discount_percent
        ));
    }
    lines.push("------------------------------------------------------------".to_string());
    lines.push(format!("Subtotal: {} {}", input.currency, totals.subtotal));
    lines.push(format!(
        "Discount: {} {}",
        input.currency, totals.discount_total
    ));
    lines.push(format!(
        "Net Total: {} {}",
        input.currency, totals.net_total
    ));

    let mut stream = String::from("BT\n/F1 10 Tf\n50 760 Td\n14 TL\n");
    for (idx, line) in lines.iter().enumerate() {
        if idx == 0 {
            stream.push_str(&format!("({}) Tj\n", pdf_escape(line)));
        } else {
            stream.push_str(&format!("T* ({}) Tj\n", pdf_escape(line)));
        }
    }
    stream.push_str("ET\n");

    let mut pdf = Vec::new();
    pdf.extend_from_slice(b"%PDF-1.4\n");
    let mut offsets = Vec::new();

    let objects = vec![
        "1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n".to_string(),
        "2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n".to_string(),
        "3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>\nendobj\n".to_string(),
        format!(
            "4 0 obj\n<< /Length {} >>\nstream\n{}endstream\nendobj\n",
            stream.len(),
            stream
        ),
        "5 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>\nendobj\n".to_string(),
    ];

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
    Ok(pdf)
}

pub fn calculate_partner_commission(
    deal_amount: Decimal,
    commission_percent: Decimal,
) -> Result<Decimal, B2bBillingError> {
    if deal_amount < Decimal::ZERO {
        return Err(B2bBillingError::Validation(
            "deal_amount tidak boleh negatif".into(),
        ));
    }
    let hundred = Decimal::from(100);
    if commission_percent < Decimal::ZERO || commission_percent > hundred {
        return Err(B2bBillingError::Validation(
            "commission_percent harus berada di antara 0 dan 100".into(),
        ));
    }
    Ok((deal_amount * commission_percent / hundred).round_dp(2))
}

pub fn evaluate_churn_risk(
    tickets_30d: i32,
    late_payments_count: i32,
    max_overdue_days: i32,
) -> Result<ChurnRiskEvaluation, B2bBillingError> {
    if tickets_30d < 0 || late_payments_count < 0 || max_overdue_days < 0 {
        return Err(B2bBillingError::Validation(
            "metrik churn tidak boleh negatif".into(),
        ));
    }
    let ticket_pts = (tickets_30d * 12).min(45);
    let late_pts = (late_payments_count * 15).min(35);
    let overdue_pts = if max_overdue_days >= 30 {
        20
    } else if max_overdue_days >= 14 {
        12
    } else if max_overdue_days >= 1 {
        5
    } else {
        0
    };
    let score = (ticket_pts + late_pts + overdue_pts).min(100);
    let level = if score >= 75 {
        ChurnRiskLevel::Critical
    } else if score >= 50 {
        ChurnRiskLevel::High
    } else if score >= 25 {
        ChurnRiskLevel::Medium
    } else {
        ChurnRiskLevel::Low
    };
    Ok(ChurnRiskEvaluation {
        score,
        level,
        tickets_30d,
        late_payments_count,
        max_overdue_days,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotation_totals_pdf_partner_commission_and_churn_risk_scoring() {
        let items = vec![
            QuotationLineItem {
                description: "Dedicated Fiber 100Mbps".into(),
                quantity: 2,
                unit_price: Decimal::from(5_000_000),
                discount_percent: Decimal::from(10),
            },
            QuotationLineItem {
                description: "Static IPv4 /29".into(),
                quantity: 1,
                unit_price: Decimal::from(1_000_000),
                discount_percent: Decimal::ZERO,
            },
        ];
        let totals = calculate_quotation_totals(&items).expect("totals");
        assert_eq!(totals.subtotal, Decimal::from(11_000_000));
        assert_eq!(totals.discount_total, Decimal::from(1_000_000));
        assert_eq!(totals.net_total, Decimal::from(10_000_000));

        let pdf = render_quotation_pdf(&QuotationPdfInput {
            quote_number: "QT-202612-0001".into(),
            version: 2,
            customer_name: "PT Nusantara Logistik".into(),
            currency: "IDR".into(),
            valid_until: NaiveDate::from_ymd_opt(2026, 12, 31).unwrap(),
            items,
        })
        .expect("pdf");
        assert!(pdf.starts_with(b"%PDF-1.4"));
        let pdf_text = String::from_utf8_lossy(&pdf);
        assert!(pdf_text.contains("QT-202612-0001"));
        assert!(pdf_text.contains("v2"));

        let comm = calculate_partner_commission(Decimal::from(10_000_000), Decimal::from(5))
            .expect("commission");
        assert_eq!(comm, Decimal::from(500_000));

        let low = evaluate_churn_risk(0, 0, 0).expect("low");
        assert_eq!(low.level, ChurnRiskLevel::Low);
        let high = evaluate_churn_risk(4, 2, 20).expect("high");
        assert!(matches!(
            high.level,
            ChurnRiskLevel::High | ChurnRiskLevel::Critical
        ));
    }
}
