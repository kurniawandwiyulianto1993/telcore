import { describe, expect, it, vi } from 'vitest';
import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { MemoryRouter } from 'react-router-dom';
import { App } from '../App';

describe('Customer Self-Service Portal PWA (Issue #26)', () => {
  it('isolates customer navigation and supports connection status, VA/QRIS payment, ticketing, and package upgrade', async () => {
    const user = userEvent.setup();
    window.localStorage.setItem('telcore_access_token', 'portal-cust-token');
    window.localStorage.setItem('telcore_refresh_token', 'portal-cust-refresh');

    const profile = {
      user_id: 'u-cust-alice',
      username: 'alice.customer',
      roles: ['customer_portal'],
      permissions: ['portal:self_service'],
      branch_ids: [],
      all_branches: false,
    };

    const overview = {
      customer: {
        id: 'cust-alice',
        customer_code: 'CUST-ALICE',
        customer_type: 'residential',
        full_name: 'Alice Wijaya',
        phone: '081234567890',
        email: 'alice@example.com',
        billing_address: 'Jl. Merdeka 10, Medan',
      },
      subscriptions: [
        {
          id: 'sub-alice-1',
          subscription_code: 'SUB-ALICE-01',
          status: 'active',
          connection_state: 'online',
          package_id: 'pkg-50',
          package_code: 'HOME-50',
          package_name: 'Fiber Home 50 Mbps',
          download_mbps: 50,
          upload_mbps: 25,
          mrc_amount: '280000.0000',
          site_label: 'Rumah Utama',
          installation_address: 'Jl. Merdeka 10, Medan',
          odp_code: 'ODP-MDN-01',
          odp_port: 3,
          latest_rx_dbm: '-18.40',
          optical_health: 'optimal',
        },
      ],
      unpaid_invoice_count: 1,
      total_outstanding_amount: '310800.0000',
      open_ticket_count: 0,
    };

    const invoices = [
      {
        id: 'inv-alice-1',
        invoice_number: 'INV-MDN-202612-0001',
        subscription_code: 'SUB-ALICE-01',
        period_start: '2026-12-01',
        period_end: '2026-12-31',
        due_date: '2026-12-10',
        total_amount: '310800.0000',
        status: 'issued',
      },
    ];

    const upgradeOptions = [
      {
        id: 'pkg-100',
        code: 'HOME-100',
        name: 'Fiber Home 100 Mbps',
        download_mbps: 100,
        upload_mbps: 50,
        mrc_amount: '450000.0000',
        sla_tier: 'gold',
        price_delta: '170000.0000',
      },
    ];

    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      const method = init?.method ?? 'GET';

      if (url.endsWith('/api/v1/auth/me')) {
        return new Response(JSON.stringify(profile), { status: 200 });
      }
      if (url.endsWith('/api/v1/portal/overview')) {
        return new Response(JSON.stringify(overview), { status: 200 });
      }
      if (url.endsWith('/api/v1/portal/invoices') && method === 'GET') {
        return new Response(JSON.stringify({ items: invoices }), { status: 200 });
      }
      if (url.endsWith('/api/v1/portal/invoices/inv-alice-1/pay') && method === 'POST') {
        return new Response(
          JSON.stringify({
            id: 'pay-intent-1',
            invoice_id: 'inv-alice-1',
            invoice_number: 'INV-MDN-202612-0001',
            channel: 'qris',
            payment_code: 'QRIS-INV-MDN-202612-0001',
            qris_payload: '00020101021226300014ID.TELCORE.QRIS',
            amount_due: '310800.0000',
            instructions: 'Pindai kode QRIS untuk membayar tagihan INV-MDN-202612-0001.',
            expires_at: '2026-12-21T07:00:00Z',
          }),
          { status: 201 },
        );
      }
      if (url.endsWith('/api/v1/portal/tickets') && method === 'GET') {
        return new Response(JSON.stringify({ items: [] }), { status: 200 });
      }
      if (url.endsWith('/api/v1/portal/tickets') && method === 'POST') {
        return new Response(
          JSON.stringify({
            id: 'tkt-new-1',
            ticket_number: 'TKT-PORTAL-1234ABCD',
            category: 'connectivity_down',
            subject: 'Modem LOS Merah',
            description: 'Internet putus sejak pagi',
            status: 'new',
            priority: 'p2',
            created_at: '2026-12-20T07:00:00Z',
          }),
          { status: 201 },
        );
      }
      if (url.endsWith('/api/v1/portal/subscriptions/sub-alice-1/upgrade-options')) {
        return new Response(JSON.stringify({ items: upgradeOptions }), { status: 200 });
      }
      if (url.endsWith('/api/v1/portal/subscriptions/sub-alice-1/upgrade') && method === 'POST') {
        return new Response(
          JSON.stringify({
            id: 'upg-1',
            subscription_id: 'sub-alice-1',
            from_package_id: 'pkg-50',
            to_package_id: 'pkg-100',
            effective_mode: 'next_cycle',
            status: 'scheduled',
          }),
          { status: 201 },
        );
      }

      return new Response(JSON.stringify({ error: `Unhandled ${method} ${url}` }), {
        status: 404,
      });
    });

    render(
      <MemoryRouter initialEntries={['/']}>
        <App fetchImpl={fetchMock as unknown as typeof fetch} />
      </MemoryRouter>,
    );

    // Lands on /portal and hides staff nav items
    expect(await screen.findByText('Portal Self-Service Pelanggan')).toBeInTheDocument();
    expect(screen.getByText(/Alice Wijaya/)).toBeInTheDocument();
    expect(screen.getByText('online')).toBeInTheDocument();
    expect(screen.queryByText('Cabang & RBAC')).not.toBeInTheDocument();
    expect(screen.queryByText('Audit Log & DLQ')).not.toBeInTheDocument();

    // Invoices & QRIS payment
    await user.click(screen.getByRole('tab', { name: /Tagihan & Bayar VA\/QRIS/i }));
    expect(screen.getByText('INV-MDN-202612-0001')).toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: /Bayar QRIS/i }));
    expect(await screen.findByTestId('payment-instruction-card')).toBeInTheDocument();
    expect(screen.getByText(/QRIS-INV-MDN-202612-0001/)).toBeInTheDocument();

    // Open & track incident ticket
    await user.click(screen.getByRole('tab', { name: /Tiket Gangguan/i }));
    await user.type(screen.getByLabelText(/Judul Gangguan/i), 'Modem LOS Merah');
    await user.type(screen.getByLabelText(/Deskripsi Gangguan/i), 'Internet putus sejak pagi');
    await user.click(screen.getByRole('button', { name: /Kirim Tiket Gangguan/i }));
    expect(await screen.findByText('TKT-PORTAL-1234ABCD')).toBeInTheDocument();

    // Self-service package upgrade
    await user.click(screen.getByRole('tab', { name: /Upgrade Paket/i }));
    expect(screen.getByText(/Fiber Home 100 Mbps/)).toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: /Ajukan Upgrade/i }));
    expect(
      await screen.findByText(/Pengajuan upgrade paket berhasil dikirim/i),
    ).toBeInTheDocument();
  });
});
