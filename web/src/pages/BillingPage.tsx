import type React from 'react';
import { useCallback, useEffect, useState } from 'react';
import type { components } from '../api/schema';
import { useAuth } from '../auth/AuthContext';

export type InvoiceRecord = components['schemas']['InvoiceRecordSchema'];
type BillingRunResult = components['schemas']['BillingRunResultSchema'];

export function BillingPage(): React.ReactElement {
  const { client, hasPermission } = useAuth();
  const [invoices, setInvoices] = useState<InvoiceRecord[]>([]);
  const [runDate, setRunDate] = useState('2026-03-01');
  const [message, setMessage] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const canRunBilling = hasPermission('billing:run');

  const loadInvoices = useCallback(async () => {
    try {
      const data = await client.request<InvoiceRecord[]>('/api/v1/invoices');
      setInvoices(Array.isArray(data) ? data : []);
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Gagal memuat daftar invoice');
    }
  }, [client]);

  useEffect(() => {
    void loadInvoices();
  }, [loadInvoices]);

  const onRunBilling = async (e: React.FormEvent) => {
    e.preventDefault();
    setError(null);
    setMessage(null);
    try {
      const result = await client.request<BillingRunResult>('/api/v1/billing/runs', {
        method: 'POST',
        body: JSON.stringify({ run_date: runDate, due_days: 14 }),
      });
      setMessage(
        `Billing run selesai: ${result.created_count} invoice diterbitkan (${result.skipped_duplicate_count} duplikat dilewati).`,
      );
      await loadInvoices();
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Gagal menjalankan billing run');
    }
  };

  return (
    <section className="card">
      <h2>Daftar Invoice &amp; Billing Run</h2>
      {message && <div className="status-banner">{message}</div>}
      {error && <div className="error-banner">{error}</div>}

      {canRunBilling && (
        <form className="form-grid" onSubmit={onRunBilling} style={{ marginBottom: 16 }}>
          <div className="field">
            <label htmlFor="billing-run-date">Tanggal Billing Run</label>
            <input
              id="billing-run-date"
              type="date"
              value={runDate}
              onChange={(e) => setRunDate(e.target.value)}
              required
            />
          </div>
          <button type="submit" className="btn-primary">
            Jalankan Billing Run
          </button>
        </form>
      )}

      <table className="data-table">
        <thead>
          <tr>
            <th>Nomor Invoice</th>
            <th>Tanggal Terbit</th>
            <th>Jatuh Tempo</th>
            <th>Total</th>
            <th>Terbayar</th>
            <th>Status</th>
          </tr>
        </thead>
        <tbody>
          {invoices.map((inv) => (
            <tr key={inv.id}>
              <td>{inv.invoice_number}</td>
              <td>{inv.issue_date}</td>
              <td>{inv.due_date}</td>
              <td>
                {inv.currency} {inv.total_amount}
              </td>
              <td>
                {inv.currency} {inv.paid_amount}
              </td>
              <td>{inv.status}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </section>
  );
}
