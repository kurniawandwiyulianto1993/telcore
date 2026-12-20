import React, { useCallback, useEffect, useState } from 'react';
import { useAuth } from '../auth/AuthContext';
import { ApiError } from '../api/client';

interface PortalCustomerProfile {
  id: string;
  customer_code: string;
  customer_type: string;
  full_name: string;
  company_name?: string | null;
  phone: string;
  email?: string | null;
  billing_address: string;
}

interface PortalSubscriptionStatus {
  id: string;
  subscription_code: string;
  status: string;
  connection_state: string;
  package_id: string;
  package_code: string;
  package_name: string;
  download_mbps: number;
  upload_mbps: number;
  mrc_amount: string;
  site_label: string;
  installation_address: string;
  odp_code?: string | null;
  odp_port?: number | null;
  latest_rx_dbm?: string | null;
  optical_health?: string | null;
}

interface PortalOverview {
  customer: PortalCustomerProfile;
  subscriptions: PortalSubscriptionStatus[];
  unpaid_invoice_count: number;
  total_outstanding_amount: string;
  open_ticket_count: number;
}

interface PortalInvoice {
  id: string;
  invoice_number: string;
  subscription_code: string;
  period_start: string;
  period_end: string;
  due_date: string;
  total_amount: string;
  status: string;
}

interface PortalPaymentIntent {
  id: string;
  invoice_id: string;
  invoice_number: string;
  channel: string;
  payment_code: string;
  qris_payload?: string | null;
  amount_due: string;
  instructions: string;
  expires_at: string;
}

interface PortalTicket {
  id: string;
  ticket_number: string;
  category: string;
  subject: string;
  description: string;
  status: string;
  priority: string;
  created_at: string;
}

interface PortalUpgradeOption {
  id: string;
  code: string;
  name: string;
  download_mbps: number;
  upload_mbps: number;
  mrc_amount: string;
  sla_tier: string;
  price_delta: string;
}

type PortalTab = 'connection' | 'invoices' | 'tickets' | 'upgrade';

export function CustomerPortalPwaPage(): React.ReactElement {
  const { client } = useAuth();
  const [activeTab, setActiveTab] = useState<PortalTab>('connection');
  const [overview, setOverview] = useState<PortalOverview | null>(null);
  const [invoices, setInvoices] = useState<PortalInvoice[]>([]);
  const [tickets, setTickets] = useState<PortalTicket[]>([]);
  const [upgradeOptions, setUpgradeOptions] = useState<PortalUpgradeOption[]>([]);
  const [selectedSubId, setSelectedSubId] = useState<string>('');
  const [paymentChannel, setPaymentChannel] = useState<string>('qris');
  const [paymentIntent, setPaymentIntent] = useState<PortalPaymentIntent | null>(null);
  const [ticketCategory, setTicketCategory] = useState<string>('connectivity_down');
  const [ticketSubject, setTicketSubject] = useState<string>('');
  const [ticketDescription, setTicketDescription] = useState<string>('');
  const [upgradeReason, setUpgradeReason] = useState<string>('');
  const [statusMessage, setStatusMessage] = useState<string>('');
  const [errorMessage, setErrorMessage] = useState<string>('');
  const [loading, setLoading] = useState<boolean>(true);

  const loadPortalData = useCallback(async () => {
    setLoading(true);
    setErrorMessage('');
    try {
      const [ov, invRes, tktRes] = await Promise.all([
        client.request<PortalOverview>('/api/v1/portal/overview'),
        client.request<{ items: PortalInvoice[] }>('/api/v1/portal/invoices'),
        client.request<{ items: PortalTicket[] }>('/api/v1/portal/tickets'),
      ]);
      setOverview(ov);
      setInvoices(invRes.items);
      setTickets(tktRes.items);
      if (ov.subscriptions.length > 0) {
        const firstSubId = ov.subscriptions[0].id;
        setSelectedSubId((prev) => prev || firstSubId);
        const upgRes = await client.request<{ items: PortalUpgradeOption[] }>(
          `/api/v1/portal/subscriptions/${firstSubId}/upgrade-options`,
        );
        setUpgradeOptions(upgRes.items);
      }
    } catch (err) {
      if (err instanceof ApiError) {
        setErrorMessage(err.message);
      } else {
        setErrorMessage('Gagal memuat data portal pelanggan.');
      }
    } finally {
      setLoading(false);
    }
  }, [client]);

  useEffect(() => {
    void loadPortalData();
  }, [loadPortalData]);

  const handlePayInvoice = async (invoiceId: string) => {
    setErrorMessage('');
    setStatusMessage('');
    try {
      const intent = await client.request<PortalPaymentIntent>(
        `/api/v1/portal/invoices/${invoiceId}/pay`,
        {
          method: 'POST',
          body: JSON.stringify({ channel: paymentChannel }),
        },
      );
      setPaymentIntent(intent);
      setStatusMessage(`Instruksi pembayaran ${intent.channel.toUpperCase()} siap digunakan.`);
    } catch (err) {
      setErrorMessage(err instanceof Error ? err.message : 'Gagal membuat pembayaran.');
    }
  };

  const handleDownloadPdf = async (invoice: PortalInvoice) => {
    setErrorMessage('');
    try {
      const blob = await client.downloadBlob(`/api/v1/portal/invoices/${invoice.id}/pdf`);
      const url = URL.createObjectURL(blob);
      const a = document.createElement('a');
      a.href = url;
      a.download = `${invoice.invoice_number}.pdf`;
      a.click();
      URL.revokeObjectURL(url);
      setStatusMessage(`PDF ${invoice.invoice_number} berhasil diunduh.`);
    } catch (err) {
      setErrorMessage(err instanceof Error ? err.message : 'Gagal mengunduh PDF tagihan.');
    }
  };

  const handleCreateTicket = async (e: React.FormEvent) => {
    e.preventDefault();
    setErrorMessage('');
    setStatusMessage('');
    try {
      const created = await client.request<PortalTicket>('/api/v1/portal/tickets', {
        method: 'POST',
        body: JSON.stringify({
          category: ticketCategory,
          subject: ticketSubject,
          description: ticketDescription,
          subscription_id: selectedSubId || undefined,
        }),
      });
      setTickets((prev) => [created, ...prev]);
      setTicketSubject('');
      setTicketDescription('');
      setStatusMessage(`Tiket ${created.ticket_number} berhasil dibuat.`);
    } catch (err) {
      setErrorMessage(err instanceof Error ? err.message : 'Gagal membuat tiket gangguan.');
    }
  };

  const handleRequestUpgrade = async (targetPackageId: string) => {
    if (!selectedSubId) return;
    setErrorMessage('');
    setStatusMessage('');
    try {
      await client.request(`/api/v1/portal/subscriptions/${selectedSubId}/upgrade`, {
        method: 'POST',
        body: JSON.stringify({
          target_package_id: targetPackageId,
          effective_mode: 'next_cycle',
          reason: upgradeReason || 'Pengajuan upgrade mandiri melalui Portal Pelanggan',
        }),
      });
      setUpgradeReason('');
      setStatusMessage('Pengajuan upgrade paket berhasil dikirim.');
    } catch (err) {
      setErrorMessage(err instanceof Error ? err.message : 'Gagal mengajukan upgrade paket.');
    }
  };

  if (loading) {
    return <div className="card">Memuat Portal Self-Service Pelanggan...</div>;
  }

  return (
    <section className="portal-pwa">
      <div className="page-header">
        <div>
          <h1>Portal Self-Service Pelanggan</h1>
          <p className="muted">
            {overview
              ? `${overview.customer.full_name} (${overview.customer.customer_code})`
              : 'Layanan Mandiri Pelanggan'}
          </p>
        </div>
      </div>

      {errorMessage && (
        <div role="alert" className="alert-error">
          {errorMessage}
        </div>
      )}
      {statusMessage && (
        <div role="status" className="alert-success">
          {statusMessage}
        </div>
      )}

      {overview && (
        <div className="kpi-grid">
          <div className="card">
            <span className="muted">Layanan Aktif</span>
            <strong>{overview.subscriptions.length}</strong>
          </div>
          <div className="card">
            <span className="muted">Tagihan Belum Lunas</span>
            <strong>{overview.unpaid_invoice_count}</strong>
          </div>
          <div className="card">
            <span className="muted">Total Tagihan Berjalan</span>
            <strong>Rp {overview.total_outstanding_amount}</strong>
          </div>
          <div className="card">
            <span className="muted">Tiket Terbuka</span>
            <strong>{overview.open_ticket_count}</strong>
          </div>
        </div>
      )}

      <div className="tab-bar" role="tablist" aria-label="Menu Portal Pelanggan">
        <button
          type="button"
          role="tab"
          aria-selected={activeTab === 'connection'}
          className={activeTab === 'connection' ? 'btn-primary' : 'btn-secondary'}
          onClick={() => setActiveTab('connection')}
        >
          Status Koneksi
        </button>
        <button
          type="button"
          role="tab"
          aria-selected={activeTab === 'invoices'}
          className={activeTab === 'invoices' ? 'btn-primary' : 'btn-secondary'}
          onClick={() => setActiveTab('invoices')}
        >
          Tagihan &amp; Bayar VA/QRIS
        </button>
        <button
          type="button"
          role="tab"
          aria-selected={activeTab === 'tickets'}
          className={activeTab === 'tickets' ? 'btn-primary' : 'btn-secondary'}
          onClick={() => setActiveTab('tickets')}
        >
          Tiket Gangguan
        </button>
        <button
          type="button"
          role="tab"
          aria-selected={activeTab === 'upgrade'}
          className={activeTab === 'upgrade' ? 'btn-primary' : 'btn-secondary'}
          onClick={() => setActiveTab('upgrade')}
        >
          Upgrade Paket
        </button>
      </div>

      {activeTab === 'connection' && overview && (
        <div className="card">
          <h2>Status Koneksi Layanan</h2>
          {overview.subscriptions.map((sub) => (
            <div key={sub.id} className="subscription-card">
              <strong>
                {sub.subscription_code} — {sub.package_name} ({sub.download_mbps}/{sub.upload_mbps}{' '}
                Mbps)
              </strong>
              <p>
                Status Koneksi: <span className="badge">{sub.connection_state}</span> | Status
                Langganan: {sub.status}
              </p>
              <p className="muted">
                Lokasi: {sub.site_label} — {sub.installation_address}
                {sub.odp_code ? ` | ODP: ${sub.odp_code} Port ${sub.odp_port ?? '-'}` : ''}
                {sub.latest_rx_dbm ? ` | Rx Optical: ${sub.latest_rx_dbm} dBm` : ''}
              </p>
            </div>
          ))}
        </div>
      )}

      {activeTab === 'invoices' && (
        <div className="card">
          <h2>Riwayat Tagihan &amp; Pembayaran VA/QRIS</h2>
          <label>
            Metode Pembayaran
            <select
              aria-label="Metode Pembayaran"
              value={paymentChannel}
              onChange={(e) => setPaymentChannel(e.target.value)}
            >
              <option value="qris">QRIS</option>
              <option value="va_bca">Virtual Account BCA</option>
              <option value="va_mandiri">Virtual Account Mandiri</option>
              <option value="va_bni">Virtual Account BNI</option>
              <option value="va_bri">Virtual Account BRI</option>
            </select>
          </label>

          <table>
            <thead>
              <tr>
                <th>No. Tagihan</th>
                <th>Periode</th>
                <th>Jatuh Tempo</th>
                <th>Total</th>
                <th>Status</th>
                <th>Aksi</th>
              </tr>
            </thead>
            <tbody>
              {invoices.map((inv) => (
                <tr key={inv.id}>
                  <td>{inv.invoice_number}</td>
                  <td>
                    {inv.period_start} s/d {inv.period_end}
                  </td>
                  <td>{inv.due_date}</td>
                  <td>Rp {inv.total_amount}</td>
                  <td>{inv.status}</td>
                  <td>
                    <button
                      type="button"
                      className="btn-secondary"
                      onClick={() => void handleDownloadPdf(inv)}
                    >
                      Unduh PDF
                    </button>{' '}
                    {inv.status !== 'paid' && inv.status !== 'void' && (
                      <button
                        type="button"
                        className="btn-primary"
                        onClick={() => void handlePayInvoice(inv.id)}
                      >
                        Bayar {paymentChannel.toUpperCase()}
                      </button>
                    )}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>

          {paymentIntent && (
            <div className="card" data-testid="payment-instruction-card">
              <h3>Instruksi Pembayaran ({paymentIntent.channel.toUpperCase()})</h3>
              <p>
                Kode Bayar: <strong>{paymentIntent.payment_code}</strong>
              </p>
              <p>{paymentIntent.instructions}</p>
              {paymentIntent.qris_payload && (
                <p className="muted">QRIS Payload: {paymentIntent.qris_payload}</p>
              )}
            </div>
          )}
        </div>
      )}

      {activeTab === 'tickets' && (
        <div className="card">
          <h2>Buka &amp; Lacak Tiket Gangguan</h2>
          <form onSubmit={(e) => void handleCreateTicket(e)}>
            <label>
              Kategori Gangguan
              <select
                aria-label="Kategori Gangguan"
                value={ticketCategory}
                onChange={(e) => setTicketCategory(e.target.value)}
              >
                <option value="connectivity_down">Internet Mati / LOS</option>
                <option value="slow_speed">Koneksi Lambat</option>
                <option value="billing_question">Pertanyaan Tagihan</option>
                <option value="other">Lainnya</option>
              </select>
            </label>
            <label>
              Judul Gangguan
              <input
                aria-label="Judul Gangguan"
                type="text"
                required
                value={ticketSubject}
                onChange={(e) => setTicketSubject(e.target.value)}
                placeholder="Contoh: Modem LOS berkedip merah"
              />
            </label>
            <label>
              Deskripsi Gangguan
              <textarea
                aria-label="Deskripsi Gangguan"
                required
                value={ticketDescription}
                onChange={(e) => setTicketDescription(e.target.value)}
                placeholder="Jelaskan kendala koneksi yang dialami"
              />
            </label>
            <button type="submit" className="btn-primary">
              Kirim Tiket Gangguan
            </button>
          </form>

          <h3>Daftar Tiket Saya</h3>
          <ul>
            {tickets.map((t) => (
              <li key={t.id}>
                <strong>{t.ticket_number}</strong> — {t.subject} ({t.status} / {t.priority})
              </li>
            ))}
          </ul>
        </div>
      )}

      {activeTab === 'upgrade' && (
        <div className="card">
          <h2>Ajukan Upgrade Paket Mandiri</h2>
          <label>
            Catatan Upgrade (Opsional)
            <input
              aria-label="Catatan Upgrade"
              type="text"
              value={upgradeReason}
              onChange={(e) => setUpgradeReason(e.target.value)}
              placeholder="Contoh: Kebutuhan WFH dan streaming 4K"
            />
          </label>
          {upgradeOptions.length === 0 ? (
            <p className="muted">Anda sudah berada pada paket tertinggi yang tersedia.</p>
          ) : (
            <ul>
              {upgradeOptions.map((pkg) => (
                <li key={pkg.id}>
                  <strong>{pkg.name}</strong> ({pkg.download_mbps}/{pkg.upload_mbps} Mbps) — Rp{' '}
                  {pkg.mrc_amount}/bulan (+Rp {pkg.price_delta}){' '}
                  <button
                    type="button"
                    className="btn-primary"
                    onClick={() => void handleRequestUpgrade(pkg.id)}
                  >
                    Ajukan Upgrade
                  </button>
                </li>
              ))}
            </ul>
          )}
        </div>
      )}
    </section>
  );
}
