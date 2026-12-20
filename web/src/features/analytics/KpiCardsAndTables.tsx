import type React from 'react';
import { type ExecutiveKpiReport, clampPercent, formatIdr } from './types';

interface KpiCardsAndTablesProps {
  report: ExecutiveKpiReport;
}

export function KpiCardsAndTables({ report }: KpiCardsAndTablesProps): React.ReactElement {
  const collectionPct = clampPercent(report.collection_ratio_percent);
  const slaPct = clampPercent(report.sla_compliance_percent);

  return (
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
            role="progressbar"
            aria-label="Progress kolektibilitas"
            aria-valuenow={collectionPct}
            aria-valuemin={0}
            aria-valuemax={100}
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
                width: `${collectionPct}%`,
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
            role="progressbar"
            aria-label="Progress SLA"
            aria-valuenow={slaPct}
            aria-valuemin={0}
            aria-valuemax={100}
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
                width: `${slaPct}%`,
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
  );
}
