import type React from 'react';
import type { BranchRecord, CustomerRecord, PackageRecord } from './types';

interface CustomerFormsProps {
  canWriteCustomer: boolean;
  canWriteSub: boolean;
  branches: BranchRecord[];
  customers: CustomerRecord[];
  packages: PackageRecord[];
  branchId: string;
  customerCode: string;
  customerType: string;
  fullName: string;
  email: string;
  phone: string;
  billingAddress: string;
  selectedCustomerId: string;
  selectedPackageId: string;
  billingModel: string;
  billingCycleType: string;
  activationDate: string;
  onChange: {
    branchId: (v: string) => void;
    customerCode: (v: string) => void;
    customerType: (v: string) => void;
    fullName: (v: string) => void;
    email: (v: string) => void;
    phone: (v: string) => void;
    billingAddress: (v: string) => void;
    selectedCustomerId: (v: string) => void;
    selectedPackageId: (v: string) => void;
    billingModel: (v: string) => void;
    billingCycleType: (v: string) => void;
    activationDate: (v: string) => void;
  };
  onCreateCustomer: (e: React.FormEvent) => void;
  onActivateSubscription: (e: React.FormEvent) => void;
}

export function CustomerForms({
  canWriteCustomer,
  canWriteSub,
  branches,
  customers,
  packages,
  branchId,
  customerCode,
  customerType,
  fullName,
  email,
  phone,
  billingAddress,
  selectedCustomerId,
  selectedPackageId,
  billingModel,
  billingCycleType,
  activationDate,
  onChange,
  onCreateCustomer,
  onActivateSubscription,
}: CustomerFormsProps): React.ReactElement {
  return (
    <>
      {canWriteCustomer && (
        <section className="card">
          <h2>Tambah Pelanggan Baru</h2>
          <form className="form-grid" onSubmit={onCreateCustomer}>
            <div className="field">
              <label htmlFor="cust-branch">Cabang</label>
              <select
                id="cust-branch"
                value={branchId}
                onChange={(e) => onChange.branchId(e.target.value)}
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
                onChange={(e) => onChange.customerCode(e.target.value)}
                required
              />
            </div>
            <div className="field">
              <label htmlFor="cust-type">Segmen</label>
              <select
                id="cust-type"
                value={customerType}
                onChange={(e) => onChange.customerType(e.target.value)}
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
                onChange={(e) => onChange.fullName(e.target.value)}
                required
              />
            </div>
            <div className="field">
              <label htmlFor="cust-email">Email</label>
              <input
                id="cust-email"
                type="email"
                value={email}
                onChange={(e) => onChange.email(e.target.value)}
                required
              />
            </div>
            <div className="field">
              <label htmlFor="cust-phone">Telepon</label>
              <input
                id="cust-phone"
                value={phone}
                onChange={(e) => onChange.phone(e.target.value)}
                required
              />
            </div>
            <div className="field">
              <label htmlFor="cust-addr">Alamat Penagihan</label>
              <input
                id="cust-addr"
                value={billingAddress}
                onChange={(e) => onChange.billingAddress(e.target.value)}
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
                onChange={(e) => onChange.selectedCustomerId(e.target.value)}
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
                onChange={(e) => onChange.selectedPackageId(e.target.value)}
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
                onChange={(e) => onChange.billingModel(e.target.value)}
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
                onChange={(e) => onChange.billingCycleType(e.target.value)}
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
                onChange={(e) => onChange.activationDate(e.target.value)}
              />
            </div>
            <button type="submit" className="btn-primary">
              Aktifkan Paket
            </button>
          </form>
        </section>
      )}
    </>
  );
}
