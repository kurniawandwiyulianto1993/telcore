import type React from 'react';
import { useState } from 'react';
import { useAuth } from '../auth/AuthContext';

export interface OntOpticalSnapshot {
  id: string;
  onu_serial: string;
  oper_status: string;
  rx_power_dbm: string | null;
  tx_power_dbm: string | null;
  temperature_c: string | null;
  voltage_v: string | null;
  health: string;
  sampled_at: string;
}

export interface PppoeSessionDiagnostics {
  username: string | null;
  access_method: string | null;
  online: boolean;
  framed_ip: string | null;
  nas_ip: string | null;
  acct_session_id: string | null;
  uptime_seconds: number;
  input_octets: number;
  output_octets: number;
}

export interface TrafficSample {
  id: string;
  rx_mbps: string;
  tx_mbps: string;
  sampled_at: string;
}

export interface OltProvisionLog {
  id: string;
  vendor: string;
  pon_slot: number;
  pon_port: number;
  onu_id: number;
  onu_serial: string;
  vlan_id: number;
  status: string;
  vendor_response: string | null;
  executed_at: string;
}

export interface SubscriptionDiagnosticsReport {
  subscription_id: string;
  subscription_status: string;
  branch_id: string;
  customer_name: string;
  package_name: string;
  olt_device_id: string | null;
  olt_code: string | null;
  olt_vendor: string | null;
  onu_serial: string | null;
  optical: OntOpticalSnapshot | null;
  pppoe_session: PppoeSessionDiagnostics;
  traffic_samples: TrafficSample[];
  recent_provisioning_logs: OltProvisionLog[];
}

function formatUptime(seconds: number): string {
  const h = Math.floor(seconds / 3600);
  const m = Math.floor((seconds % 3600) / 60);
  const s = seconds % 60;
  return `${h}j ${m}m ${s}d`;
}

export function ServiceDiagnosticsPage(): React.ReactElement {
  const { client } = useAuth();
  const [subscriptionId, setSubscriptionId] = useState('');
  const [report, setReport] = useState<SubscriptionDiagnosticsReport | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const runDiagnostics = async (e?: React.FormEvent) => {
    if (e) e.preventDefault();
    const trimmed = subscriptionId.trim();
    if (!trimmed) {
      setError('Masukkan ID langganan terlebih dahulu.');
      return;
    }
    setLoading(true);
    setError(null);
    try {
      const data = await client.request<SubscriptionDiagnosticsReport>(
        `/api/v1/subscriptions/${encodeURIComponent(trimmed)}/diagnostics`,
      );
      setReport(data);
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Gagal memuat diagnostik layanan');
      setReport(null);
    } finally {
      setLoading(false);
    }
  };

  return (
    <section className="page-section">
      <div className="page-header">
        <div>
          <h1>Diagnostik Layanan Satu-Klik (OLT &amp; PPPoE)</h1>
          <p className="muted">
            Periksa redaman optik ONT (Rx/Tx dBm), status sesi PPPoE terkini, uptime, dan grafik
            trafik real-time tanpa login CLI.
          </p>
        </div>
      </div>

      <form onSubmit={runDiagnostics} className="card form-inline" aria-label="Cek Diagnostik">
        <label htmlFor="diag-sub-id">ID Langganan</label>
        <input
          id="diag-sub-id"
          type="text"
          placeholder="UUID langganan..."
          value={subscriptionId}
          onChange={(e) => setSubscriptionId(e.target.value)}
        />
        <button type="submit" className="btn-primary" disabled={loading}>
          {loading ? 'Memeriksa...' : 'Jalankan Diagnostik'}
        </button>
      </form>

      {error && (
        <div role="alert" className="alert alert-error">
          {error}
        </div>
      )}

      {report && (
        <div className="diagnostics-grid">
          <div className="card">
            <h2>Profil Layanan</h2>
            <p>
              <strong>{report.customer_name}</strong> — {report.package_name} (
              <span>{report.subscription_status}</span>)
            </p>
            <p className="muted">
              OLT: {report.olt_code ?? '-'} ({report.olt_vendor ?? '-'}) | SN ONT:{' '}
              <code>{report.onu_serial ?? '-'}</code>
            </p>
          </div>

          <div className="card">
            <h2>Status &amp; Redaman Optik ONT</h2>
            {report.optical ? (
              <div>
                <p>
                  Status Link: <strong>{report.optical.oper_status}</strong> | Kesehatan:{' '}
                  <span className="badge">{report.optical.health}</span>
                </p>
                <p>
                  Rx Power: <strong>{report.optical.rx_power_dbm ?? '-'} dBm</strong> | Tx Power:{' '}
                  <strong>{report.optical.tx_power_dbm ?? '-'} dBm</strong>
                </p>
                <p className="muted">
                  Suhu: {report.optical.temperature_c ?? '-'} °C | Tegangan:{' '}
                  {report.optical.voltage_v ?? '-'} V
                </p>
              </div>
            ) : (
              <p className="muted">Belum ada telemetri optik dari OLT.</p>
            )}
          </div>

          <div className="card">
            <h2>Sesi PPPoE Terkini</h2>
            <p>
              Username: <code>{report.pppoe_session.username ?? '-'}</code> | Status:{' '}
              <strong>{report.pppoe_session.online ? 'ONLINE' : 'OFFLINE'}</strong>
            </p>
            <p>
              IP Pelanggan: <code>{report.pppoe_session.framed_ip ?? '-'}</code> | NAS:{' '}
              <code>{report.pppoe_session.nas_ip ?? '-'}</code>
            </p>
            <p>Uptime: {formatUptime(report.pppoe_session.uptime_seconds)}</p>
          </div>

          <div className="card">
            <h2>Grafik Trafik Real-Time (Mbps)</h2>
            {report.traffic_samples.length > 0 ? (
              <table className="data-table">
                <thead>
                  <tr>
                    <th>Waktu</th>
                    <th>Download (Rx Mbps)</th>
                    <th>Upload (Tx Mbps)</th>
                  </tr>
                </thead>
                <tbody>
                  {report.traffic_samples.map((s) => (
                    <tr key={s.id}>
                      <td>{s.sampled_at}</td>
                      <td>{s.rx_mbps} Mbps</td>
                      <td>{s.tx_mbps} Mbps</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            ) : (
              <p className="muted">Belum ada sampel trafik.</p>
            )}
          </div>

          <div className="card">
            <h2>Log Auto-Provisioning OLT</h2>
            {report.recent_provisioning_logs.length > 0 ? (
              <table className="data-table">
                <thead>
                  <tr>
                    <th>Vendor</th>
                    <th>PON/ONU</th>
                    <th>SN ONT</th>
                    <th>VLAN</th>
                    <th>Status</th>
                  </tr>
                </thead>
                <tbody>
                  {report.recent_provisioning_logs.map((log) => (
                    <tr key={log.id}>
                      <td>{log.vendor}</td>
                      <td>
                        0/{log.pon_slot}/{log.pon_port}:{log.onu_id}
                      </td>
                      <td>{log.onu_serial}</td>
                      <td>{log.vlan_id}</td>
                      <td>{log.status}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            ) : (
              <p className="muted">Belum ada log provisioning OLT.</p>
            )}
          </div>
        </div>
      )}
    </section>
  );
}
