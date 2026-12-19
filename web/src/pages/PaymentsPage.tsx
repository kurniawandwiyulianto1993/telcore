import React, { useCallback, useEffect, useState } from 'react';
import { useAuth } from '../auth/AuthContext';
import type { InvoiceRecord } from './BillingPage';

interface ManualPaymentRecord {
  id: string;
  invoice_id?: string;
  amount: string;
  bank_name?: string;
  proof_storage_key?: string;
  status: string;
}

interface VerifyPaymentResponse {
  invoice_status: string;
  invoice_paid_amount: string;
  deposit_balance_after: string;
  duplicate: boolean;
}

export function PaymentsPage(): React.ReactElement {
  const { client, hasPermission } = useAuth();
  const [invoices, setInvoices] = useState<InvoiceRecord[]>([]);
  const [selectedInvoiceId, setSelectedInvoiceId] = useState('');
  const [amount, setAmount] = useState('');
  const [bankName, setBankName] = useState('');
  const [proofKey, setProofKey] = useState('');
  const [payments, setPayments] = useState<ManualPaymentRecord[]>([]);

  const [adjType, setAdjType] = useState('credit_note');
  const [adjAmount, setAdjAmount] = useState('');
  const [adjReason, setAdjReason] = useState('');

  const [message, setMessage] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const canWritePayment = hasPermission('payment:write');
  const canVerifyPayment = hasPermission('payment:verify');
  const canWriteAdjustment = hasPermission('adjustment:write');

  const loadInvoices = useCallback(async () => {
    try {
      const data = await client.request<InvoiceRecord[]>('/api/v1/invoices');
      const list = Array.isArray(data) ? data : [];
      setInvoices(list);
      if (list.length > 0 && !selectedInvoiceId) {
        setSelectedInvoiceId(list[0].id);
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Gagal memuat daftar invoice');
    }
  }, [client, selectedInvoiceId]);

  useEffect(() => {
    void loadInvoices();
  }, [loadInvoices]);

  const onSubmitManualPayment = async (e: React.FormEvent) => {
    e.preventDefault();
    setError(null);
    setMessage(null);
    const targetInvoiceId = selectedInvoiceId || invoices[0]?.id;
    if (!targetInvoiceId) {
      setError('Pilih invoice terlebih dahulu');
      return;
    }
    try {
      const created = await client.request<ManualPaymentRecord>(
        `/api/v1/invoices/${targetInvoiceId}/manual-payments`,
        {
          method: 'POST',
          body: JSON.stringify({
            amount,
            bank_name: bankName,
            proof_storage_key: proofKey,
          }),
        },
      );
      setPayments((prev) => [...prev, { ...created, invoice_id: targetInvoiceId }]);
      setAmount('');
      setBankName('');
      setProofKey('');
      setMessage(`Pembayaran manual tercatat (${created.status})`);
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Gagal menyimpan pembayaran manual');
    }
  };

  const onVerifyPayment = async (paymentId: string) => {
    setError(null);
    setMessage(null);
    try {
      const result = await client.request<VerifyPaymentResponse>(
        `/api/v1/payments/${paymentId}/verify`,
        {
          method: 'POST',
          body: JSON.stringify({ decision: 'approve' }),
        },
      );
      setPayments((prev) =>
        prev.map((p) => (p.id === paymentId ? { ...p, status: 'verified' } : p)),
      );
      setMessage(
        `Pembayaran terverifikasi — status invoice: ${result.invoice_status}, terbayar: ${result.invoice_paid_amount}`,
      );
      await loadInvoices();
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Gagal memverifikasi pembayaran');
    }
  };

  const onCreateAdjustment = async (e: React.FormEvent) => {
    e.preventDefault();
    setError(null);
    setMessage(null);
    const targetInvoiceId = selectedInvoiceId || invoices[0]?.id;
    if (!targetInvoiceId) {
      setError('Pilih invoice terlebih dahulu');
      return;
    }
    try {
      await client.request(`/api/v1/invoices/${targetInvoiceId}/adjustments`, {
        method: 'POST',
        body: JSON.stringify({
          adjustment_type: adjType,
          amount: adjAmount,
          reason: adjReason,
        }),
      });
      setAdjAmount('');
      setAdjReason('');
      setMessage('Pengajuan Credit/Debit Note berhasil dibuat');
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Gagal membuat adjustment');
    }
  };

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 16 }}>
      {message && <div className="status-banner">{message}</div>}
      {error && <div className="error-banner">{error}</div>}

      {canWritePayment && (
        <section className="card">
          <h2>Catat Pembayaran Manual</h2>
          <form className="form-grid" onSubmit={onSubmitManualPayment}>
            <div className="field">
              <label htmlFor="pay-invoice">Invoice</label>
              <select
                id="pay-invoice"
                value={selectedInvoiceId}
                onChange={(e) => setSelectedInvoiceId(e.target.value)}
              >
                {invoices.map((inv) => (
                  <option key={inv.id} value={inv.id}>
                    {inv.invoice_number} ({inv.status})
                  </option>
                ))}
              </select>
            </div>
            <div className="field">
              <label htmlFor="pay-amount">Nominal Pembayaran</label>
              <input
                id="pay-amount"
                value={amount}
                onChange={(e) => setAmount(e.target.value)}
                required
              />
            </div>
            <div className="field">
              <label htmlFor="pay-bank">Nama Bank</label>
              <input
                id="pay-bank"
                value={bankName}
                onChange={(e) => setBankName(e.target.value)}
                required
              />
            </div>
            <div className="field">
              <label htmlFor="pay-proof">Key Bukti Transfer</label>
              <input
                id="pay-proof"
                value={proofKey}
                onChange={(e) => setProofKey(e.target.value)}
                required
              />
            </div>
            <button type="submit" className="btn-primary">
              Simpan Pembayaran Manual
            </button>
          </form>
        </section>
      )}

      <section className="card">
        <h3>Antrean Verifikasi Pembayaran</h3>
        <table className="data-table">
          <thead>
            <tr>
              <th>ID Pembayaran</th>
              <th>Nominal</th>
              <th>Bank</th>
              <th>Status</th>
              {canVerifyPayment && <th>Aksi</th>}
            </tr>
          </thead>
          <tbody>
            {payments.map((p) => (
              <tr key={p.id}>
                <td>{p.id}</td>
                <td>{p.amount}</td>
                <td>{p.bank_name ?? '-'}</td>
                <td>{p.status}</td>
                {canVerifyPayment && (
                  <td>
                    {p.status === 'pending_verification' && (
                      <button
                        type="button"
                        className="btn-primary"
                        onClick={() => void onVerifyPayment(p.id)}
                      >
                        Verifikasi Pembayaran
                      </button>
                    )}
                  </td>
                )}
              </tr>
            ))}
          </tbody>
        </table>
      </section>

      {canWriteAdjustment && (
        <section className="card">
          <h3>Pengajuan Credit Note / Debit Note</h3>
          <form className="form-grid" onSubmit={onCreateAdjustment}>
            <div className="field">
              <label htmlFor="adj-type">Tipe Nota</label>
              <select
                id="adj-type"
                value={adjType}
                onChange={(e) => setAdjType(e.target.value)}
              >
                <option value="credit_note">Credit Note</option>
                <option value="debit_note">Debit Note</option>
              </select>
            </div>
            <div className="field">
              <label htmlFor="adj-amount">Nominal Nota</label>
              <input
                id="adj-amount"
                value={adjAmount}
                onChange={(e) => setAdjAmount(e.target.value)}
                required
              />
            </div>
            <div className="field">
              <label htmlFor="adj-reason">Alasan</label>
              <input
                id="adj-reason"
                value={adjReason}
                onChange={(e) => setAdjReason(e.target.value)}
                required
              />
            </div>
            <button type="submit" className="btn-primary">
              Buat Nota Adjustment
            </button>
          </form>
        </section>
      )}

      <section className="card">
        <h3>Ringkasan Status Invoice</h3>
        <table className="data-table">
          <thead>
            <tr>
              <th>Nomor Invoice</th>
              <th>Total</th>
              <th>Terbayar</th>
              <th>Status</th>
            </tr>
          </thead>
          <tbody>
            {invoices.map((inv) => (
              <tr key={inv.id}>
                <td>{inv.invoice_number}</td>
                <td>{inv.total_amount}</td>
                <td>{inv.paid_amount}</td>
                <td>{inv.status}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </section>
    </div>
  );
}
