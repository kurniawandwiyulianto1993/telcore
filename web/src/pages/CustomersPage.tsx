import type React from 'react';
import { useCallback, useEffect, useState } from 'react';
import { useAuth } from '../auth/AuthContext';
import { CustomerForms } from '../features/customers/CustomerForms';
import type { BranchRecord, CustomerRecord, PackageRecord } from '../features/customers/types';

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

      if (safeBranches.length > 0 && !branchId) setBranchId(safeBranches[0].id);
      if (safeCustomers.length > 0 && !selectedCustomerId) {
        setSelectedCustomerId(safeCustomers[0].id);
      }
      if (safePackages.length > 0 && !selectedPackageId) setSelectedPackageId(safePackages[0].id);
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

      <CustomerForms
        canWriteCustomer={canWriteCustomer}
        canWriteSub={canWriteSub}
        branches={branches}
        customers={customers}
        packages={packages}
        branchId={branchId}
        customerCode={customerCode}
        customerType={customerType}
        fullName={fullName}
        email={email}
        phone={phone}
        billingAddress={billingAddress}
        selectedCustomerId={selectedCustomerId}
        selectedPackageId={selectedPackageId}
        billingModel={billingModel}
        billingCycleType={billingCycleType}
        activationDate={activationDate}
        onChange={{
          branchId: setBranchId,
          customerCode: setCustomerCode,
          customerType: setCustomerType,
          fullName: setFullName,
          email: setEmail,
          phone: setPhone,
          billingAddress: setBillingAddress,
          selectedCustomerId: setSelectedCustomerId,
          selectedPackageId: setSelectedPackageId,
          billingModel: setBillingModel,
          billingCycleType: setBillingCycleType,
          activationDate: setActivationDate,
        }}
        onCreateCustomer={(e) => void onCreateCustomer(e)}
        onActivateSubscription={(e) => void onActivateSubscription(e)}
      />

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
