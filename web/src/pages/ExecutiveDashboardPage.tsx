import type React from 'react';
import { useCallback, useEffect, useState } from 'react';
import { useAuth } from '../auth/AuthContext';
import { KpiCardsAndTables } from '../features/analytics/KpiCardsAndTables';
import type { BranchOption, ExecutiveKpiReport } from '../features/analytics/types';

function defaultDateRange(): { start: string; end: string } {
  const end = new Date();
  const start = new Date(end.getTime() - 30 * 24 * 60 * 60 * 1000);
  return {
    start: start.toISOString().slice(0, 10),
    end: end.toISOString().slice(0, 10),
  };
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
          <span className="badge badge-role">Latensi query: {report.query_duration_ms} ms</span>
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
          <select id="kpi-branch" value={branchId} onChange={(e) => setBranchId(e.target.value)}>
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
      {report && <KpiCardsAndTables report={report} />}
    </section>
  );
}
