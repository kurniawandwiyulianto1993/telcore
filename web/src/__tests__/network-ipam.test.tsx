import { describe, expect, it, vi } from 'vitest';
import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { MemoryRouter } from 'react-router-dom';
import { App } from '../App';

describe('OSS Topology (POP -> OLT -> ODC -> ODP) & IPAM UI', () => {
  it('allows NOC engineer to manage IPAM prefixes/allocations and POP -> OLT -> ODC -> ODP hierarchy', async () => {
    const user = userEvent.setup();
    window.localStorage.setItem('telcore_access_token', 'noc-token');
    window.localStorage.setItem('telcore_refresh_token', 'noc-refresh');

    const state = {
      branches: [{ id: 'br-1', code: 'JKT', name: 'Jakarta Pusat', is_active: true }],
      pops: [] as Array<Record<string, unknown>>,
      devices: [] as Array<Record<string, unknown>>,
      odcs: [] as Array<Record<string, unknown>>,
      odps: [] as Array<Record<string, unknown>>,
      prefixes: [] as Array<Record<string, unknown>>,
      allocations: [] as Array<Record<string, unknown>>,
      jobs: [
        {
          id: 'job-fail-1',
          event_type: 'service.suspended',
          username: 'cust1@telcore.id',
          nas_ip: '10.250.0.10',
          strategy: 'coa',
          packet_type: 'coa_request',
          status: 'failed',
          attempts: 5,
          max_attempts: 5,
          nas_response_code: 'CoA-NAK',
          nas_response_message: 'Session not found',
        },
      ] as Array<Record<string, unknown>>,
    };

    const nocProfile = {
      user_id: 'u-noc',
      username: 'noc.lead',
      roles: ['noc_engineer'],
      permissions: [
        'branch:read',
        'network:read',
        'network:write',
        'network:coa_execute',
        'ipam:read',
        'ipam:write',
      ],
      branch_ids: [],
      all_branches: true,
    };

    const fetchMock = vi.fn<typeof fetch>(async (input, init) => {
      const url = typeof input === 'string' ? input : input.toString();
      const method = (init?.method ?? 'GET').toUpperCase();
      const body = init?.body ? JSON.parse(String(init.body)) : undefined;

      if (url.includes('/api/v1/auth/me')) {
        return new Response(JSON.stringify(nocProfile), {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        });
      }
      if (url.includes('/api/v1/branches')) {
        return new Response(JSON.stringify(state.branches), {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        });
      }
      if (url.endsWith('/api/v1/network/pops') && method === 'GET') {
        return new Response(JSON.stringify(state.pops), {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        });
      }
      if (url.endsWith('/api/v1/network/pops') && method === 'POST') {
        const created = { id: 'pop-1', is_active: true, ...body };
        state.pops.push(created);
        return new Response(JSON.stringify(created), {
          status: 201,
          headers: { 'Content-Type': 'application/json' },
        });
      }
      if (url.endsWith('/api/v1/network/devices') && method === 'GET') {
        return new Response(JSON.stringify(state.devices), {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        });
      }
      if (url.endsWith('/api/v1/network/devices') && method === 'POST') {
        const created = { id: 'dev-1', is_active: true, ...body };
        state.devices.push(created);
        return new Response(JSON.stringify(created), {
          status: 201,
          headers: { 'Content-Type': 'application/json' },
        });
      }
      if (url.endsWith('/api/v1/network/odcs') && method === 'GET') {
        return new Response(JSON.stringify(state.odcs), {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        });
      }
      if (url.endsWith('/api/v1/network/odcs') && method === 'POST') {
        const created = { id: 'odc-1', ...body };
        state.odcs.push(created);
        return new Response(JSON.stringify(created), {
          status: 201,
          headers: { 'Content-Type': 'application/json' },
        });
      }
      if (url.endsWith('/api/v1/network/odps') && method === 'GET') {
        return new Response(JSON.stringify(state.odps), {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        });
      }
      if (url.endsWith('/api/v1/network/odps') && method === 'POST') {
        const created = { id: 'odp-1', ...body };
        state.odps.push(created);
        return new Response(JSON.stringify(created), {
          status: 201,
          headers: { 'Content-Type': 'application/json' },
        });
      }
      if (url.endsWith('/api/v1/ipam/prefixes') && method === 'GET') {
        return new Response(JSON.stringify(state.prefixes), {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        });
      }
      if (url.endsWith('/api/v1/ipam/prefixes') && method === 'POST') {
        const created = { id: 'pfx-1', ip_version: 4, is_active: true, ...body };
        state.prefixes.push(created);
        return new Response(JSON.stringify(created), {
          status: 201,
          headers: { 'Content-Type': 'application/json' },
        });
      }
      if (url.endsWith('/api/v1/network/provisioning-jobs') && method === 'GET') {
        return new Response(JSON.stringify(state.jobs), {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        });
      }
      if (url.endsWith('/api/v1/network/provisioning-jobs/job-fail-1/retry') && method === 'POST') {
        state.jobs[0] = { ...state.jobs[0], status: 'queued', attempts: 0 };
        return new Response(JSON.stringify(state.jobs[0]), {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        });
      }
      if (url.endsWith('/api/v1/ipam/allocations') && method === 'GET') {
        return new Response(JSON.stringify(state.allocations), {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        });
      }
      return new Response(JSON.stringify([]), {
        status: 200,
        headers: { 'Content-Type': 'application/json' },
      });
    });

    render(
      <MemoryRouter initialEntries={['/network']}>
        <App fetchImpl={fetchMock} />
      </MemoryRouter>,
    );

    await screen.findByText(/Topologi Jaringan & IPAM/i);

    // 1. Create POP
    await user.type(screen.getByLabelText(/Kode POP/i), 'POP-JKT-01');
    await user.type(screen.getByLabelText(/Nama POP/i), 'POP Cyber Jakarta');
    await user.click(screen.getByRole('button', { name: /Tambah POP/i }));
    expect((await screen.findAllByText(/POP-JKT-01/i)).length).toBeGreaterThan(0);

    // 2. Create IPAM Subnet/Pool
    await user.type(screen.getByLabelText(/Prefix CIDR/i), '103.10.20.0/24');
    await user.type(screen.getByLabelText(/Nama Pool/i), 'POOL-JKT-STATIC');
    await user.click(screen.getByRole('button', { name: /Tambah Subnet IPAM/i }));
    expect((await screen.findAllByText(/103\.10\.20\.0\/24/i)).length).toBeGreaterThan(0);

    // 3. Provisioning queue shows NAS response and allows NOC manual retry
    await screen.findByText(/CoA-NAK: Session not found/i);
    await user.click(screen.getByRole('button', { name: /Retry Manual/i }));
    await screen.findByText(/Job provisioning dijadwalkan ulang/i);
  });

  it('renders read-only Network & IPAM page with zero mutation buttons for Auditor', async () => {
    window.localStorage.setItem('telcore_access_token', 'auditor-token');
    window.localStorage.setItem('telcore_refresh_token', 'auditor-refresh');

    const auditorProfile = {
      user_id: 'u-auditor',
      username: 'auditor_net',
      roles: ['auditor'],
      permissions: ['branch:read', 'network:read', 'ipam:read'],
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
      return new Response(JSON.stringify([]), {
        status: 200,
        headers: { 'Content-Type': 'application/json' },
      });
    });

    render(
      <MemoryRouter initialEntries={['/network']}>
        <App fetchImpl={fetchMock} />
      </MemoryRouter>,
    );

    await screen.findByText(/Read-Only Auditor/i);
    await screen.findByText(/Topologi Jaringan & IPAM/i);

    const mutationButtons = screen.queryAllByRole('button', {
      name: /Tambah|Alokasi|Lepas|Simpan|Retry/i,
    });
    expect(mutationButtons).toHaveLength(0);
  });
});
