use chrono::NaiveDate;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::str::FromStr;
use uuid::Uuid;

pub use crate::crm::b2b_crm::B2bBillingError;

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

pub fn convert_multi_currency_invoice(
    currency: &str,
    foreign_amount: Decimal,
    transaction_rate: Decimal,
    tax_rate: Decimal,
    ppn_rate: Decimal,
) -> Result<MultiCurrencyConversion, B2bBillingError> {
    let cur = currency.trim().to_uppercase();
    if cur.len() != 3 || !cur.chars().all(|c| c.is_ascii_alphabetic()) {
        return Err(B2bBillingError::Validation(
            "kode mata uang harus 3 huruf ISO (contoh: USD, SGD, IDR)".into(),
        ));
    }
    if foreign_amount < Decimal::ZERO
        || transaction_rate <= Decimal::ZERO
        || tax_rate <= Decimal::ZERO
        || ppn_rate < Decimal::ZERO
        || ppn_rate > Decimal::ONE
    {
        return Err(B2bBillingError::Validation(
            "nominal, kurs transaksi, kurs pajak, atau tarif PPN tidak valid".into(),
        ));
    }
    let idr_transaction_amount = (foreign_amount * transaction_rate).round_dp(2);
    let idr_tax_base_amount = (foreign_amount * tax_rate).round_dp(2);
    let idr_ppn_amount = (idr_tax_base_amount * ppn_rate).round_dp(2);

    Ok(MultiCurrencyConversion {
        currency: cur,
        foreign_amount: foreign_amount.round_dp(2),
        transaction_rate,
        tax_rate,
        idr_transaction_amount,
        idr_tax_base_amount,
        idr_ppn_amount,
    })
}

pub fn split_bill_across_cost_centers(
    total_amount: Decimal,
    allocations: &[SplitAllocationSpec],
) -> Result<Vec<SplitAllocationResult>, B2bBillingError> {
    if total_amount < Decimal::ZERO || allocations.is_empty() {
        return Err(B2bBillingError::Validation(
            "total_amount tidak valid atau daftar alokasi cost center kosong".into(),
        ));
    }
    let hundred = Decimal::from(100);
    let mut sum_pct = Decimal::ZERO;
    for spec in allocations {
        if spec.cost_center_code.trim().is_empty() || spec.share_percent <= Decimal::ZERO {
            return Err(B2bBillingError::Validation(
                "cost_center_code wajib diisi dan share_percent harus > 0".into(),
            ));
        }
        sum_pct += spec.share_percent;
    }
    if sum_pct != hundred {
        return Err(B2bBillingError::Validation(format!(
            "total share_percent harus tepat 100%, ditemukan {sum_pct}%"
        )));
    }

    let mut out = Vec::with_capacity(allocations.len());
    let mut allocated_so_far = Decimal::ZERO;
    for (idx, spec) in allocations.iter().enumerate() {
        let amt = if idx + 1 == allocations.len() {
            (total_amount - allocated_so_far).round_dp(2)
        } else {
            let part = (total_amount * spec.share_percent / hundred).round_dp(2);
            allocated_so_far += part;
            part
        };
        out.push(SplitAllocationResult {
            cost_center_code: spec.cost_center_code.trim().to_uppercase(),
            share_percent: spec.share_percent,
            allocated_amount: amt,
        });
    }
    Ok(out)
}

pub fn apply_time_bounded_promo(
    base_amount: Decimal,
    rule: &PromoRule,
    billing_month_index: i32,
) -> Result<PromoApplication, B2bBillingError> {
    if base_amount < Decimal::ZERO || billing_month_index <= 0 || rule.duration_months <= 0 {
        return Err(B2bBillingError::Validation(
            "base_amount, billing_month_index, dan duration_months harus valid".into(),
        ));
    }
    if billing_month_index > rule.duration_months {
        return Ok(PromoApplication {
            applied: false,
            discount_amount: Decimal::ZERO,
            final_amount: base_amount.round_dp(2),
            remaining_months: 0,
            expired: true,
        });
    }
    if base_amount < rule.min_amount {
        return Ok(PromoApplication {
            applied: false,
            discount_amount: Decimal::ZERO,
            final_amount: base_amount.round_dp(2),
            remaining_months: (rule.duration_months - billing_month_index).max(0),
            expired: false,
        });
    }

    let hundred = Decimal::from(100);
    let raw_disc = match (rule.discount_percent, rule.discount_amount) {
        (Some(pct), _) => {
            if pct < Decimal::ZERO || pct > hundred {
                return Err(B2bBillingError::Validation(
                    "discount_percent promo harus 0..=100".into(),
                ));
            }
            (base_amount * pct / hundred).round_dp(2)
        }
        (None, Some(flat)) => {
            if flat < Decimal::ZERO {
                return Err(B2bBillingError::Validation(
                    "discount_amount promo tidak boleh negatif".into(),
                ));
            }
            flat.round_dp(2)
        }
        (None, None) => Decimal::ZERO,
    };
    let discount_amount = raw_disc.min(base_amount).round_dp(2);
    let final_amount = (base_amount - discount_amount).round_dp(2);

    Ok(PromoApplication {
        applied: discount_amount > Decimal::ZERO,
        discount_amount,
        final_amount,
        remaining_months: (rule.duration_months - billing_month_index).max(0),
        expired: false,
    })
}

pub fn parse_bank_statement_csv(
    csv_content: &str,
) -> Result<Vec<ParsedBankTransaction>, B2bBillingError> {
    let mut txs = Vec::new();
    for (idx, raw_line) in csv_content.lines().enumerate() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if idx == 0 && line.to_ascii_lowercase().starts_with("date,") {
            continue;
        }
        let cols: Vec<&str> = line.splitn(5, ',').collect();
        if cols.len() < 4 {
            return Err(B2bBillingError::Validation(format!(
                "baris CSV {} tidak memiliki minimal 4 kolom",
                idx + 1
            )));
        }
        let value_date = NaiveDate::parse_from_str(cols[0].trim(), "%Y-%m-%d").map_err(|_| {
            B2bBillingError::Validation(format!("tanggal CSV tidak valid pada baris {}", idx + 1))
        })?;
        let amount = Decimal::from_str(cols[1].trim()).map_err(|_| {
            B2bBillingError::Validation(format!("nominal CSV tidak valid pada baris {}", idx + 1))
        })?;
        let kind = cols[2].trim().to_ascii_uppercase();
        let is_credit = matches!(kind.as_str(), "CR" | "C" | "CREDIT");
        let reference = cols[3].trim().to_string();
        let description = cols
            .get(4)
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        txs.push(ParsedBankTransaction {
            value_date,
            amount: amount.abs(),
            reference,
            description,
            is_credit,
        });
    }
    Ok(txs)
}

pub fn parse_bank_statement_mt940(
    mt940_content: &str,
) -> Result<Vec<ParsedBankTransaction>, B2bBillingError> {
    let mut txs: Vec<ParsedBankTransaction> = Vec::new();
    for raw_line in mt940_content.lines() {
        let line = raw_line.trim();
        if let Some(body) = line.strip_prefix(":61:") {
            // Format: YYMMDD[MMDD](C|D)<amount>N<type><reference>
            if body.len() < 12 {
                return Err(B2bBillingError::Validation(
                    "baris :61: MT940 terlalu pendek".into(),
                ));
            }
            let yy: i32 = body[0..2]
                .parse()
                .map_err(|_| B2bBillingError::Validation("tahun MT940 tidak valid".into()))?;
            let mm: u32 = body[2..4]
                .parse()
                .map_err(|_| B2bBillingError::Validation("bulan MT940 tidak valid".into()))?;
            let dd: u32 = body[4..6]
                .parse()
                .map_err(|_| B2bBillingError::Validation("hari MT940 tidak valid".into()))?;
            let value_date = NaiveDate::from_ymd_opt(2000 + yy, mm, dd)
                .ok_or_else(|| B2bBillingError::Validation("tanggal MT940 tidak valid".into()))?;

            let rest = &body[6..];
            // Skip optional 4-digit entry date (MMDD) if present before C/D
            let cd_pos = rest.find(['C', 'D']).ok_or_else(|| {
                B2bBillingError::Validation("penanda C/D MT940 tidak ditemukan".into())
            })?;
            let is_credit = rest.as_bytes()[cd_pos] == b'C';
            let after_cd = &rest[cd_pos + 1..];

            let mut amt_end = 0usize;
            for (i, ch) in after_cd.char_indices() {
                if ch.is_ascii_digit() || ch == ',' || ch == '.' {
                    amt_end = i + ch.len_utf8();
                } else {
                    break;
                }
            }
            let raw_amt = after_cd[..amt_end].replace(',', ".");
            let amount = Decimal::from_str(&raw_amt)
                .map_err(|_| B2bBillingError::Validation("nominal MT940 tidak valid".into()))?;
            let tail = after_cd[amt_end..].trim();
            // Strip 4-char transaction type code (e.g. NTRF) if present
            let reference = if tail.len() >= 4 && tail.starts_with('N') {
                tail[4..].trim().to_string()
            } else {
                tail.to_string()
            };

            txs.push(ParsedBankTransaction {
                value_date,
                amount: amount.abs(),
                reference,
                description: String::new(),
                is_credit,
            });
        } else if let Some(desc) = line.strip_prefix(":86:") {
            if let Some(last) = txs.last_mut() {
                if !last.description.is_empty() {
                    last.description.push(' ');
                }
                last.description.push_str(desc.trim());
            }
        }
    }
    Ok(txs)
}

pub fn match_bank_transactions_to_invoices(
    transactions: &[ParsedBankTransaction],
    open_invoices: &[OpenInvoiceCandidate],
) -> Vec<BankMatchSuggestion> {
    let mut suggestions = Vec::new();
    for (idx, tx) in transactions.iter().enumerate() {
        if !tx.is_credit {
            continue;
        }
        let haystack = format!(
            "{} {}",
            tx.reference.to_ascii_uppercase(),
            tx.description.to_ascii_uppercase()
        );

        // Priority 1: Exact invoice number in reference/description + exact amount
        if let Some(inv) = open_invoices.iter().find(|inv| {
            haystack.contains(&inv.invoice_number.to_ascii_uppercase())
                && inv.outstanding_amount == tx.amount
        }) {
            suggestions.push(BankMatchSuggestion {
                transaction_index: idx,
                invoice_id: inv.invoice_id,
                invoice_number: inv.invoice_number.clone(),
                confidence: "high".into(),
                matched_reason: "exact_reference_and_amount".into(),
            });
            continue;
        }

        // Priority 2: Exact invoice number in reference/description (partial/overpayment)
        if let Some(inv) = open_invoices
            .iter()
            .find(|inv| haystack.contains(&inv.invoice_number.to_ascii_uppercase()))
        {
            suggestions.push(BankMatchSuggestion {
                transaction_index: idx,
                invoice_id: inv.invoice_id,
                invoice_number: inv.invoice_number.clone(),
                confidence: "medium".into(),
                matched_reason: "reference_match_amount_differs".into(),
            });
            continue;
        }

        // Priority 3: Unique exact amount match
        let amount_matches: Vec<&OpenInvoiceCandidate> = open_invoices
            .iter()
            .filter(|inv| inv.outstanding_amount == tx.amount)
            .collect();
        if amount_matches.len() == 1 {
            let inv = amount_matches[0];
            suggestions.push(BankMatchSuggestion {
                transaction_index: idx,
                invoice_id: inv.invoice_id,
                invoice_number: inv.invoice_number.clone(),
                confidence: "medium".into(),
                matched_reason: "unique_amount_match".into(),
            });
        }
    }
    suggestions
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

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
