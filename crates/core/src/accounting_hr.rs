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
    _lines: &[ManualJournalLineInput],
) -> Result<Decimal, AccountingHrError> {
    Err(AccountingHrError::Validation("not implemented".into()))
}

pub fn build_financial_statements(_rows: &[AccountBalanceRow]) -> FinancialStatements {
    FinancialStatements {
        total_assets: Decimal::ZERO,
        total_liabilities: Decimal::ZERO,
        total_equity_before_income: Decimal::ZERO,
        net_income: Decimal::ZERO,
        total_equity: Decimal::ZERO,
        balance_sheet_balanced: false,
        total_revenue: Decimal::ZERO,
        total_expenses: Decimal::ZERO,
        net_cash_flow: Decimal::ZERO,
    }
}

pub fn calculate_monthly_straight_line_depreciation(
    _acquisition_cost: Decimal,
    _salvage_value: Decimal,
    _useful_life_months: i32,
    _current_accumulated: Decimal,
) -> Result<MonthlyDepreciationResult, AccountingHrError> {
    Err(AccountingHrError::Validation("not implemented".into()))
}

pub fn calculate_employee_payroll_input(
    _input: &PayrollRecapInput,
) -> Result<PayrollRecapSummary, AccountingHrError> {
    Err(AccountingHrError::Validation("not implemented".into()))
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
        // Assets = 55M (cash) + 12M (FA) - 1M (accum dep) = 66M
        // Liabilities = 12M
        // Net Income = 10M - 6M = 4M
        // Equity = 50M + 4M = 54M -> Liabilities + Equity = 66M == Assets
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
