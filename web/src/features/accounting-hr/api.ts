import type { TelcoreApiClient } from '../../api/client';
import type { EmployeePayrollRecapRow, FinancialStatementsSnapshot } from './types';

export async function fetchFinancialStatements(
  client: TelcoreApiClient,
  period: string,
): Promise<FinancialStatementsSnapshot | null> {
  return client
    .request<FinancialStatementsSnapshot>(
      `/api/v1/accounting/financial-statements?period=${encodeURIComponent(period)}`,
    )
    .catch(() => null);
}

export async function fetchPayrollRecap(
  client: TelcoreApiClient,
  period: string,
): Promise<EmployeePayrollRecapRow[]> {
  return client
    .request<EmployeePayrollRecapRow[]>(
      `/api/v1/hr/payroll-recap?period=${encodeURIComponent(period)}`,
    )
    .catch(() => []);
}

export async function createApBill(
  client: TelcoreApiClient,
  payload: {
    vendor_name: string;
    bill_number: string;
    due_date: string;
    amount: string;
    description: string;
  },
): Promise<unknown> {
  return client.request('/api/v1/accounting/ap-bills', {
    method: 'POST',
    body: JSON.stringify(payload),
  });
}

export async function registerFixedAsset(
  client: TelcoreApiClient,
  payload: {
    asset_code: string;
    name: string;
    acquisition_date: string;
    acquisition_cost: string;
    useful_life_months: number;
  },
): Promise<unknown> {
  return client.request('/api/v1/accounting/fixed-assets', {
    method: 'POST',
    body: JSON.stringify(payload),
  });
}

export async function createEmployee(
  client: TelcoreApiClient,
  payload: {
    employee_code: string;
    full_name: string;
    department: string;
    base_salary: string;
  },
): Promise<unknown> {
  return client.request('/api/v1/hr/employees', {
    method: 'POST',
    body: JSON.stringify(payload),
  });
}
