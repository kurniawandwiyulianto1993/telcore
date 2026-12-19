import { describe, expect, it, vi } from 'vitest';
import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { MemoryRouter } from 'react-router-dom';
import { App } from '../App';

describe('Field Service Mobile PWA Technician UI', () => {
  it('supports PSB accept, GPS check-in, and Order-to-Activate completion with BAA signature', async () => {
    const user = userEvent.setup();
    window.localStorage.setItem('telcore_access_token', 'tech-token');
    window.localStorage.setItem('telcore_refresh_token', 'tech-refresh');

    const workOrders = [
      {
        id: 'wo-psb-1',
        wo_number: 'WO-PSB-001',
        wo_kind: 'psb',
        status: 'assigned',
        subscription_id: 'sub-1',
        assigned_technician_id: 'u-tech-1',
        scheduled_at: '2026-12-20T09:00:00Z',
        installation_photo_keys: [],
      },
    ];

    const techProfile = {
      user_id: 'u-tech-1',
      username: 'tech.budi',
      roles: ['field_technician'],
      permissions: ['field_service:read', 'field_service:write'],
      branch_ids: [],
      all_branches: true,
    };

    const fetchMock = vi.fn<typeof fetch>(async (input, init) => {
      const url = typeof input === 'string' ? input : input.toString();
      const method = (init?.method ?? 'GET').toUpperCase();
      const body = init?.body ? JSON.parse(String(init.body)) : undefined;

      if (url.includes('/api/v1/auth/me')) {
        return new Response(JSON.stringify(techProfile), {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        });
      }
      if (url.includes('/api/v1/field-service/work-orders/wo-psb-1/accept') && method === 'POST') {
        workOrders[0].status = 'accepted';
        return new Response(JSON.stringify(workOrders[0]), {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        });
      }
      if (url.includes('/api/v1/field-service/work-orders/wo-psb-1/checkin') && method === 'POST') {
        expect(body.latitude).toBeCloseTo(-6.2088);
        workOrders[0].status = 'checked_in';
        return new Response(JSON.stringify(workOrders[0]), {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        });
      }
      if (
        url.includes('/api/v1/field-service/work-orders/wo-psb-1/complete-psb') &&
        method === 'POST'
      ) {
        expect(body.cpe_serial_number).toBe('ZTEG-PSB-0001');
        expect(body.baa_signer_name).toBe('Budi Santoso');
        workOrders[0].status = 'completed';
        return new Response(
          JSON.stringify({
            work_order: workOrders[0],
            subscription_status: 'active',
            installed_device_id: 'dev-1',
            installed_serial_number: 'ZTEG-PSB-0001',
            odp_assignment_id: 'odp-asgn-1',
            first_invoice_id: 'inv-1',
            first_invoice_number: 'INV-202612-0001',
            first_invoice_total: '333000.00',
            provisioning_outbox_id: 'outbox-1',
          }),
          {
            status: 200,
            headers: { 'Content-Type': 'application/json' },
          },
        );
      }
      if (url.includes('/api/v1/field-service/work-orders') && method === 'GET') {
        return new Response(JSON.stringify(workOrders), {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        });
      }

      return new Response(JSON.stringify({ error: `Unhandled ${method} ${url}` }), {
        status: 404,
      });
    });

    render(
      <MemoryRouter initialEntries={['/field-service']}>
        <App fetchImpl={fetchMock} />
      </MemoryRouter>,
    );

    expect(await screen.findByText('WO-PSB-001')).toBeInTheDocument();

    await user.click(screen.getByRole('button', { name: 'Terima Tugas' }));
    expect(await screen.findByText(/diterima oleh teknisi/i)).toBeInTheDocument();

    await user.click(screen.getByRole('button', { name: 'Check-in Lokasi GPS' }));
    expect(await screen.findByText(/Check-in GPS berhasil/i)).toBeInTheDocument();

    await user.type(screen.getByLabelText(/Scan \/ Input SN CPE/i), 'ZTEG-PSB-0001');
    await user.type(screen.getByLabelText(/ODP ID/i), '11111111-1111-1111-1111-111111111111');
    await user.type(screen.getByLabelText(/Nama Penandatangan BAA/i), 'Budi Santoso');
    await user.type(
      screen.getByLabelText(/Tanda Tangan Digital BAA/i),
      'data:image/png;base64,iVBORw0KGgo=',
    );

    await user.click(screen.getByRole('button', { name: /Selesaikan PSB/i }));
    expect((await screen.findAllByText(/INV-202612-0001/)).length).toBeGreaterThanOrEqual(1);
  });

  it('enforces read-only view for auditor without field_service:write', async () => {
    window.localStorage.setItem('telcore_access_token', 'aud-token');
    window.localStorage.setItem('telcore_refresh_token', 'aud-refresh');

    const auditorProfile = {
      user_id: 'u-aud',
      username: 'auditor.one',
      roles: ['auditor'],
      permissions: ['field_service:read'],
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
      if (url.includes('/api/v1/field-service/work-orders')) {
        return new Response(
          JSON.stringify([
            {
              id: 'wo-inc-1',
              wo_number: 'WO-INC-001',
              wo_kind: 'incident_replacement',
              status: 'assigned',
              subscription_id: 'sub-2',
              assigned_technician_id: 'u-tech-2',
              scheduled_at: '2026-12-20T10:00:00Z',
              installation_photo_keys: [],
            },
          ]),
          {
            status: 200,
            headers: { 'Content-Type': 'application/json' },
          },
        );
      }
      return new Response(JSON.stringify([]), { status: 200 });
    });

    render(
      <MemoryRouter initialEntries={['/field-service']}>
        <App fetchImpl={fetchMock} />
      </MemoryRouter>,
    );

    expect(await screen.findByText('WO-INC-001')).toBeInTheDocument();
    expect(screen.getByRole('note')).toHaveTextContent(/Mode Read-Only/i);
    expect(screen.queryByRole('button', { name: 'Terima Tugas' })).not.toBeInTheDocument();
  });
});
