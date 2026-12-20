import { render, screen } from '@testing-library/react';
import { MemoryRouter } from 'react-router-dom';
import { describe, expect, it, vi } from 'vitest';
import { App } from '../App';

function makeMockFetch(profile: {
  user_id: string;
  username: string;
  roles: string[];
  permissions: string[];
  branch_ids: string[];
  all_branches: boolean;
}) {
  return vi.fn<typeof fetch>(async (input) => {
    const url = typeof input === 'string' ? input : input.toString();
    if (url.includes('/api/v1/auth/me')) {
      return new Response(JSON.stringify(profile), {
        status: 200,
        headers: { 'Content-Type': 'application/json' },
      });
    }
    if (url.includes('/api/v1/inventory/warehouses')) {
      return new Response(
        JSON.stringify([
          {
            id: 'wh-1',
            code: 'WH-JKT',
            name: 'Gudang Jakarta Pusat',
            warehouse_kind: 'central',
            is_active: true,
          },
        ]),
        { status: 200, headers: { 'Content-Type': 'application/json' } },
      );
    }
    if (url.includes('/api/v1/inventory/balances')) {
      return new Response(JSON.stringify([]), {
        status: 200,
        headers: { 'Content-Type': 'application/json' },
      });
    }
    if (url.includes('/api/v1/inventory/devices')) {
      return new Response(JSON.stringify([]), {
        status: 200,
        headers: { 'Content-Type': 'application/json' },
      });
    }
    if (url.includes('/api/v1/procurement/purchase-requests')) {
      return new Response(JSON.stringify([]), {
        status: 200,
        headers: { 'Content-Type': 'application/json' },
      });
    }
    if (url.includes('/api/v1/procurement/purchase-orders')) {
      return new Response(JSON.stringify([]), {
        status: 200,
        headers: { 'Content-Type': 'application/json' },
      });
    }
    if (url.includes('/api/v1/ticketing/tickets')) {
      return new Response(
        JSON.stringify([
          {
            id: 'tkt-1',
            ticket_number: 'TKT-001',
            ticket_type: 'incident',
            category: 'connectivity',
            subject: 'LOS Red di ODP Tebet',
            description: 'Lampu LOS berkedip merah',
            status: 'open',
            priority: 'high',
            created_at: '2026-12-20T00:00:00Z',
          },
        ]),
        { status: 200, headers: { 'Content-Type': 'application/json' } },
      );
    }
    if (url.includes('/api/v1/crm/leads')) {
      return new Response(
        JSON.stringify([
          {
            id: 'lead-1',
            lead_code: 'LD-001',
            full_name: 'Budi Santoso',
            customer_type: 'residential',
            phone: '081234567890',
            installation_address: 'Jl. Merdeka 10',
            branch_id: 'b-1',
            channel: 'direct_sales',
            status: 'qualified',
          },
        ]),
        { status: 200, headers: { 'Content-Type': 'application/json' } },
      );
    }
    if (url.includes('/api/v1/accounting/financial-statements')) {
      return new Response(
        JSON.stringify({
          total_assets: '500000000',
          total_liabilities: '120000000',
          total_revenue: '85000000',
          net_income: '32000000',
        }),
        { status: 200, headers: { 'Content-Type': 'application/json' } },
      );
    }
    if (url.includes('/api/v1/hr/payroll-recap')) {
      return new Response(
        JSON.stringify([
          {
            employee_id: 'emp-1',
            employee_code: 'EMP-001',
            full_name: 'Andi Teknisi',
            department: 'field_ops',
            days_present: 22,
            total_overtime_hours: '8',
            total_psb_installations: 14,
            payroll: {
              base_salary: '6000000',
              allowance_total: '500000',
              overtime_pay: '400000',
              psb_commission: '700000',
              gross_pay: '7600000',
              net_pay: '7400000',
            },
          },
        ]),
        { status: 200, headers: { 'Content-Type': 'application/json' } },
      );
    }
    return new Response(JSON.stringify([]), {
      status: 200,
      headers: { 'Content-Type': 'application/json' },
    });
  });
}

const AUDITOR_PROFILE = {
  user_id: 'u-auditor',
  username: 'auditor_bo',
  roles: ['auditor'],
  permissions: ['inventory:read', 'ticketing:read', 'crm_lead:read', 'accounting:read', 'hr:read'],
  branch_ids: [],
  all_branches: true,
};

const ADMIN_PROFILE = {
  user_id: 'u-admin',
  username: 'admin_bo',
  roles: ['super_admin'],
  permissions: [
    'inventory:read',
    'inventory:write',
    'procurement:read',
    'procurement:write',
    'ticketing:read',
    'ticketing:write',
    'crm_lead:read',
    'crm_lead:write',
    'accounting:read',
    'accounting:write',
    'hr:read',
    'hr:write',
  ],
  branch_ids: [],
  all_branches: true,
};

describe('Back-Office SPA pages (Inventory, Ticketing, CRM Leads, GL/AP & HR)', () => {
  it('renders Inventory & Procurement read-only for Auditor with zero mutation buttons', async () => {
    render(
      <MemoryRouter initialEntries={['/inventory']}>
        <App fetchImpl={makeMockFetch(AUDITOR_PROFILE)} initialAccessToken="tok" />
      </MemoryRouter>,
    );
    expect(await screen.findByText('Gudang Jakarta Pusat')).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /Tambah Gudang/i })).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /Buat PR/i })).not.toBeInTheDocument();
  });

  it('renders Ticketing & SLA read-only for Auditor and hides create/transition buttons', async () => {
    render(
      <MemoryRouter initialEntries={['/ticketing']}>
        <App fetchImpl={makeMockFetch(AUDITOR_PROFILE)} initialAccessToken="tok" />
      </MemoryRouter>,
    );
    expect(await screen.findByText('LOS Red di ODP Tebet')).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /Buat Tiket/i })).not.toBeInTheDocument();
  });

  it('renders CRM Leads read-only for Auditor and hides convert/create actions', async () => {
    render(
      <MemoryRouter initialEntries={['/crm']}>
        <App fetchImpl={makeMockFetch(AUDITOR_PROFILE)} initialAccessToken="tok" />
      </MemoryRouter>,
    );
    expect(await screen.findByText('Budi Santoso')).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /Tambah Lead/i })).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /Konversi Lead/i })).not.toBeInTheDocument();
  });

  it('renders GL/AP & HR Summary with write forms for Admin and read-only for Auditor', async () => {
    const { unmount } = render(
      <MemoryRouter initialEntries={['/accounting-hr']}>
        <App fetchImpl={makeMockFetch(AUDITOR_PROFILE)} initialAccessToken="tok" />
      </MemoryRouter>,
    );
    expect(await screen.findByText('Andi Teknisi')).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /Simpan AP Bill/i })).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /Tambah Karyawan/i })).not.toBeInTheDocument();
    unmount();

    render(
      <MemoryRouter initialEntries={['/accounting-hr']}>
        <App fetchImpl={makeMockFetch(ADMIN_PROFILE)} initialAccessToken="tok" />
      </MemoryRouter>,
    );
    expect(await screen.findByRole('button', { name: /Simpan AP Bill/i })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: /Daftar Aset/i })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: /Tambah Karyawan/i })).toBeInTheDocument();
  });
});
