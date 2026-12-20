use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum AccountingHrError {
    #[error("validation error: {0}")]
    Validation(String),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ManualJournalLineInput {
    pub account_code: String,
    pub debit: Decimal,
    pub credit: Decimal,
    pub memo: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AccountBalanceRow {
    pub account_code: String,
    pub account_name: String,
    pub category: String,
    pub normal_side: String,
    pub total_debit: Decimal,
    pub total_credit: Decimal,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FinancialStatements {
    pub total_assets: Decimal,
    pub total_liabilities: Decimal,
    pub total_equity_before_income: Decimal,
    pub net_income: Decimal,
    pub total_equity: Decimal,
    pub balance_sheet_balanced: bool,
    pub total_revenue: Decimal,
    pub total_expenses: Decimal,
    pub net_cash_flow: Decimal,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MonthlyDepreciationResult {
    pub monthly_amount: Decimal,
    pub new_accumulated_depreciation: Decimal,
    pub new_net_book_value: Decimal,
    pub fully_depreciated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PayrollRecapInput {
    pub base_salary: Decimal,
    pub overtime_hours: Decimal,
    pub hourly_overtime_rate: Decimal,
    pub psb_installations_count: i32,
    pub psb_incentive_rate: Decimal,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PayrollRecapSummary {
    pub base_salary: Decimal,
    pub overtime_pay: Decimal,
    pub installation_incentive: Decimal,
    pub gross_pay: Decimal,
}

pub fn validate_manual_journal_lines(
    lines: &[ManualJournalLineInput],
) -> Result<Decimal, AccountingHrError> {
    if lines.len() < 2 {
        return Err(AccountingHrError::Validation(
            "jurnal umum wajib memiliki minimal 2 baris".into(),
        ));
    }

    let mut sum_debit = Decimal::ZERO;
    let mut sum_credit = Decimal::ZERO;

    for line in lines {
        if line.account_code.trim().is_empty() {
            return Err(AccountingHrError::Validation(
                "account_code wajib diisi".into(),
            ));
        }
        let valid_debit = line.debit > Decimal::ZERO && line.credit == Decimal::ZERO;
        let valid_credit = line.credit > Decimal::ZERO && line.debit == Decimal::ZERO;
        if !(valid_debit || valid_credit) {
            return Err(AccountingHrError::Validation(
                "setiap baris jurnal harus tepat satu sisi debit > 0 atau credit > 0".into(),
            ));
        }
        sum_debit += line.debit;
        sum_credit += line.credit;
    }

    if sum_debit <= Decimal::ZERO || sum_debit != sum_credit {
        return Err(AccountingHrError::Validation(format!(
            "jurnal tidak seimbang: debit={sum_debit}, credit={sum_credit}"
        )));
    }
    Ok(sum_debit)
}

pub fn build_financial_statements(rows: &[AccountBalanceRow]) -> FinancialStatements {
    let mut total_assets = Decimal::ZERO;
    let mut total_liabilities = Decimal::ZERO;
    let mut total_equity_before_income = Decimal::ZERO;
    let mut total_revenue = Decimal::ZERO;
    let mut total_expenses = Decimal::ZERO;
    let mut net_cash_flow = Decimal::ZERO;

    for row in rows {
        let debit_net = row.total_debit - row.total_credit;
        let credit_net = row.total_credit - row.total_debit;

        match row.category.as_str() {
            "asset" => {
                // Both normal debit assets (1110, 1210) and contra-assets (1290) contribute via (debit - credit)
                total_assets += debit_net;
                if row.account_code.starts_with("111") {
                    net_cash_flow += debit_net;
                }
            }
            "liability" => {
                total_liabilities += credit_net;
            }
            "equity" => {
                total_equity_before_income += credit_net;
            }
            "revenue" => {
                total_revenue += credit_net;
            }
            "contra_revenue" => {
                total_revenue -= debit_net;
            }
            "expense" => {
                total_expenses += debit_net;
            }
            _ => {}
        }
    }

    let net_income = total_revenue - total_expenses;
    let total_equity = total_equity_before_income + net_income;
    let balance_sheet_balanced = total_assets == (total_liabilities + total_equity);

    FinancialStatements {
        total_assets: total_assets.round_dp(2),
        total_liabilities: total_liabilities.round_dp(2),
        total_equity_before_income: total_equity_before_income.round_dp(2),
        net_income: net_income.round_dp(2),
        total_equity: total_equity.round_dp(2),
        balance_sheet_balanced,
        total_revenue: total_revenue.round_dp(2),
        total_expenses: total_expenses.round_dp(2),
        net_cash_flow: net_cash_flow.round_dp(2),
    }
}

pub fn calculate_monthly_straight_line_depreciation(
    acquisition_cost: Decimal,
    salvage_value: Decimal,
    useful_life_months: i32,
    current_accumulated: Decimal,
) -> Result<MonthlyDepreciationResult, AccountingHrError> {
    if acquisition_cost <= Decimal::ZERO
        || salvage_value < Decimal::ZERO
        || salvage_value > acquisition_cost
        || useful_life_months <= 0
        || current_accumulated < Decimal::ZERO
    {
        return Err(AccountingHrError::Validation(
            "parameter penyusutan aset tetap tidak valid".into(),
        ));
    }

    let depreciable_base = acquisition_cost - salvage_value;
    let remaining = (depreciable_base - current_accumulated).max(Decimal::ZERO);
    if remaining == Decimal::ZERO {
        return Ok(MonthlyDepreciationResult {
            monthly_amount: Decimal::ZERO,
            new_accumulated_depreciation: current_accumulated.round_dp(2),
            new_net_book_value: (acquisition_cost - current_accumulated).round_dp(2),
            fully_depreciated: true,
        });
    }

    let raw_monthly = (depreciable_base / Decimal::from(useful_life_months)).round_dp(2);
    let monthly_amount = raw_monthly.min(remaining).round_dp(2);
    let new_accumulated = (current_accumulated + monthly_amount).round_dp(2);
    let new_nbv = (acquisition_cost - new_accumulated).round_dp(2);

    Ok(MonthlyDepreciationResult {
        monthly_amount,
        new_accumulated_depreciation: new_accumulated,
        new_net_book_value: new_nbv,
        fully_depreciated: new_accumulated >= depreciable_base,
    })
}

pub fn calculate_employee_payroll_input(
    input: &PayrollRecapInput,
) -> Result<PayrollRecapSummary, AccountingHrError> {
    if input.base_salary < Decimal::ZERO
        || input.overtime_hours < Decimal::ZERO
        || input.hourly_overtime_rate < Decimal::ZERO
        || input.psb_installations_count < 0
        || input.psb_incentive_rate < Decimal::ZERO
    {
        return Err(AccountingHrError::Validation(
            "komponen gaji/lembur/insentif tidak boleh negatif".into(),
        ));
    }

    let overtime_pay = (input.overtime_hours * input.hourly_overtime_rate).round_dp(2);
    let installation_incentive =
        (Decimal::from(input.psb_installations_count) * input.psb_incentive_rate).round_dp(2);
    let gross_pay = (input.base_salary + overtime_pay + installation_incentive).round_dp(2);

    Ok(PayrollRecapSummary {
        base_salary: input.base_salary.round_dp(2),
        overtime_pay,
        installation_incentive,
        gross_pay,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_journal_validation_enforces_strict_double_entry_balance() {
        let balanced = vec![
            ManualJournalLineInput {
                account_code: "1110".into(),
                debit: Decimal::from(50_000_000),
                credit: Decimal::ZERO,
                memo: "Setoran modal".into(),
            },
            ManualJournalLineInput {
                account_code: "3110".into(),
                debit: Decimal::ZERO,
                credit: Decimal::from(50_000_000),
                memo: "Modal disetor".into(),
            },
        ];
        assert_eq!(
            validate_manual_journal_lines(&balanced).expect("balanced"),
            Decimal::from(50_000_000)
        );

        let unbalanced = vec![
            ManualJournalLineInput {
                account_code: "1110".into(),
                debit: Decimal::from(100_000),
                credit: Decimal::ZERO,
                memo: "Mismatch".into(),
            },
            ManualJournalLineInput {
                account_code: "3110".into(),
                debit: Decimal::ZERO,
                credit: Decimal::from(90_000),
                memo: "Mismatch".into(),
            },
        ];
        assert!(validate_manual_journal_lines(&unbalanced).is_err());
    }

    #[test]
    fn financial_statements_keep_balance_sheet_strictly_balanced() {
        let rows = vec![
            AccountBalanceRow {
                account_code: "1110".into(),
                account_name: "Kas & Bank".into(),
                category: "asset".into(),
                normal_side: "debit".into(),
                total_debit: Decimal::from(60_000_000),
                total_credit: Decimal::from(5_000_000),
            },
            AccountBalanceRow {
                account_code: "1210".into(),
                account_name: "Aset Tetap".into(),
                category: "asset".into(),
                normal_side: "debit".into(),
                total_debit: Decimal::from(12_000_000),
                total_credit: Decimal::ZERO,
            },
            AccountBalanceRow {
                account_code: "1290".into(),
                account_name: "Akumulasi Penyusutan".into(),
                category: "asset".into(),
                normal_side: "credit".into(),
                total_debit: Decimal::ZERO,
                total_credit: Decimal::from(1_000_000),
            },
            AccountBalanceRow {
                account_code: "2150".into(),
                account_name: "Hutang Usaha".into(),
                category: "liability".into(),
                normal_side: "credit".into(),
                total_debit: Decimal::ZERO,
                total_credit: Decimal::from(12_000_000),
            },
            AccountBalanceRow {
                account_code: "3110".into(),
                account_name: "Modal Disetor".into(),
                category: "equity".into(),
                normal_side: "credit".into(),
                total_debit: Decimal::ZERO,
                total_credit: Decimal::from(50_000_000),
            },
            AccountBalanceRow {
                account_code: "4110".into(),
                account_name: "Pendapatan Internet".into(),
                category: "revenue".into(),
                normal_side: "credit".into(),
                total_debit: Decimal::ZERO,
                total_credit: Decimal::from(10_000_000),
            },
            AccountBalanceRow {
                account_code: "5210".into(),
                account_name: "Beban Penyusutan".into(),
                category: "expense".into(),
                normal_side: "debit".into(),
                total_debit: Decimal::from(1_000_000),
                total_credit: Decimal::ZERO,
            },
            AccountBalanceRow {
                account_code: "5220".into(),
                account_name: "Beban Operasional".into(),
                category: "expense".into(),
                normal_side: "debit".into(),
                total_debit: Decimal::from(5_000_000),
                total_credit: Decimal::ZERO,
            },
        ];

        let st = build_financial_statements(&rows);
        assert_eq!(st.total_assets, Decimal::from(66_000_000));
        assert_eq!(st.total_liabilities, Decimal::from(12_000_000));
        assert_eq!(st.net_income, Decimal::from(4_000_000));
        assert_eq!(st.total_equity, Decimal::from(54_000_000));
        assert!(st.balance_sheet_balanced);
        assert_eq!(st.net_cash_flow, Decimal::from(55_000_000));
    }

    #[test]
    fn straight_line_depreciation_and_hr_payroll_recap() {
        let dep = calculate_monthly_straight_line_depreciation(
            Decimal::from(36_000_000),
            Decimal::ZERO,
            36,
            Decimal::ZERO,
        )
        .expect("dep");
        assert_eq!(dep.monthly_amount, Decimal::from(1_000_000));
        assert_eq!(dep.new_net_book_value, Decimal::from(35_000_000));
        assert!(!dep.fully_depreciated);

        let payroll = calculate_employee_payroll_input(&PayrollRecapInput {
            base_salary: Decimal::from(6_000_000),
            overtime_hours: Decimal::from(10),
            hourly_overtime_rate: Decimal::from(50_000),
            psb_installations_count: 8,
            psb_incentive_rate: Decimal::from(75_000),
        })
        .expect("payroll");
        assert_eq!(payroll.overtime_pay, Decimal::from(500_000));
        assert_eq!(payroll.installation_incentive, Decimal::from(600_000));
        assert_eq!(payroll.gross_pay, Decimal::from(7_100_000));
    }
}
