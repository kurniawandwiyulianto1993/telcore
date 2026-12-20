import type React from 'react';
import { useCallback, useEffect, useState } from 'react';
import { ApiError } from '../api/client';
import { useAuth } from '../auth/AuthContext';
import { PortalInvoicesSection } from '../features/customer-portal/PortalInvoicesSection';
import { PortalTicketsSection } from '../features/customer-portal/PortalTicketsSection';
import { PortalUpgradeSection } from '../features/customer-portal/PortalUpgradeSection';
import {
  createPortalPaymentIntent,
  createPortalTicket,
  downloadPortalInvoicePdf,
  fetchPortalSnapshot,
  requestPortalUpgrade,
} from '../features/customer-portal/api';
import type {
  PortalInvoice,
  PortalOverview,
  PortalPaymentIntent,
  PortalTab,
  PortalTicket,
  PortalUpgradeOption,
} from '../features/customer-portal/types';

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
      const snap = await fetchPortalSnapshot(client);
      setOverview(snap.overview);
      setInvoices(snap.invoices);
      setTickets(snap.tickets);
      setUpgradeOptions(snap.upgradeOptions);
      if (snap.firstSubscriptionId) {
        setSelectedSubId((prev) => prev || snap.firstSubscriptionId);
      }
    } catch (err) {
      setErrorMessage(
        err instanceof ApiError ? err.message : 'Gagal memuat data portal pelanggan.',
      );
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
      const intent = await createPortalPaymentIntent(client, invoiceId, paymentChannel);
      setPaymentIntent(intent);
      setStatusMessage(`Instruksi pembayaran ${intent.channel.toUpperCase()} siap digunakan.`);
    } catch (err) {
      setErrorMessage(err instanceof Error ? err.message : 'Gagal membuat pembayaran.');
    }
  };

  const handleDownloadPdf = async (invoice: PortalInvoice) => {
    setErrorMessage('');
    try {
      const blob = await downloadPortalInvoicePdf(client, invoice.id);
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
      const created = await createPortalTicket(client, {
        category: ticketCategory,
        subject: ticketSubject,
        description: ticketDescription,
        subscription_id: selectedSubId || undefined,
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
      await requestPortalUpgrade(client, selectedSubId, targetPackageId, upgradeReason);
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
        {(
          [
            ['connection', 'Status Koneksi'],
            ['invoices', 'Tagihan & Bayar VA/QRIS'],
            ['tickets', 'Tiket Gangguan'],
            ['upgrade', 'Upgrade Paket'],
          ] as const
        ).map(([tab, label]) => (
          <button
            key={tab}
            type="button"
            role="tab"
            aria-selected={activeTab === tab}
            className={activeTab === tab ? 'btn-primary' : 'btn-secondary'}
            onClick={() => setActiveTab(tab)}
          >
            {label}
          </button>
        ))}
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
        <PortalInvoicesSection
          invoices={invoices}
          paymentChannel={paymentChannel}
          paymentIntent={paymentIntent}
          onPaymentChannelChange={setPaymentChannel}
          onDownloadPdf={(inv) => void handleDownloadPdf(inv)}
          onPayInvoice={(id) => void handlePayInvoice(id)}
        />
      )}

      {activeTab === 'tickets' && (
        <PortalTicketsSection
          tickets={tickets}
          ticketCategory={ticketCategory}
          ticketSubject={ticketSubject}
          ticketDescription={ticketDescription}
          onCategoryChange={setTicketCategory}
          onSubjectChange={setTicketSubject}
          onDescriptionChange={setTicketDescription}
          onSubmit={(e) => void handleCreateTicket(e)}
        />
      )}

      {activeTab === 'upgrade' && (
        <PortalUpgradeSection
          upgradeOptions={upgradeOptions}
          upgradeReason={upgradeReason}
          onReasonChange={setUpgradeReason}
          onRequestUpgrade={(pkgId) => void handleRequestUpgrade(pkgId)}
        />
      )}
    </section>
  );
}
