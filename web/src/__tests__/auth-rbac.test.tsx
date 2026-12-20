import { describe, expect, it, vi } from 'vitest';
import { render, screen } from '@testing-library/react';
import { MemoryRouter } from 'react-router-dom';
import { TelcoreApiClient } from '../api/client';
import { App } from '../App';

describe('Auth refresh-token handler & Auditor RBAC conditional UI', () => {
  it('automatically refreshes expired access token on 401 and retries the original request', async () => {
    window.localStorage.setItem('telcore_access_token', 'expired-access-token');
    window.localStorage.setItem('telcore_refresh_token', 'valid-refresh-token');

    const fetchMock = vi
      .fn<typeof fetch>()
      // 1st call: protected endpoint rejects expired token with 401
      .mockResolvedValueOnce(
        new Response(JSON.stringify({ error: 'invalid or expired token' }), {
          status: 401,
          headers: { 'Content-Type': 'application/json' },
        }),
      )
      // 2nd call: /api/v1/auth/refresh returns rotated tokens
      .mockResolvedValueOnce(
        new Response(
          JSON.stringify({
            token_type: 'Bearer',
            access_token: 'fresh-access-token',
            refresh_token: 'rotated-refresh-token',
            expires_in: 900,
          }),
          { status: 200, headers: { 'Content-Type': 'application/json' } },
        ),
      )
      // 3rd call: retried original request succeeds with fresh Bearer token
      .mockResolvedValueOnce(
        new Response(
          JSON.stringify([{ id: 'b1', code: 'JKT', name: 'Jakarta', is_active: true }]),
          {
            status: 200,
            headers: { 'Content-Type': 'application/json' },
          },
        ),
      );

    const client = new TelcoreApiClient({ fetchImpl: fetchMock });
    const branches = await client.request<Array<{ code: string }>>('/api/v1/branches');

    expect(branches).toHaveLength(1);
    expect(branches[0].code).toBe('JKT');
    expect(fetchMock).toHaveBeenCalledTimes(3);
    expect(window.localStorage.getItem('telcore_access_token')).toBe('fresh-access-token');
    expect(window.localStorage.getItem('telcore_refresh_token')).toBe('rotated-refresh-token');
  });

  it('renders strictly read-only UI for Auditor with zero mutation buttons across operational routes', async () => {
    window.localStorage.setItem('telcore_access_token', 'auditor-token');
    window.localStorage.setItem('telcore_refresh_token', 'auditor-refresh');

    const auditorProfile = {
      user_id: 'u-auditor',
      username: 'auditor_read',
      roles: ['auditor'],
      permissions: [
        'branch:read',
        'customer:read',
        'package:read',
        'subscription:read',
        'billing:read',
        'payment:read',
        'adjustment:read',
        'tax:read',
        'accounting:read',
        'audit:read',
        'outbox:read',
      ],
      branch_ids: [],
      all_branches: true,
    };

    const fetchMock = vi.fn<typeof fetch>(async (input) => {
      const url = typeof input === 'string' ? input : input.toString();
      if (url.includes('/api/v1/auth/me')) {
        return new Response(JSON.stringify(auditorProfile), {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        });
      }
      if (url.includes('/api/v1/branches')) {
        return new Response(
          JSON.stringify([{ id: 'b1', code: 'JKT', name: 'Jakarta Pusat', is_active: true }]),
          { status: 200, headers: { 'Content-Type': 'application/json' } },
        );
      }
      if (url.includes('/api/v1/customers')) {
        return new Response(
          JSON.stringify([
            {
              id: 'c1',
              customer_code: 'CUST-001',
              customer_type: 'corporate',
              full_name: 'PT Audit Sample',
              email: 'audit@example.com',
              phone: '081200000001',
              billing_address: 'Jl. Audit 1',
            },
          ]),
          { status: 200, headers: { 'Content-Type': 'application/json' } },
        );
      }
      if (url.includes('/api/v1/packages')) {
        return new Response(
          JSON.stringify([
            {
              id: 'p1',
              code: 'PKG-100',
              name: 'Fiber 100Mbps',
              download_mbps: 100,
              upload_mbps: 100,
              mrc_amount: '300000.0000',
              otc_amount: '150000.0000',
              currency: 'IDR',
              sla_tier: 'gold',
            },
          ]),
          { status: 200, headers: { 'Content-Type': 'application/json' } },
        );
      }
      if (url.includes('/api/v1/invoices')) {
        return new Response(
          JSON.stringify([
            {
              id: 'inv1',
              invoice_number: 'INV/JKT/202603/000001',
              customer_id: 'c1',
              subscription_id: 's1',
              issue_date: '2026-03-01',
              due_date: '2026-03-15',
              total_amount: '300000.0000',
              paid_amount: '0.0000',
              status: 'issued',
              currency: 'IDR',
            },
          ]),
          { status: 200, headers: { 'Content-Type': 'application/json' } },
        );
      }
      if (url.includes('/api/v1/audit-logs')) {
        return new Response(JSON.stringify([]), {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        });
      }
      if (url.includes('/api/v1/admin/outbox/dlq')) {
        return new Response(JSON.stringify([]), {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        });
      }
      return new Response(JSON.stringify({}), {
        status: 200,
        headers: { 'Content-Type': 'application/json' },
      });
    });

    const routesToAudit = [
      '/branches',
      '/customers',
      '/catalog',
      '/billing',
      '/payments',
      '/audit',
    ];
    for (const route of routesToAudit) {
      const { unmount } = render(
        <MemoryRouter initialEntries={[route]}>
          <App fetchImpl={fetchMock} />
        </MemoryRouter>,
      );

      await screen.findByText(/Read-Only Auditor/i);

      // Assert zero mutation buttons exist on the page for Auditor
      const mutationButtons = screen.queryAllByRole('button', {
        name: /Tambah|Buat|Simpan|Jalankan Billing|Verifikasi|Setujui|Tolak|Requeue|Nonaktifkan|Aktifkan/i,
      });
      expect(mutationButtons).toHaveLength(0);
      unmount();
    }
  });
});
