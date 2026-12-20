import { describe, expect, it, vi } from 'vitest';
import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { MemoryRouter } from 'react-router-dom';
import { App } from '../App';

describe('One-Click Customer Service Diagnostics Panel (OLT Optical & PPPoE)', () => {
  it('displays ONT optical Rx/Tx dBm, PPPoE session uptime, traffic samples, and OLT logs in one panel for CS/NOC', async () => {
    const user = userEvent.setup();
    window.localStorage.setItem('telcore_access_token', 'cs-diag-token');
    window.localStorage.setItem('telcore_refresh_token', 'cs-diag-refresh');

    const profile = {
      user_id: 'u-cs',
      username: 'cs.jakarta',
      roles: ['sales_cs'],
      permissions: ['diagnostics:read', 'customer:read'],
      branch_ids: ['br-jkt'],
      all_branches: false,
    };

    const diagReport = {
      subscription_id: 'sub-1001',
      subscription_status: 'active',
      branch_id: 'br-jkt',
      customer_name: 'Rina Optical',
      package_name: 'Fiber 200Mbps',
      olt_device_id: 'olt-1',
      olt_code: 'OLT-HW-01',
      olt_vendor: 'huawei',
      onu_serial: 'HWTC11223344',
      optical: {
        id: 'opt-1',
        onu_serial: 'HWTC11223344',
        oper_status: 'online',
        rx_power_dbm: '-20.15',
        tx_power_dbm: '2.30',
        temperature_c: '40.2',
        voltage_v: '3.30',
        health: 'optimal',
        sampled_at: '2026-12-20T04:00:00Z',
      },
      pppoe_session: {
        username: 'rina.pppoe@telcore.id',
        access_method: 'pppoe',
        online: true,
        framed_ip: '100.64.10.25',
        nas_ip: '10.10.0.1',
        acct_session_id: 'sess-991',
        uptime_seconds: 7265,
        input_octets: 1200000,
        output_octets: 9500000,
      },
      traffic_samples: [
        {
          id: 'tr-1',
          rx_mbps: '85.50',
          tx_mbps: '24.10',
          sampled_at: '2026-12-20T04:01:00Z',
        },
      ],
      recent_provisioning_logs: [
        {
          id: 'log-1',
          vendor: 'huawei',
          pon_slot: 2,
          pon_port: 4,
          onu_id: 7,
          onu_serial: 'HWTC11223344',
          vlan_id: 310,
          status: 'succeeded',
          vendor_response: 'OK: 6 commands applied',
          executed_at: '2026-12-20T03:55:00Z',
        },
      ],
    };

    const fetchMock = vi.fn<typeof fetch>(async (input) => {
      const url = typeof input === 'string' ? input : input.toString();
      if (url.includes('/api/v1/auth/me')) {
        return new Response(JSON.stringify(profile), {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        });
      }
      if (url.includes('/api/v1/subscriptions/sub-1001/diagnostics')) {
        return new Response(JSON.stringify(diagReport), {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        });
      }
      return new Response(JSON.stringify({ error: 'not found' }), { status: 404 });
    });

    render(
      <MemoryRouter initialEntries={['/diagnostics']}>
        <App fetchImpl={fetchMock} />
      </MemoryRouter>,
    );

    const input = await screen.findByLabelText(/ID Langganan/i);
    await user.type(input, 'sub-1001');
    await user.click(screen.getByRole('button', { name: /Jalankan Diagnostik/i }));

    expect(await screen.findByText(/Rina Optical/i)).toBeInTheDocument();
    expect(screen.getByText(/-20.15 dBm/i)).toBeInTheDocument();
    expect(screen.getByText(/optimal/i)).toBeInTheDocument();
    expect(screen.getByText(/rina.pppoe@telcore.id/i)).toBeInTheDocument();
    expect(screen.getByText('ONLINE')).toBeInTheDocument();
    expect(screen.getByText(/85.50 Mbps/i)).toBeInTheDocument();
    expect(screen.getByText(/0\/2\/4:7/i)).toBeInTheDocument();
  });
});
