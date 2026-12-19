import { describe, expect, it, vi } from 'vitest';
import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { MemoryRouter } from 'react-router-dom';
import { App } from '../App';

describe('Phase 1 E2E browser flow: customer -> subscription -> invoice -> payment -> journal & AR aging', () => {
  it('executes the complete Phase 1 BSS/Accounting workflow end-to-end from the SPA', async () => {
    const user = userEvent.setup();

    // Stateful in-memory backend backing the E2E UI flow
    const state = {
      branches: [{ id: 'br-1', code: 'JKT', name: 'Jakarta Pusat', is_active: true }],
      customers: [] as Array<Record<string, unknown>>,
      packages: [
        {
          id: 'pkg-1',
          code: 'FIBER-500',
          name: 'Fiber Dedicated 500Mbps',
          download_mbps: 500,
          upload_mbps: 500,
          mrc_amount: '1000000.0000',
          otc_amount: '0.0000',
          currency: 'IDR',
          sla_tier: 'gold',
        },
      ],
      subscriptions: [] as Array<Record<string, unknown>>,
      invoices: [] as Array<Record<string, unknown>>,
      payments: [] as Array<Record<string, unknown>>,
      journals: [] as Array<Record<string, unknown>>,
    };

    const adminProfile = {
      user_id: 'u-admin',
      username: 'super.admin',
      roles: ['super_admin'],
      permissions: [
        'branch:read',
        'branch:write',
        'customer:read',
        'customer:write',
        'package:read',
        'package:write',
        'subscription:read',
        'subscription:write',
        'billing:read',
        'billing:run',
        'payment:read',
        'payment:write',
        'payment:verify',
        'adjustment:read',
        'adjustment:write',
        'adjustment:approve',
        'tax:read',
        'tax:write',
        'tax:export',
        'accounting:read',
        'accounting:write',
        'accounting:export',
        'audit:read',
        'outbox:read',
        'outbox:requeue',
      ],
      branch_ids: [],
      all_branches: true,
    };

    const fetchMock = vi.fn<typeof fetch>(async (input, init) => {
      const url = typeof input === 'string' ? input : input.toString();
      const method = (init?.method ?? 'GET').toUpperCase();
      const body = init?.body ? JSON.parse(String(init.body)) : undefined;

      if (url.endsWith('/api/v1/auth/login') && method === 'POST') {
        return new Response(
          JSON.stringify({
            token_type: 'Bearer',
            access_token: 'admin-access-token',
            refresh_token: 'admin-refresh-token',
            expires_in: 900,
          }),
          { status: 200, headers: { 'Content-Type': 'application/json' } },
        );
      }

      if (url.includes('/api/v1/auth/me')) {
        return new Response(JSON.stringify(adminProfile), {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        });
      }

      if (url.includes('/api/v1/branches') && method === 'GET') {
        return new Response(JSON.stringify(state.branches), {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        });
      }

      if (url.endsWith('/api/v1/customers') && method === 'GET') {
        return new Response(JSON.stringify(state.customers), {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        });
      }

      if (url.endsWith('/api/v1/customers') && method === 'POST') {
        const created = { id: 'cust-1', ...body };
        state.customers.push(created);
        return new Response(JSON.stringify(created), {
          status: 201,
          headers: { 'Content-Type': 'application/json' },
        });
      }

      if (url.includes('/api/v1/packages') && method === 'GET') {
        return new Response(JSON.stringify(state.packages), {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        });
      }

      if (url.endsWith('/api/v1/subscriptions') && method === 'POST') {
        const sub = { id: 'sub-1', status: 'active', ...body };
        state.subscriptions.push(sub);
        return new Response(JSON.stringify(sub), {
          status: 201,
          headers: { 'Content-Type': 'application/json' },
        });
      }

      if (url.endsWith('/api/v1/billing/runs') && method === 'POST') {
        const inv = {
          id: 'inv-1',
          invoice_number: 'INV/JKT/202603/000001',
          customer_id: 'cust-1',
          subscription_id: 'sub-1',
          issue_date: body.run_date,
          due_date: '2026-03-15',
          total_amount: '1000000.0000',
          paid_amount: '0.0000',
          status: 'issued',
          currency: 'IDR',
        };
        state.invoices = [inv];
        state.journals.push({
          entry_number: 'JE/202603/0001',
          entry_date: body.run_date,
          reference_type: 'invoice_issued',
          account_code: '1120',
          account_name: 'Piutang Usaha (AR)',
          debit: '1000000.0000',
          credit: '0.0000',
          currency: 'IDR',
          memo: 'Piutang INV/JKT/202603/000001',
        });
        return new Response(
          JSON.stringify({
            billing_run_id: 'run-1',
            run_date: body.run_date,
            eligible_count: 1,
            created_count: 1,
            skipped_duplicate_count: 0,
          }),
          { status: 201, headers: { 'Content-Type': 'application/json' } },
        );
      }

      if (url.endsWith('/api/v1/invoices') && method === 'GET') {
        return new Response(JSON.stringify(state.invoices), {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        });
      }

      if (url.includes('/manual-payments') && method === 'POST') {
        const pay = { id: 'pay-1', status: 'pending_verification', ...body };
        state.payments.push(pay);
        return new Response(JSON.stringify(pay), {
          status: 201,
          headers: { 'Content-Type': 'application/json' },
        });
      }

      if (url.includes('/api/v1/payments/pay-1/verify') && method === 'POST') {
        state.invoices[0].paid_amount = '400000.0000';
        state.invoices[0].status = 'partially_paid';
        state.journals.push({
          entry_number: 'JE/202603/0002',
          entry_date: '2026-03-02',
          reference_type: 'payment_received',
          account_code: '1110',
          account_name: 'Kas & Bank',
          debit: '400000.0000',
          credit: '0.0000',
          currency: 'IDR',
          memo: 'Pembayaran INV/JKT/202603/000001',
        });
        return new Response(
          JSON.stringify({
            invoice_status: 'partially_paid',
            invoice_paid_amount: '400000.0000',
            deposit_balance_after: '0.0000',
            duplicate: false,
          }),
          { status: 200, headers: { 'Content-Type': 'application/json' } },
        );
      }

      if (url.includes('/api/v1/accounting/journals')) {
        return new Response(JSON.stringify(state.journals), {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        });
      }

      if (url.includes('/api/v1/accounting/reconciliation')) {
        return new Response(
          JSON.stringify({
            total_invoiced: '1000000.0000',
            total_approved_debits: '0.0000',
            total_approved_credits: '0.0000',
            total_payments_applied: '400000.0000',
            operational_ar_balance: '600000.0000',
            gl_ar_debit_total: '1000000.0000',
            gl_ar_credit_total: '400000.0000',
            gl_ar_balance: '600000.0000',
            discrepancy: '0.0000',
          }),
          { status: 200, headers: { 'Content-Type': 'application/json' } },
        );
      }

      if (url.includes('/api/v1/accounting/ar-aging')) {
        return new Response(
          JSON.stringify({
            as_of_date: '2026-04-01',
            bucket_0_30_total: '600000.0000',
            bucket_31_60_total: '0.0000',
            bucket_61_90_total: '0.0000',
            bucket_over_90_total: '0.0000',
            grand_total_outstanding: '600000.0000',
            rows: [
              {
                invoice_id: 'inv-1',
                invoice_number: 'INV/JKT/202603/000001',
                customer_id: 'cust-1',
                customer_code: 'CUST-E2E-1',
                customer_name: 'PT E2E Nusantara',
                customer_segment: 'corporate',
                branch_code: 'JKT',
                due_date: '2026-03-15',
                days_overdue: 17,
                bucket: 'days0_to30',
                outstanding_amount: '600000.0000',
                currency: 'IDR',
              },
            ],
          }),
          { status: 200, headers: { 'Content-Type': 'application/json' } },
        );
      }

      return new Response(JSON.stringify([]), {
        status: 200,
        headers: { 'Content-Type': 'application/json' },
      });
    });

    render(
      <MemoryRouter initialEntries={['/login']}>
        <App fetchImpl={fetchMock} />
      </MemoryRouter>,
    );

    // 1. Login
    await user.type(screen.getByLabelText(/Username atau Email/i), 'super.admin');
    await user.type(screen.getByLabelText(/Password/i), 'AdminPass!2026');
    await user.click(screen.getByRole('button', { name: /Masuk/i }));

    await screen.findByText(/super\.admin/i);

    // 2. Navigate to Customers & Subscriptions -> Create customer + activate package
    await user.click(screen.getByRole('link', { name: /Pelanggan & Langganan/i }));
    await user.type(screen.getByLabelText(/Kode Pelanggan/i), 'CUST-E2E-1');
    await user.type(screen.getByLabelText(/Nama Lengkap/i), 'PT E2E Nusantara');
    await user.type(screen.getByLabelText(/Email/i), 'e2e@nusantara.id');
    await user.type(screen.getByLabelText(/Telepon/i), '081200009999');
    await user.type(screen.getByLabelText(/Alamat Penagihan/i), 'Jl. Merdeka 10');
    await user.click(screen.getByRole('button', { name: /Tambah Pelanggan/i }));
    expect((await screen.findAllByText(/PT E2E Nusantara/i)).length).toBeGreaterThan(0);

    // Activate subscription
    await user.click(screen.getByRole('button', { name: /Aktifkan Paket/i }));
    await screen.findByText(/Langganan berhasil diaktifkan/i);

    // 3. Navigate to Billing -> Run Billing -> see generated invoice
    await user.click(screen.getByRole('link', { name: /Invoice & Billing/i }));
    await user.click(screen.getByRole('button', { name: /Jalankan Billing Run/i }));
    await screen.findByText(/INV\/JKT\/202603\/000001/i);

    // 4. Navigate to Payments & Adjustments -> Record manual payment & Verify
    await user.click(screen.getByRole('link', { name: /Pembayaran & Nota/i }));
    await user.type(screen.getByLabelText(/Nominal Pembayaran/i), '400000.0000');
    await user.type(screen.getByLabelText(/Nama Bank/i), 'BCA');
    await user.type(screen.getByLabelText(/Key Bukti Transfer/i), 'proofs/2026/03/e2e.jpg');
    await user.click(screen.getByRole('button', { name: /Simpan Pembayaran Manual/i }));
    expect((await screen.findAllByText(/pending_verification/i)).length).toBeGreaterThan(0);

    await user.click(screen.getByRole('button', { name: /Verifikasi Pembayaran/i }));
    await waitFor(() => {
      expect(screen.getAllByText(/partially_paid/i).length).toBeGreaterThan(0);
    });

    // 5. Navigate to AR Aging & Journals -> Verify 0.0000 discrepancy & posted journals
    await user.click(screen.getByRole('link', { name: /AR Aging & Jurnal/i }));
    await screen.findByText(/Discrepancy:\s*0\.0000/i);
    expect(screen.getByText(/JE\/202603\/0001/)).toBeInTheDocument();
    expect(screen.getAllByText(/600000\.0000/).length).toBeGreaterThan(0);
  });
});
