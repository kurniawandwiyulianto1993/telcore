import { describe, expect, it, vi } from 'vitest';
import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { MemoryRouter } from 'react-router-dom';
import { App } from '../App';

describe('Executive Analytics & ISP KPI Dashboard UI', () => {
  it('renders MRR, ARPU, growth vs churn, collection ratio, SLA compliance, and supports segment filtering', async () => {
    const user = userEvent.setup();
    window.localStorage.setItem('telcore_access_token', 'exec-token');
    window.localStorage.setItem('telcore_refresh_token', 'exec-refresh');

    const profile = {
      user_id: 'u-fin',
      username: 'finance.mgr',
      roles: ['finance_manager'],
      permissions: ['analytics:read', 'branch:read'],
      branch_ids: [],
      all_branches: true,
    };

    const allKpis = {
      period_start: '2026-11-20',
      period_end: '2026-12-20',
      branch_id: null,
      customer_segment: 'all',
      currency: 'IDR',
      mrr: '1200000.0000',
      active_customers: 2,
      active_subscriptions: 2,
      arpu: '600000.00',
      new_subscriptions: 3,
      churned_subscriptions: 1,
      net_subscription_growth: 2,
      churn_rate_percent: '33.33',
      total_invoiced: '1200000.0000',
      total_collected: '750000.0000',
      subledger_ar_billed: '1200000.0000',
      subledger_settled_payments: '750000.0000',
      collection_ratio_percent: '62.50',
      total_tickets: 2,
      sla_compliant_tickets: 1,
      sla_breached_tickets: 1,
      sla_compliance_percent: '50.00',
      segment_breakdown: [
        {
          segment: 'corporate',
          active_customers: 1,
          active_subscriptions: 1,
          mrr: '900000.0000',
          arpu: '900000.00',
          total_invoiced: '900000.0000',
          total_collected: '450000.0000',
          collection_ratio_percent: '50.00',
        },
        {
          segment: 'residential',
          active_customers: 1,
          active_subscriptions: 1,
          mrr: '300000.0000',
          arpu: '300000.00',
          total_invoiced: '300000.0000',
          total_collected: '300000.0000',
          collection_ratio_percent: '100.00',
        },
      ],
      branch_breakdown: [
        {
          branch_id: 'br-jkt',
          branch_code: 'JKT',
          branch_name: 'Jakarta Pusat',
          active_customers: 2,
          active_subscriptions: 2,
          mrr: '1200000.0000',
          total_invoiced: '1200000.0000',
          total_collected: '750000.0000',
          collection_ratio_percent: '62.50',
          total_tickets: 2,
          sla_compliance_percent: '50.00',
        },
      ],
      query_duration_ms: 8,
    };

    const corpKpis = {
      ...allKpis,
      customer_segment: 'corporate',
      mrr: '900000.0000',
      active_customers: 1,
      active_subscriptions: 1,
      arpu: '900000.00',
      collection_ratio_percent: '50.00',
      sla_compliance_percent: '95.00',
      segment_breakdown: [allKpis.segment_breakdown[0]],
    };

    const fetchMock = vi.fn<typeof fetch>(async (input) => {
      const url = typeof input === 'string' ? input : input.toString();
      if (url.includes('/api/v1/auth/me')) {
        return new Response(JSON.stringify(profile), {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        });
      }
      if (url.includes('/api/v1/branches')) {
        return new Response(
          JSON.stringify([{ id: 'br-jkt', code: 'JKT', name: 'Jakarta Pusat' }]),
          { status: 200, headers: { 'Content-Type': 'application/json' } },
        );
      }
      if (url.includes('/api/v1/analytics/executive-kpis')) {
        const isCorp = url.includes('customer_segment=corporate');
        return new Response(JSON.stringify(isCorp ? corpKpis : allKpis), {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        });
      }
      return new Response(JSON.stringify([]), { status: 200 });
    });

    render(
      <MemoryRouter initialEntries={['/analytics']}>
        <App fetchImpl={fetchMock} />
      </MemoryRouter>,
    );

    expect(await screen.findByText(/Latensi query: 8 ms/i)).toBeInTheDocument();
    expect(screen.getAllByText(/62\.50%/).length).toBeGreaterThanOrEqual(1);
    expect(screen.getByText(/\+3 Baru \/ -1 Churn/)).toBeInTheDocument();

    // Switch filter to Corporate segment
    await user.selectOptions(screen.getByLabelText(/Segmen Pelanggan/i), 'corporate');
    expect(await screen.findByText(/95\.00%/)).toBeInTheDocument();
  });
});
