import type React from 'react';
import { useCallback, useEffect, useState } from 'react';
import { useAuth } from '../auth/AuthContext';

interface ArReconciliationSummary {
  total_invoiced: string;
  total_approved_debits: string;
  total_approved_credits: string;
  total_payments_applied: string;
  operational_ar_balance: string;
  gl_ar_debit_total: string;
  gl_ar_credit_total: string;
  gl_ar_balance: string;
  discrepancy: string;
}

interface ArAgingRow {
  invoice_id: string;
  invoice_number: string;
  customer_code: string;
  customer_name: string;
  customer_segment: string;
  branch_code: string;
  due_date: string;
  days_overdue: number;
  bucket: string;
  outstanding_amount: string;
  currency: string;
}

interface ArAgingReport {
  as_of_date: string;
  bucket_0_30_total: string;
  bucket_31_60_total: string;
  bucket_61_90_total: string;
  bucket_over_90_total: string;
  grand_total_outstanding: string;
  rows: ArAgingRow[];
}

interface JournalRow {
  entry_number: string;
  entry_date: string;
  reference_type: string;
  account_code: string;
  account_name: string;
  debit: string;
  credit: string;
  currency: string;
  memo: string;
}

export function ArAgingPage(): React.ReactElement {
  const { client } = useAuth();
  const [recon, setRecon] = useState<ArReconciliationSummary | null>(null);
  const [aging, setAging] = useState<ArAgingReport | null>(null);
  const [journals, setJournals] = useState<JournalRow[]>([]);
  const [error, setError] = useState<string | null>(null);

  const loadReports = useCallback(async () => {
    try {
      const [reconRes, agingRes, journalRes] = await Promise.all([
        client.request<ArReconciliationSummary>('/api/v1/accounting/reconciliation'),
        client.request<ArAgingReport>('/api/v1/accounting/ar-aging'),
        client.request<JournalRow[]>('/api/v1/accounting/journals'),
      ]);
      setRecon(reconRes);
      setAging(agingRes);
      setJournals(Array.isArray(journalRes) ? journalRes : []);
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Gagal memuat laporan akuntansi');
    }
  }, [client]);

  useEffect(() => {
    void loadReports();
  }, [loadReports]);

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 16 }}>
      {error && <div className="error-banner">{error}</div>}

      <section className="card">
        <h2>Rekonsiliasi AR Subledger vs General Ledger</h2>
        {recon ? (
          <div className="grid-2">
            <div>
              <p>
                Total Tagihan: <strong>{recon.total_invoiced}</strong>
              </p>
              <p>
                Total Pembayaran Diterapkan: <strong>{recon.total_payments_applied}</strong>
              </p>
              <p>
                Operational AR Balance: <strong>{recon.operational_ar_balance}</strong>
              </p>
            </div>
            <div>
              <p>
                GL AR Balance: <strong>{recon.gl_ar_balance}</strong>
              </p>
              <p>
                <strong>Discrepancy: {recon.discrepancy}</strong>
              </p>
            </div>
          </div>
        ) : (
          <p>Memuat rekonsiliasi...</p>
        )}
      </section>

      <section className="card">
        <h3>Laporan AR Aging</h3>
        {aging && (
          <p>
            Per Tanggal: <strong>{aging.as_of_date}</strong> | 0-30 hari:{' '}
            <strong>{aging.bucket_0_30_total}</strong> | 31-60 hari:{' '}
            <strong>{aging.bucket_31_60_total}</strong> | 61-90 hari:{' '}
            <strong>{aging.bucket_61_90_total}</strong> | &gt;90 hari:{' '}
            <strong>{aging.bucket_over_90_total}</strong> | Grand Total:{' '}
            <strong>{aging.grand_total_outstanding}</strong>
          </p>
        )}
        <table className="data-table">
          <thead>
            <tr>
              <th>Invoice</th>
              <th>Pelanggan</th>
              <th>Cabang</th>
              <th>Jatuh Tempo</th>
              <th>Overdue (Hari)</th>
              <th>Bucket</th>
              <th>Sisa Piutang</th>
            </tr>
          </thead>
          <tbody>
            {(aging?.rows ?? []).map((row) => (
              <tr key={row.invoice_id}>
                <td>{row.invoice_number}</td>
                <td>{row.customer_name}</td>
                <td>{row.branch_code}</td>
                <td>{row.due_date}</td>
                <td>{row.days_overdue}</td>
                <td>{row.bucket}</td>
                <td>
                  {row.currency} {row.outstanding_amount}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </section>

      <section className="card">
        <h3>Jurnal Umum Terposting (General Ledger)</h3>
        <table className="data-table">
          <thead>
            <tr>
              <th>No. Jurnal</th>
              <th>Tanggal</th>
              <th>Referensi</th>
              <th>Akun</th>
              <th>Debit</th>
              <th>Kredit</th>
              <th>Keterangan</th>
            </tr>
          </thead>
          <tbody>
            {journals.map((je) => (
              <tr
                key={`${je.entry_number}-${je.entry_date}-${je.account_code}-${je.debit}-${je.credit}-${je.memo}`}
              >
                <td>{je.entry_number}</td>
                <td>{je.entry_date}</td>
                <td>{je.reference_type}</td>
                <td>
                  {je.account_code} - {je.account_name}
                </td>
                <td>{je.debit}</td>
                <td>{je.credit}</td>
                <td>{je.memo}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </section>
    </div>
  );
}
