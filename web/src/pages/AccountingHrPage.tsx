import type React from 'react';
import { useCallback, useEffect, useState } from 'react';
import { useAuth } from '../auth/AuthContext';
import {
  createApBill,
  createEmployee,
  fetchFinancialStatements,
  fetchPayrollRecap,
  registerFixedAsset,
} from '../features/accounting-hr/api';
import type {
  EmployeePayrollRecapRow,
  FinancialStatementsSnapshot,
} from '../features/accounting-hr/types';

export function AccountingHrPage(): React.ReactElement {
  const { client, isAuditor, hasPermission } = useAuth();
  const canReadAccounting = hasPermission('accounting:read');
  const canWriteAccounting = !isAuditor && hasPermission('accounting:write');
  const canReadHr = hasPermission('hr:read');
  const canWriteHr = !isAuditor && hasPermission('hr:write');

  const [period, setPeriod] = useState(() => new Date().toISOString().slice(0, 7));
  const [statements, setStatements] = useState<FinancialStatementsSnapshot | null>(null);
  const [payrollRows, setPayrollRows] = useState<EmployeePayrollRecapRow[]>([]);
  const [vendorName, setVendorName] = useState('');
  const [billNumber, setBillNumber] = useState('');
  const [billAmount, setBillAmount] = useState('');
  const [billDueDate, setBillDueDate] = useState('');
  const [assetCode, setAssetCode] = useState('');
  const [assetName, setAssetName] = useState('');
  const [assetCost, setAssetCost] = useState('');
  const [empCode, setEmpCode] = useState('');
  const [empName, setEmpName] = useState('');
  const [empSalary, setEmpSalary] = useState('');
  const [message, setMessage] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const loadAll = useCallback(async () => {
    try {
      const [fin, payroll] = await Promise.all([
        canReadAccounting ? fetchFinancialStatements(client, period) : Promise.resolve(null),
        canReadHr ? fetchPayrollRecap(client, period) : Promise.resolve([]),
      ]);
      setStatements(fin);
      setPayrollRows(payroll);
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Gagal memuat ringkasan GL/AP & HR');
    }
  }, [canReadAccounting, canReadHr, client, period]);

  useEffect(() => {
    void loadAll();
  }, [loadAll]);

  const onCreateApBill = async (e: React.FormEvent) => {
    e.preventDefault();
    setMessage(null);
    setError(null);
    try {
      await createApBill(client, {
        vendor_name: vendorName,
        bill_number: billNumber,
        due_date: billDueDate,
        amount: billAmount,
        description: `Tagihan vendor ${vendorName}`,
      });
      setVendorName('');
      setBillNumber('');
      setBillAmount('');
      setMessage('AP Bill berhasil dicatat.');
      await loadAll();
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Gagal mencatat AP Bill');
    }
  };

  const onRegisterAsset = async (e: React.FormEvent) => {
    e.preventDefault();
    setMessage(null);
    setError(null);
    try {
      await registerFixedAsset(client, {
        asset_code: assetCode,
        name: assetName,
        acquisition_date: `${period}-01`,
        acquisition_cost: assetCost,
        useful_life_months: 60,
      });
      setAssetCode('');
      setAssetName('');
      setAssetCost('');
      setMessage('Aset tetap berhasil didaftarkan.');
      await loadAll();
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Gagal mendaftarkan aset tetap');
    }
  };

  const onCreateEmployee = async (e: React.FormEvent) => {
    e.preventDefault();
    setMessage(null);
    setError(null);
    try {
      await createEmployee(client, {
        employee_code: empCode,
        full_name: empName,
        department: 'field_ops',
        base_salary: empSalary,
      });
      setEmpCode('');
      setEmpName('');
      setEmpSalary('');
      setMessage('Karyawan berhasil ditambahkan.');
      await loadAll();
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Gagal menambahkan karyawan');
    }
  };

  return (
    <div className="page-grid">
      <h1>Accounting GL/AP & HR Summary</h1>
      {message && <div className="alert alert-success">{message}</div>}
      {error && <div className="alert alert-error">{error}</div>}

      <section className="card">
        <h2>Periode Laporan</h2>
        <div className="inline-form">
          <input type="month" value={period} onChange={(e) => setPeriod(e.target.value)} />
          <button type="button" className="btn-secondary" onClick={() => void loadAll()}>
            Muat Ulang
          </button>
        </div>
      </section>

      {canReadAccounting && (
        <section className="card">
          <h2>Ringkasan Laporan Keuangan (GL)</h2>
          <div className="kpi-row">
            <div className="kpi-card">
              <span>Total Aset</span>
              <strong>{statements?.total_assets ?? '0'}</strong>
            </div>
            <div className="kpi-card">
              <span>Total Liabilitas</span>
              <strong>{statements?.total_liabilities ?? '0'}</strong>
            </div>
            <div className="kpi-card">
              <span>Pendapatan</span>
              <strong>{statements?.total_revenue ?? '0'}</strong>
            </div>
            <div className="kpi-card">
              <span>Laba Bersih</span>
              <strong>{statements?.net_income ?? '0'}</strong>
            </div>
          </div>

          {canWriteAccounting && (
            <>
              <h3>Catat AP Bill</h3>
              <form className="inline-form" onSubmit={onCreateApBill}>
                <input
                  placeholder="Nama vendor"
                  value={vendorName}
                  onChange={(e) => setVendorName(e.target.value)}
                  required
                />
                <input
                  placeholder="No. tagihan"
                  value={billNumber}
                  onChange={(e) => setBillNumber(e.target.value)}
                  required
                />
                <input
                  placeholder="Nominal"
                  value={billAmount}
                  onChange={(e) => setBillAmount(e.target.value)}
                  required
                />
                <input
                  type="date"
                  value={billDueDate}
                  onChange={(e) => setBillDueDate(e.target.value)}
                  required
                />
                <button type="submit" className="btn-primary">
                  Simpan AP Bill
                </button>
              </form>

              <h3>Daftarkan Aset Tetap</h3>
              <form className="inline-form" onSubmit={onRegisterAsset}>
                <input
                  placeholder="Kode aset"
                  value={assetCode}
                  onChange={(e) => setAssetCode(e.target.value)}
                  required
                />
                <input
                  placeholder="Nama aset"
                  value={assetName}
                  onChange={(e) => setAssetName(e.target.value)}
                  required
                />
                <input
                  placeholder="Nilai perolehan"
                  value={assetCost}
                  onChange={(e) => setAssetCost(e.target.value)}
                  required
                />
                <button type="submit" className="btn-primary">
                  Daftar Aset
                </button>
              </form>
            </>
          )}
        </section>
      )}

      {canReadHr && (
        <section className="card">
          <h2>Rekap Payroll & Karyawan (HR)</h2>
          {canWriteHr && (
            <form className="inline-form" onSubmit={onCreateEmployee}>
              <input
                placeholder="NIP / Kode"
                value={empCode}
                onChange={(e) => setEmpCode(e.target.value)}
                required
              />
              <input
                placeholder="Nama karyawan"
                value={empName}
                onChange={(e) => setEmpName(e.target.value)}
                required
              />
              <input
                placeholder="Gaji pokok"
                value={empSalary}
                onChange={(e) => setEmpSalary(e.target.value)}
                required
              />
              <button type="submit" className="btn-primary">
                Tambah Karyawan
              </button>
            </form>
          )}
          <table className="data-table">
            <thead>
              <tr>
                <th>Kode</th>
                <th>Nama</th>
                <th>Departemen</th>
                <th>Hadir (Hari)</th>
                <th>Gaji Bersih</th>
              </tr>
            </thead>
            <tbody>
              {payrollRows.length === 0 ? (
                <tr>
                  <td colSpan={5}>Belum ada data payroll periode ini.</td>
                </tr>
              ) : (
                payrollRows.map((row) => (
                  <tr key={row.employee_id}>
                    <td>{row.employee_code}</td>
                    <td>{row.full_name}</td>
                    <td>{row.department}</td>
                    <td>{row.days_present}</td>
                    <td>{row.payroll.gross_pay}</td>
                  </tr>
                ))
              )}
            </tbody>
          </table>
        </section>
      )}
    </div>
  );
}
