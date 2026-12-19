import React, { useCallback, useEffect, useState } from 'react';
import { useAuth } from '../auth/AuthContext';

interface BranchOption {
  id: string;
  code: string;
  name: string;
}

interface SegmentKpiBreakdown {
  segment: string;
  active_customers: number;
  active_subscriptions: number;
  mrr: string;
  arpu: string;
  total_invoiced: string;
  total_collected: string;
  collection_ratio_percent: string;
}

interface BranchKpiBreakdown {
  branch_id: string;
  branch_code: string;
  branch_name: string;
  active_customers: number;
  active_subscriptions: number;
  mrr: string;
  total_invoiced: string;
  total_collected: string;
  collection_ratio_percent: string;
  total_tickets: number;
  sla_compliance_percent: string;
}

interface ExecutiveKpiReport {
  period_start: string;
  period_end: string;
  branch_id?: string | null;
  customer_segment: string;
  currency: string;
  mrr: string;
  active_customers: number;
  active_subscriptions: number;
  arpu: string;
  new_subscriptions: number;
  churned_subscriptions: number;
  net_subscription_growth: number;
  churn_rate_percent: string;
  total_invoiced: string;
  total_collected: string;
  subledger_ar_billed: string;
  subledger_settled_payments: string;
  collection_ratio_percent: string;
  total_tickets: number;
  sla_compliant_tickets: number;
  sla_breached_tickets: number;
  sla_compliance_percent: string;
  segment_breakdown: SegmentKpiBreakdown[];
  branch_breakdown: BranchKpiBreakdown[];
  query_duration_ms: number;
}

function defaultDateRange(): { start: string; end: string } {
  const end = new Date();
  const start = new Date(end.getTime() - 30 * 24 * 60 * 60 * 1000);
  return {
    start: start.toISOString().slice(0, 10),
    end: end.toISOString().slice(0, 10),
  };
}

function formatIdr(val: string | number): string {
  const num = Number(val);
  if (Number.isNaN(num)) return String(val);
  return new Intl.NumberFormat('id-ID', {
    style: 'currency',
    currency: 'IDR',
    maximumFractionDigits: 2,
  }).format(num);
}

function clampPercent(val: string | number): number {
  const n = Number(val);
  if (Number.isNaN(n)) return 0;
  return Math.max(0, Math.min(100, n));
}

export function ExecutiveDashboardPage(): React.ReactElement {
  const { client, hasPermission } = useAuth();
  const defaults = defaultDateRange();

  const [periodStart, setPeriodStart] = useState(defaults.start);
  const [periodEnd, setPeriodEnd] = useState(defaults.end);
  const [branchId, setBranchId] = useState('');
  const [customerSegment, setCustomerSegment] = useState('all');
  const [branches, setBranches] = useState<BranchOption[]>([]);
  const [report, setReport] = useState<ExecutiveKpiReport | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);

  useEffect(() => {
    if (!hasPermission('branch:read')) return;
    void client
      .request<BranchOption[]>('/api/v1/branches')
      .then((rows) => setBranches(Array.isArray(rows) ? rows : []))
      .catch(() => {
        // Branch filter dropdown is optional when branch:read is unavailable
      });
  }, [client, hasPermission]);

  const loadKpis = useCallback(async () => {
    setLoading(true);
    setError(null);
    const params = new URLSearchParams();
    if (periodStart) params.set('period_start', periodStart);
    if (periodEnd) params.set('period_end', periodEnd);
    if (branchId) params.set('branch_id', branchId);
    if (customerSegment && customerSegment !== 'all') {
      params.set('customer_segment', customerSegment);
    }
    try {
      const data = await client.request<ExecutiveKpiReport>(
        `/api/v1/analytics/executive-kpis?${params.toString()}`,
      );
      setReport(data);
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Gagal memuat KPI eksekutif');
    } finally {
      setLoading(false);
    }
  }, [branchId, client, customerSegment, periodEnd, periodStart]);

  useEffect(() => {
    void loadKpis();
  }, [loadKpis]);

  return (
    <section className="card">
      <div
        style={{
          display: 'flex',
          justifyContent: 'space-between',
          alignItems: 'center',
          gap: 12,
          flexWrap: 'wrap',
        }}
      >
        <h2>Dasbor Eksekutif &amp; KPI ISP</h2>
        {report && (
          <span className="badge badge-role">
            Latensi query: {report.query_duration_ms} ms
          </span>
        )}
      </div>

      {error && <div className="error-banner">{error}</div>}

      <div className="form-grid" style={{ marginBottom: 16 }}>
        <div className="field">
          <label htmlFor="kpi-period-start">Periode Mulai</label>
          <input
            id="kpi-period-start"
            type="date"
            value={periodStart}
            onChange={(e) => setPeriodStart(e.target.value)}
          />
        </div>
        <div className="field">
          <label htmlFor="kpi-period-end">Periode Selesai</label>
          <input
            id="kpi-period-end"
            type="date"
            value={periodEnd}
            onChange={(e) => setPeriodEnd(e.target.value)}
          />
        </div>
        <div className="field">
          <label htmlFor="kpi-branch">Cabang / Area</label>
          <select
            id="kpi-branch"
            value={branchId}
            onChange={(e) => setBranchId(e.target.value)}
          >
            <option value="">Semua Cabang</option>
            {branches.map((b) => (
              <option key={b.id} value={b.id}>
                {b.code} — {b.name}
              </option>
            ))}
          </select>
        </div>
        <div className="field">
          <label htmlFor="kpi-segment">Segmen Pelanggan</label>
          <select
            id="kpi-segment"
            value={customerSegment}
            onChange={(e) => setCustomerSegment(e.target.value)}
          >
            <option value="all">Semua Segmen</option>
            <option value="residential">Residensial</option>
            <option value="corporate">Korporat</option>
          </select>
        </div>
      </div>

      {loading && <p>Memuat agregasi KPI...</p>}

      {report && (
        <>
          <div
            style={{
              display: 'grid',
              gridTemplateColumns: 'repeat(auto-fit, minmax(220px, 1fr))',
              gap: 12,
              marginBottom: 20,
            }}
          >
            <div className="card">
              <h3>MRR (Monthly Recurring Revenue)</h3>
              <p style={{ fontSize: '1.35rem', fontWeight: 700, margin: '6px 0' }}>
                {formatIdr(report.mrr)}
              </p>
              <small>
                {report.active_customers} pelanggan aktif | {report.active_subscriptions} langganan
              </small>
            </div>

            <div className="card">
              <h3>ARPU</h3>
              <p style={{ fontSize: '1.35rem', fontWeight: 700, margin: '6px 0' }}>
                {formatIdr(report.arpu)}
              </p>
              <small>Rata-rata MRR per pelanggan aktif</small>
            </div>

            <div className="card">
              <h3>Pertumbuhan vs Churn</h3>
              <p style={{ fontSize: '1.2rem', fontWeight: 700, margin: '6px 0' }}>
                +{report.new_subscriptions} Baru / -{report.churned_subscriptions} Churn
              </p>
              <small>
                Net: {report.net_subscription_growth >= 0 ? '+' : ''}
                {report.net_subscription_growth} | Churn Rate: {report.churn_rate_percent}%
              </small>
            </div>

            <div className="card">
              <h3>Kolektibilitas Pembayaran</h3>
              <p style={{ fontSize: '1.35rem', fontWeight: 700, margin: '6px 0' }}>
                {report.collection_ratio_percent}%
              </p>
              <div
                aria-label="Progress kolektibilitas"
                style={{
                  height: 8,
                  background: '#e2e8f0',
                  borderRadius: 4,
                  overflow: 'hidden',
                  marginBottom: 6,
                }}
              >
                <div
                  style={{
                    width: `${clampPercent(report.collection_ratio_percent)}%`,
                    height: '100%',
                    background: '#0f766e',
                  }}
                />
              </div>
              <small>
                Terkumpul {formatIdr(report.total_collected)} / Tagihan{' '}
                {formatIdr(report.total_invoiced)} (Sub-ledger AR:{' '}
                {formatIdr(report.subledger_ar_billed)})
              </small>
            </div>

            <div className="card">
              <h3>Kepatuhan SLA Tiket</h3>
              <p style={{ fontSize: '1.35rem', fontWeight: 700, margin: '6px 0' }}>
                {report.sla_compliance_percent}%
              </p>
              <div
                aria-label="Progress SLA"
                style={{
                  height: 8,
                  background: '#e2e8f0',
                  borderRadius: 4,
                  overflow: 'hidden',
                  marginBottom: 6,
                }}
              >
                <div
                  style={{
                    width: `${clampPercent(report.sla_compliance_percent)}%`,
                    height: '100%',
                    background: '#2563eb',
                  }}
                />
              </div>
              <small>
                {report.sla_compliant_tickets} patuh / {report.sla_breached_tickets} breach (Total:{' '}
                {report.total_tickets} tiket)
              </small>
            </div>
          </div>

          <h3>Breakdown Segmen Pelanggan</h3>
          <table className="data-table" style={{ marginBottom: 20 }}>
            <thead>
              <tr>
                <th>Segmen</th>
                <th>Pelanggan Aktif</th>
                <th>Langganan Aktif</th>
                <th>MRR</th>
                <th>ARPU</th>
                <th>Kolektibilitas</th>
              </tr>
            </thead>
            <tbody>
              {report.segment_breakdown.map((seg) => (
                <tr key={seg.segment}>
                  <td>{seg.segment === 'corporate' ? 'Korporat' : 'Residensial'}</td>
                  <td>{seg.active_customers}</td>
                  <td>{seg.active_subscriptions}</td>
                  <td>{formatIdr(seg.mrr)}</td>
                  <td>{formatIdr(seg.arpu)}</td>
                  <td>{seg.collection_ratio_percent}%</td>
                </tr>
              ))}
            </tbody>
          </table>

          <h3>Breakdown per Cabang</h3>
          <table className="data-table">
            <thead>
              <tr>
                <th>Cabang</th>
                <th>Pelanggan Aktif</th>
                <th>MRR</th>
                <th>Tagihan</th>
                <th>Kolektibilitas</th>
                <th>SLA Tiket</th>
              </tr>
            </thead>
            <tbody>
              {report.branch_breakdown.length === 0 ? (
                <tr>
                  <td colSpan={6}>Belum ada data cabang untuk filter ini.</td>
                </tr>
              ) : (
                report.branch_breakdown.map((b) => (
                  <tr key={b.branch_id}>
                    <td>
                      {b.branch_code} — {b.branch_name}
                    </td>
                    <td>{b.active_customers}</td>
                    <td>{formatIdr(b.mrr)}</td>
                    <td>{formatIdr(b.total_invoiced)}</td>
                    <td>{b.collection_ratio_percent}%</td>
                    <td>
                      {b.sla_compliance_percent}% ({b.total_tickets} tiket)
                    </td>
                  </tr>
                ))
              )}
            </tbody>
          </table>
        </>
      )}
    </section>
  );
}
