import type React from 'react';
import { useCallback, useEffect, useState } from 'react';
import { useAuth } from '../auth/AuthContext';

interface PackageRecord {
  id: string;
  code: string;
  name: string;
  download_mbps: number;
  upload_mbps: number;
  mrc_amount: string;
  otc_amount: string;
  currency: string;
  sla_tier: string;
}

export function CatalogPage(): React.ReactElement {
  const { client, hasPermission } = useAuth();
  const [packages, setPackages] = useState<PackageRecord[]>([]);
  const [code, setCode] = useState('');
  const [name, setName] = useState('');
  const [downloadMbps, setDownloadMbps] = useState('100');
  const [uploadMbps, setUploadMbps] = useState('100');
  const [mrcAmount, setMrcAmount] = useState('350000.0000');
  const [otcAmount, setOtcAmount] = useState('150000.0000');
  const [slaTier, setSlaTier] = useState('gold');
  const [message, setMessage] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const canWrite = hasPermission('package:write');

  const loadPackages = useCallback(async () => {
    try {
      const data = await client.request<PackageRecord[]>('/api/v1/packages');
      setPackages(Array.isArray(data) ? data : []);
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Gagal memuat katalog paket');
    }
  }, [client]);

  useEffect(() => {
    void loadPackages();
  }, [loadPackages]);

  const onCreate = async (e: React.FormEvent) => {
    e.preventDefault();
    setError(null);
    setMessage(null);
    try {
      await client.request('/api/v1/packages', {
        method: 'POST',
        body: JSON.stringify({
          code,
          name,
          download_mbps: Number(downloadMbps),
          upload_mbps: Number(uploadMbps),
          mrc_amount: mrcAmount,
          otc_amount: otcAmount,
          currency: 'IDR',
          sla_tier: slaTier,
        }),
      });
      setCode('');
      setName('');
      setMessage('Paket layanan berhasil ditambahkan');
      await loadPackages();
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Gagal menambahkan paket');
    }
  };

  return (
    <section className="card">
      <h2>Katalog Paket Layanan</h2>
      {message && <div className="status-banner">{message}</div>}
      {error && <div className="error-banner">{error}</div>}

      {canWrite && (
        <form className="form-grid" onSubmit={onCreate} style={{ marginBottom: 16 }}>
          <div className="field">
            <label htmlFor="pkg-code">Kode Paket</label>
            <input id="pkg-code" value={code} onChange={(e) => setCode(e.target.value)} required />
          </div>
          <div className="field">
            <label htmlFor="pkg-name">Nama Paket</label>
            <input id="pkg-name" value={name} onChange={(e) => setName(e.target.value)} required />
          </div>
          <div className="field">
            <label htmlFor="pkg-dl">Download (Mbps)</label>
            <input
              id="pkg-dl"
              type="number"
              value={downloadMbps}
              onChange={(e) => setDownloadMbps(e.target.value)}
            />
          </div>
          <div className="field">
            <label htmlFor="pkg-ul">Upload (Mbps)</label>
            <input
              id="pkg-ul"
              type="number"
              value={uploadMbps}
              onChange={(e) => setUploadMbps(e.target.value)}
            />
          </div>
          <div className="field">
            <label htmlFor="pkg-mrc">Tarif Bulanan (MRC)</label>
            <input id="pkg-mrc" value={mrcAmount} onChange={(e) => setMrcAmount(e.target.value)} />
          </div>
          <div className="field">
            <label htmlFor="pkg-otc">Biaya Pasang (OTC)</label>
            <input id="pkg-otc" value={otcAmount} onChange={(e) => setOtcAmount(e.target.value)} />
          </div>
          <div className="field">
            <label htmlFor="pkg-sla">Tier SLA</label>
            <select id="pkg-sla" value={slaTier} onChange={(e) => setSlaTier(e.target.value)}>
              <option value="silver">Silver</option>
              <option value="gold">Gold</option>
              <option value="platinum">Platinum</option>
            </select>
          </div>
          <button type="submit" className="btn-primary">
            Tambah Paket
          </button>
        </form>
      )}

      <table className="data-table">
        <thead>
          <tr>
            <th>Kode</th>
            <th>Nama Paket</th>
            <th>Bandwidth</th>
            <th>MRC</th>
            <th>OTC</th>
            <th>SLA</th>
          </tr>
        </thead>
        <tbody>
          {packages.map((pkg) => (
            <tr key={pkg.id}>
              <td>{pkg.code}</td>
              <td>{pkg.name}</td>
              <td>
                {pkg.download_mbps}/{pkg.upload_mbps} Mbps
              </td>
              <td>
                {pkg.currency} {pkg.mrc_amount}
              </td>
              <td>
                {pkg.currency} {pkg.otc_amount}
              </td>
              <td>{pkg.sla_tier}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </section>
  );
}
