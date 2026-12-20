import type React from 'react';
import type { PortalInvoice, PortalPaymentIntent } from './types';

interface PortalInvoicesSectionProps {
  invoices: PortalInvoice[];
  paymentChannel: string;
  paymentIntent: PortalPaymentIntent | null;
  onPaymentChannelChange: (channel: string) => void;
  onDownloadPdf: (invoice: PortalInvoice) => void;
  onPayInvoice: (invoiceId: string) => void;
}

export function PortalInvoicesSection({
  invoices,
  paymentChannel,
  paymentIntent,
  onPaymentChannelChange,
  onDownloadPdf,
  onPayInvoice,
}: PortalInvoicesSectionProps): React.ReactElement {
  return (
    <div className="card">
      <h2>Riwayat Tagihan &amp; Pembayaran VA/QRIS</h2>
      <label>
        Metode Pembayaran
        <select
          aria-label="Metode Pembayaran"
          value={paymentChannel}
          onChange={(e) => onPaymentChannelChange(e.target.value)}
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
                <button type="button" className="btn-secondary" onClick={() => onDownloadPdf(inv)}>
                  Unduh PDF
                </button>{' '}
                {inv.status !== 'paid' && inv.status !== 'void' && (
                  <button
                    type="button"
                    className="btn-primary"
                    onClick={() => onPayInvoice(inv.id)}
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
  );
}
