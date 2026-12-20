export interface PayrollRecapSummary {
  base_salary: string;
  allowance_total: string;
  overtime_pay: string;
  psb_commission: string;
  gross_pay: string;
  net_pay: string;
}

export interface EmployeePayrollRecapRow {
  employee_id: string;
  employee_code: string;
  full_name: string;
  department: string;
  days_present: number;
  total_overtime_hours: string;
  total_psb_installations: number;
  payroll: PayrollRecapSummary;
}

export interface FinancialStatementsSnapshot {
  period?: string;
  total_assets?: string;
  total_liabilities?: string;
  total_equity?: string;
  total_revenue?: string;
  total_expenses?: string;
  net_income?: string;
  [key: string]: unknown;
}
