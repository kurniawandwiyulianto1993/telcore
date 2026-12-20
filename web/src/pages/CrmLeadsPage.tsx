import type React from 'react';
import { useCallback, useEffect, useState } from 'react';
import { useAuth } from '../auth/AuthContext';
import { checkOdpCoverage, convertLead, createLead, listLeads } from '../features/crm/api';
import type { CrmLeadRecord, OdpCoverageCandidate } from '../features/crm/types';

export function CrmLeadsPage(): React.ReactElement {
  const { client, isAuditor, hasPermission } = useAuth();
  const canWrite = !isAuditor && hasPermission('crm_lead:write');

  const [leads, setLeads] = useState<CrmLeadRecord[]>([]);
  const [coverage, setCoverage] = useState<OdpCoverageCandidate[]>([]);
  const [fullName, setFullName] = useState('');
  const [phone, setPhone] = useState('');
  const [address, setAddress] = useState('');
  const [branchId, setBranchId] = useState('');
  const [latitude, setLatitude] = useState('-6.2000');
  const [longitude, setLongitude] = useState('106.8167');
  const [message, setMessage] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const loadLeads = useCallback(async () => {
    try {
      const data = await listLeads(client);
      setLeads(data);
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Gagal memuat daftar lead');
    }
  }, [client]);

  useEffect(() => {
    void loadLeads();
  }, [loadLeads]);

  const onCreateLead = async (e: React.FormEvent) => {
    e.preventDefault();
    setMessage(null);
    setError(null);
    try {
      await createLead(client, {
        full_name: fullName,
        customer_type: 'residential',
        phone,
        installation_address: address,
        branch_id: branchId,
        channel: 'direct_sales',
      });
      setFullName('');
      setPhone('');
      setAddress('');
      setMessage('Lead baru berhasil ditambahkan.');
      await loadLeads();
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Gagal menambahkan lead');
    }
  };

  const onCheckCoverage = async (e: React.FormEvent) => {
    e.preventDefault();
    setMessage(null);
    setError(null);
    try {
      const rows = await checkOdpCoverage(client, { latitude, longitude });
      setCoverage(rows);
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Gagal mengecek coverage ODP');
    }
  };

  const onConvertLead = async (leadId: string) => {
    setMessage(null);
    setError(null);
    try {
      await convertLead(client, leadId, {});
      setMessage('Lead berhasil dikonversi menjadi pelanggan.');
      await loadLeads();
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Gagal mengkonversi lead');
    }
  };

  return (
    <div className="page-grid">
      <h1>CRM Pipeline & Leads</h1>
      {message && <div className="alert alert-success">{message}</div>}
      {error && <div className="alert alert-error">{error}</div>}

      <section className="card">
        <h2>Cek Coverage ODP</h2>
        <form className="inline-form" onSubmit={onCheckCoverage}>
          <input
            placeholder="Latitude"
            value={latitude}
            onChange={(e) => setLatitude(e.target.value)}
            required
          />
          <input
            placeholder="Longitude"
            value={longitude}
            onChange={(e) => setLongitude(e.target.value)}
            required
          />
          <button type="submit" className="btn-secondary">
            Cek Coverage
          </button>
        </form>
        {coverage.length > 0 && (
          <table className="data-table">
            <thead>
              <tr>
                <th>Kode ODP</th>
                <th>Nama</th>
                <th>Port Tersedia</th>
                <th>Est. Kabel (m)</th>
              </tr>
            </thead>
            <tbody>
              {coverage.map((c) => (
                <tr key={c.odp_id}>
                  <td>{c.code}</td>
                  <td>{c.name}</td>
                  <td>
                    {c.available_ports} / {c.port_capacity}
                  </td>
                  <td>{c.estimated_cable_meters}</td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </section>

      <section className="card">
        <h2>Daftar Leads</h2>
        {canWrite && (
          <form className="inline-form" onSubmit={onCreateLead}>
            <input
              placeholder="Nama prospek"
              value={fullName}
              onChange={(e) => setFullName(e.target.value)}
              required
            />
            <input
              placeholder="Telepon"
              value={phone}
              onChange={(e) => setPhone(e.target.value)}
              required
            />
            <input
              placeholder="Alamat instalasi"
              value={address}
              onChange={(e) => setAddress(e.target.value)}
              required
            />
            <input
              placeholder="Branch UUID"
              value={branchId}
              onChange={(e) => setBranchId(e.target.value)}
              required
            />
            <button type="submit" className="btn-primary">
              Tambah Lead
            </button>
          </form>
        )}
        <table className="data-table">
          <thead>
            <tr>
              <th>Kode</th>
              <th>Nama</th>
              <th>Telepon</th>
              <th>Status</th>
              <th>Aksi</th>
            </tr>
          </thead>
          <tbody>
            {leads.length === 0 ? (
              <tr>
                <td colSpan={5}>Belum ada data lead.</td>
              </tr>
            ) : (
              leads.map((lead) => (
                <tr key={lead.id}>
                  <td>{lead.lead_code}</td>
                  <td>{lead.full_name}</td>
                  <td>{lead.phone}</td>
                  <td>{lead.status}</td>
                  <td>
                    {canWrite && lead.status !== 'converted' ? (
                      <button
                        type="button"
                        className="btn-primary"
                        onClick={() => void onConvertLead(lead.id)}
                      >
                        Konversi Lead
                      </button>
                    ) : (
                      <span>-</span>
                    )}
                  </td>
                </tr>
              ))
            )}
          </tbody>
        </table>
      </section>
    </div>
  );
}
