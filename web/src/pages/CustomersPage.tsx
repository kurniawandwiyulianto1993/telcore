import React, { useCallback, useEffect, useState } from 'react';
import { useAuth } from '../auth/AuthContext';

interface BranchRecord {
  id: string;
  code: string;
  name: string;
}

interface CustomerRecord {
  id: string;
  customer_code: string;
  customer_type: string;
  full_name: string;
  email: string;
  phone: string;
  billing_address: string;
}

interface PackageRecord {
  id: string;
  code: string;
  name: string;
  mrc_amount: string;
}

export function CustomersPage(): React.ReactElement {
  const { client, hasPermission } = useAuth();
  const [branches, setBranches] = useState<BranchRecord[]>([]);
  const [customers, setCustomers] = useState<CustomerRecord[]>([]);
  const [packages, setPackages] = useState<PackageRecord[]>([]);

  const [branchId, setBranchId] = useState('');
  const [customerCode, setCustomerCode] = useState('');
  const [customerType, setCustomerType] = useState('corporate');
  const [fullName, setFullName] = useState('');
  const [email, setEmail] = useState('');
  const [phone, setPhone] = useState('');
  const [billingAddress, setBillingAddress] = useState('');

  const [selectedCustomerId, setSelectedCustomerId] = useState('');
  const [selectedPackageId, setSelectedPackageId] = useState('');
  const [billingModel, setBillingModel] = useState('postpaid');
  const [billingCycleType, setBillingCycleType] = useState('calendar');
  const [activationDate, setActivationDate] = useState('2026-03-01');

  const [message, setMessage] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const canWriteCustomer = hasPermission('customer:write');
  const canWriteSub = hasPermission('subscription:write');

  const loadData = useCallback(async () => {
    try {
      const [brList, custList, pkgList] = await Promise.all([
        client.request<BranchRecord[]>('/api/v1/branches'),
        client.request<CustomerRecord[]>('/api/v1/customers'),
        client.request<PackageRecord[]>('/api/v1/packages'),
      ]);
      const safeBranches = Array.isArray(brList) ? brList : [];
      const safeCustomers = Array.isArray(custList) ? custList : [];
      const safePackages = Array.isArray(pkgList) ? pkgList : [];
      setBranches(safeBranches);
      setCustomers(safeCustomers);
      setPackages(safePackages);

      if (safeBranches.length > 0 && !branchId) {
        setBranchId(safeBranches[0].id);
      }
      if (safeCustomers.length > 0 && !selectedCustomerId) {
        setSelectedCustomerId(safeCustomers[0].id);
      }
      if (safePackages.length > 0 && !selectedPackageId) {
        setSelectedPackageId(safePackages[0].id);
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Gagal memuat data pelanggan');
    }
  }, [client, branchId, selectedCustomerId, selectedPackageId]);

  useEffect(() => {
    void loadData();
  }, [loadData]);

  const onCreateCustomer = async (e: React.FormEvent) => {
    e.preventDefault();
    setError(null);
    setMessage(null);
    try {
      const created = await client.request<CustomerRecord>('/api/v1/customers', {
        method: 'POST',
        body: JSON.stringify({
          branch_id: branchId || branches[0]?.id,
          customer_code: customerCode,
          customer_type: customerType,
          full_name: fullName,
          email,
          phone,
          billing_address: billingAddress,
        }),
      });
      setCustomers((prev) => [...prev, created]);
      setSelectedCustomerId(created.id);
      setCustomerCode('');
      setFullName('');
      setEmail('');
      setPhone('');
      setBillingAddress('');
      setMessage(`Pelanggan ${created.full_name} berhasil dibuat`);
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Gagal menambahkan pelanggan');
    }
  };

  const onActivateSubscription = async (e: React.FormEvent) => {
    e.preventDefault();
    setError(null);
    setMessage(null);
    const targetCustomerId = selectedCustomerId || customers[0]?.id;
    const targetPackageId = selectedPackageId || packages[0]?.id;
    const targetBranchId = branchId || branches[0]?.id;
    if (!targetCustomerId || !targetPackageId) {
      setError('Pilih pelanggan dan paket terlebih dahulu');
      return;
    }
    try {
      await client.request('/api/v1/subscriptions', {
        method: 'POST',
        body: JSON.stringify({
          branch_id: targetBranchId,
          customer_id: targetCustomerId,
          package_id: targetPackageId,
          billing_model: billingModel,
          billing_cycle_type: billingCycleType,
          activation_date: activationDate,
        }),
      });
      setMessage('Langganan berhasil diaktifkan');
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Gagal mengaktifkan langganan');
    }
  };

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 16 }}>
      {message && <div className="status-banner">{message}</div>}
      {error && <div className="error-banner">{error}</div>}

      {canWriteCustomer && (
        <section className="card">
          <h2>Tambah Pelanggan Baru</h2>
          <form className="form-grid" onSubmit={onCreateCustomer}>
            <div className="field">
              <label htmlFor="cust-branch">Cabang</label>
              <select
                id="cust-branch"
                value={branchId}
                onChange={(e) => setBranchId(e.target.value)}
              >
                {branches.map((b) => (
                  <option key={b.id} value={b.id}>
                    {b.code} - {b.name}
                  </option>
                ))}
              </select>
            </div>
            <div className="field">
              <label htmlFor="cust-code">Kode Pelanggan</label>
              <input
                id="cust-code"
                value={customerCode}
                onChange={(e) => setCustomerCode(e.target.value)}
                required
              />
            </div>
            <div className="field">
              <label htmlFor="cust-type">Segmen</label>
              <select
                id="cust-type"
                value={customerType}
                onChange={(e) => setCustomerType(e.target.value)}
              >
                <option value="corporate">Corporate</option>
                <option value="retail">Retail</option>
              </select>
            </div>
            <div className="field">
              <label htmlFor="cust-name">Nama Lengkap</label>
              <input
                id="cust-name"
                value={fullName}
                onChange={(e) => setFullName(e.target.value)}
                required
              />
            </div>
            <div className="field">
              <label htmlFor="cust-email">Email</label>
              <input
                id="cust-email"
                type="email"
                value={email}
                onChange={(e) => setEmail(e.target.value)}
                required
              />
            </div>
            <div className="field">
              <label htmlFor="cust-phone">Telepon</label>
              <input
                id="cust-phone"
                value={phone}
                onChange={(e) => setPhone(e.target.value)}
                required
              />
            </div>
            <div className="field">
              <label htmlFor="cust-addr">Alamat Penagihan</label>
              <input
                id="cust-addr"
                value={billingAddress}
                onChange={(e) => setBillingAddress(e.target.value)}
                required
              />
            </div>
            <button type="submit" className="btn-primary">
              Tambah Pelanggan
            </button>
          </form>
        </section>
      )}

      {canWriteSub && (
        <section className="card">
          <h3>Aktivasi Langganan Paket</h3>
          <form className="form-grid" onSubmit={onActivateSubscription}>
            <div className="field">
              <label htmlFor="sub-customer">Pelanggan</label>
              <select
                id="sub-customer"
                value={selectedCustomerId}
                onChange={(e) => setSelectedCustomerId(e.target.value)}
              >
                {customers.map((c) => (
                  <option key={c.id} value={c.id}>
                    {c.customer_code} - {c.full_name}
                  </option>
                ))}
              </select>
            </div>
            <div className="field">
              <label htmlFor="sub-package">Paket Layanan</label>
              <select
                id="sub-package"
                value={selectedPackageId}
                onChange={(e) => setSelectedPackageId(e.target.value)}
              >
                {packages.map((p) => (
                  <option key={p.id} value={p.id}>
                    {p.code} - {p.name}
                  </option>
                ))}
              </select>
            </div>
            <div className="field">
              <label htmlFor="sub-model">Model Billing</label>
              <select
                id="sub-model"
                value={billingModel}
                onChange={(e) => setBillingModel(e.target.value)}
              >
                <option value="postpaid">Postpaid</option>
                <option value="prepaid">Prepaid</option>
              </select>
            </div>
            <div className="field">
              <label htmlFor="sub-cycle">Siklus Tagihan</label>
              <select
                id="sub-cycle"
                value={billingCycleType}
                onChange={(e) => setBillingCycleType(e.target.value)}
              >
                <option value="calendar">Calendar</option>
                <option value="anniversary">Anniversary</option>
              </select>
            </div>
            <div className="field">
              <label htmlFor="sub-date">Tanggal Aktivasi</label>
              <input
                id="sub-date"
                type="date"
                value={activationDate}
                onChange={(e) => setActivationDate(e.target.value)}
              />
            </div>
            <button type="submit" className="btn-primary">
              Aktifkan Paket
            </button>
          </form>
        </section>
      )}

      <section className="card">
        <h3>Daftar Master Pelanggan</h3>
        <table className="data-table">
          <thead>
            <tr>
              <th>Kode</th>
              <th>Nama</th>
              <th>Segmen</th>
              <th>Email</th>
              <th>Telepon</th>
            </tr>
          </thead>
          <tbody>
            {customers.map((c) => (
              <tr key={c.id}>
                <td>{c.customer_code}</td>
                <td>{c.full_name}</td>
                <td>{c.customer_type}</td>
                <td>{c.email}</td>
                <td>{c.phone}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </section>
    </div>
  );
}
