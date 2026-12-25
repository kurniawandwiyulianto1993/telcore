use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

pub use crate::accounting::gl_ap_assets::AccountingHrError;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PayrollRecapInput {
    pub base_salary: Decimal,
    pub overtime_hours: Decimal,
    pub hourly_overtime_rate: Decimal,
    pub psb_installations_count: i32,
    pub psb_incentive_rate: Decimal,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, utoipa::ToSchema)]
pub struct PayrollRecapSummary {
    pub base_salary: Decimal,
    pub overtime_pay: Decimal,
    pub installation_incentive: Decimal,
    pub gross_pay: Decimal,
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
    use std::str::FromStr;

    #[test]
    fn hr_payroll_recap_computes_attendance_overtime_and_gross_pay() {
        let payroll = calculate_employee_payroll_input(&PayrollRecapInput {
            base_salary: Decimal::from_str("6000000.0000").unwrap(),
            overtime_hours: Decimal::from_str("5.00").unwrap(),
            hourly_overtime_rate: Decimal::from_str("50000.0000").unwrap(),
            psb_installations_count: 4,
            psb_incentive_rate: Decimal::from_str("75000.0000").unwrap(),
        })
        .expect("payroll");
        assert_eq!(
            payroll.overtime_pay,
            Decimal::from_str("250000.0000").unwrap()
        );
        assert_eq!(
            payroll.installation_incentive,
            Decimal::from_str("300000.0000").unwrap()
        );
        assert_eq!(
            payroll.gross_pay,
            Decimal::from_str("6550000.0000").unwrap()
        );
    }
}
