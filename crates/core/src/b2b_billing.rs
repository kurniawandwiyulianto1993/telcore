use chrono::NaiveDate;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChurnRiskEvaluation {
    pub score: i32,
    pub level: ChurnRiskLevel,
    pub tickets_30d: i32,
    pub late_payments_count: i32,
    pub max_overdue_days: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MultiCurrencyConversion {
    pub currency: String,
    pub foreign_amount: Decimal,
    pub transaction_rate: Decimal,
    pub tax_rate: Decimal,
    pub idr_transaction_amount: Decimal,
    pub idr_tax_base_amount: Decimal,
    pub idr_ppn_amount: Decimal,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SplitAllocationSpec {
    pub cost_center_code: String,
    pub share_percent: Decimal,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SplitAllocationResult {
    pub cost_center_code: String,
    pub share_percent: Decimal,
    pub allocated_amount: Decimal,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PromoRule {
    pub code: String,
    pub discount_percent: Option<Decimal>,
    pub discount_amount: Option<Decimal>,
    pub duration_months: i32,
    pub min_amount: Decimal,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PromoApplication {
    pub applied: bool,
    pub discount_amount: Decimal,
    pub final_amount: Decimal,
    pub remaining_months: i32,
    pub expired: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ParsedBankTransaction {
    pub value_date: NaiveDate,
    pub amount: Decimal,
    pub reference: String,
    pub description: String,
    pub is_credit: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OpenInvoiceCandidate {
    pub invoice_id: Uuid,
    pub invoice_number: String,
    pub outstanding_amount: Decimal,
    pub customer_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BankMatchSuggestion {
    pub transaction_index: usize,
    pub invoice_id: Uuid,
    pub invoice_number: String,
    pub confidence: String,
    pub matched_reason: String,
}

pub fn calculate_quotation_totals(
    _items: &[QuotationLineItem],
) -> Result<QuotationTotals, B2bBillingError> {
    Err(B2bBillingError::Validation("not implemented".into()))
}

pub fn render_quotation_pdf(_input: &QuotationPdfInput) -> Result<Vec<u8>, B2bBillingError> {
    Err(B2bBillingError::Validation("not implemented".into()))
}

pub fn calculate_partner_commission(
    _deal_amount: Decimal,
    _commission_percent: Decimal,
) -> Result<Decimal, B2bBillingError> {
    Err(B2bBillingError::Validation("not implemented".into()))
}

pub fn evaluate_churn_risk(
    _tickets_30d: i32,
    _late_payments_count: i32,
    _max_overdue_days: i32,
) -> Result<ChurnRiskEvaluation, B2bBillingError> {
    Err(B2bBillingError::Validation("not implemented".into()))
}

pub fn convert_multi_currency_invoice(
    _currency: &str,
    _foreign_amount: Decimal,
    _transaction_rate: Decimal,
    _tax_rate: Decimal,
    _ppn_rate: Decimal,
) -> Result<MultiCurrencyConversion, B2bBillingError> {
    Err(B2bBillingError::Validation("not implemented".into()))
}

pub fn split_bill_across_cost_centers(
    _total_amount: Decimal,
    _allocations: &[SplitAllocationSpec],
) -> Result<Vec<SplitAllocationResult>, B2bBillingError> {
    Err(B2bBillingError::Validation("not implemented".into()))
}

pub fn apply_time_bounded_promo(
    _base_amount: Decimal,
    _rule: &PromoRule,
    _billing_month_index: i32,
) -> Result<PromoApplication, B2bBillingError> {
    Err(B2bBillingError::Validation("not implemented".into()))
}

pub fn parse_bank_statement_csv(
    _csv_content: &str,
) -> Result<Vec<ParsedBankTransaction>, B2bBillingError> {
    Err(B2bBillingError::Validation("not implemented".into()))
}

pub fn parse_bank_statement_mt940(
    _mt940_content: &str,
) -> Result<Vec<ParsedBankTransaction>, B2bBillingError> {
    Err(B2bBillingError::Validation("not implemented".into()))
}

pub fn match_bank_transactions_to_invoices(
    _transactions: &[ParsedBankTransaction],
    _open_invoices: &[OpenInvoiceCandidate],
) -> Vec<BankMatchSuggestion> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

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

    #[test]
    fn multi_currency_split_billing_and_auto_expiring_promo_at_month_4() {
        let fx = convert_multi_currency_invoice(
            "USD",
            Decimal::from(1000),
            Decimal::from(16_000),
            Decimal::from(15_800),
            Decimal::from_str("0.11").unwrap(),
        )
        .expect("fx");
        assert_eq!(fx.idr_transaction_amount, Decimal::from(16_000_000));
        assert_eq!(fx.idr_tax_base_amount, Decimal::from(15_800_000));
        assert_eq!(fx.idr_ppn_amount, Decimal::from(1_738_000));

        let splits = split_bill_across_cost_centers(
            Decimal::from(1_000_000),
            &[
                SplitAllocationSpec {
                    cost_center_code: "CC-HQ".into(),
                    share_percent: Decimal::from(60),
                },
                SplitAllocationSpec {
                    cost_center_code: "CC-MDN".into(),
                    share_percent: Decimal::from(40),
                },
            ],
        )
        .expect("splits");
        assert_eq!(splits.len(), 2);
        assert_eq!(splits[0].allocated_amount, Decimal::from(600_000));
        assert_eq!(splits[1].allocated_amount, Decimal::from(400_000));

        // Acceptance criterion: 50% promo for first 3 months expires automatically at month 4
        let promo = PromoRule {
            code: "LAUNCH50".into(),
            discount_percent: Some(Decimal::from(50)),
            discount_amount: None,
            duration_months: 3,
            min_amount: Decimal::from(100_000),
        };
        let m1 = apply_time_bounded_promo(Decimal::from(400_000), &promo, 1).expect("m1");
        assert!(m1.applied && !m1.expired);
        assert_eq!(m1.discount_amount, Decimal::from(200_000));
        assert_eq!(m1.final_amount, Decimal::from(200_000));
        assert_eq!(m1.remaining_months, 2);

        let m3 = apply_time_bounded_promo(Decimal::from(400_000), &promo, 3).expect("m3");
        assert!(m3.applied && !m3.expired);
        assert_eq!(m3.discount_amount, Decimal::from(200_000));
        assert_eq!(m3.remaining_months, 0);

        let m4 = apply_time_bounded_promo(Decimal::from(400_000), &promo, 4).expect("m4");
        assert!(!m4.applied && m4.expired);
        assert_eq!(m4.discount_amount, Decimal::ZERO);
        assert_eq!(m4.final_amount, Decimal::from(400_000));
    }

    #[test]
    fn csv_and_mt940_bank_statement_parsers_match_open_invoices() {
        let csv = "date,amount,type,reference,description\n\
                   2026-12-10,555000,CR,INV-202612-0001,Transfer BCA PT Maju\n\
                   2026-12-11,250000,DR,FEE-01,Biaya admin\n";
        let csv_txs = parse_bank_statement_csv(csv).expect("csv");
        assert_eq!(csv_txs.len(), 2);
        assert!(csv_txs[0].is_credit);
        assert_eq!(csv_txs[0].amount, Decimal::from(555_000));

        let mt940 = ":20:STMT202612\n\
                     :61:2612101210C555000,00NTRFINV-202612-0001\n\
                     :86:TRSF DARI PT MAJU INV-202612-0001\n";
        let mt_txs = parse_bank_statement_mt940(mt940).expect("mt940");
        assert_eq!(mt_txs.len(), 1);
        assert!(mt_txs[0].is_credit);
        assert_eq!(mt_txs[0].amount, Decimal::from(555_000));

        let inv_id = Uuid::new_v4();
        let matches = match_bank_transactions_to_invoices(
            &mt_txs,
            &[OpenInvoiceCandidate {
                invoice_id: inv_id,
                invoice_number: "INV-202612-0001".into(),
                outstanding_amount: Decimal::from(555_000),
                customer_name: "PT Maju".into(),
            }],
        );
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].invoice_id, inv_id);
        assert_eq!(matches[0].confidence, "high");
    }
}
