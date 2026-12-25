import type React from 'react';
import { useCallback, useEffect, useState } from 'react';
import type { components } from '../api/schema';
import { useAuth } from '../auth/AuthContext';

type BranchRecord = components['schemas']['BranchSummarySchema'];

export function BranchesPage(): React.ReactElement {
  const { client, profile, hasPermission } = useAuth();
  const [branches, setBranches] = useState<BranchRecord[]>([]);
  const [code, setCode] = useState('');
  const [name, setName] = useState('');
  const [message, setMessage] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const canWrite = hasPermission('branch:write');

  const loadBranches = useCallback(async () => {
    try {
      const data = await client.request<BranchRecord[]>('/api/v1/branches');
      setBranches(Array.isArray(data) ? data : []);
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Gagal memuat cabang');
    }
  }, [client]);

  useEffect(() => {
    void loadBranches();
  }, [loadBranches]);

  const onCreate = async (e: React.FormEvent) => {
    e.preventDefault();
    setError(null);
    setMessage(null);
    try {
      await client.request<BranchRecord>('/api/v1/branches', {
        method: 'POST',
        body: JSON.stringify({ code, name }),
      });
      setCode('');
      setName('');
      setMessage('Cabang berhasil ditambahkan');
      await loadBranches();
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Gagal menambahkan cabang');
    }
  };

  const toggleActive = async (branch: BranchRecord) => {
    setError(null);
    const action = branch.is_active ? 'deactivate' : 'activate';
    try {
      await client.request(`/api/v1/branches/${branch.id}/${action}`, { method: 'POST' });
      await loadBranches();
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Gagal memperbarui status cabang');
    }
  };

  return (
    <section className="card">
      <h2>Manajemen Cabang, User &amp; Role</h2>
      {message && <div className="status-banner">{message}</div>}
      {error && <div className="error-banner">{error}</div>}

      <p>
        Hak akses: <strong>{profile?.permissions.length ?? 0} permission</strong> | Scope Cabang:{' '}
        <strong>{profile?.all_branches ? 'Semua Cabang' : profile?.branch_ids.join(', ')}</strong>
      </p>

      {canWrite && (
        <form className="form-grid" onSubmit={onCreate} style={{ marginBottom: 16 }}>
          <div className="field">
            <label htmlFor="branch-code">Kode Cabang</label>
            <input
              id="branch-code"
              value={code}
              onChange={(e) => setCode(e.target.value)}
              placeholder="JKT"
              required
            />
          </div>
          <div className="field">
            <label htmlFor="branch-name">Nama Cabang</label>
            <input
              id="branch-name"
              value={name}
              onChange={(e) => setName(e.target.value)}
              placeholder="Jakarta Pusat"
              required
            />
          </div>
          <button type="submit" className="btn-primary">
            Tambah Cabang
          </button>
        </form>
      )}

      <table className="data-table">
        <thead>
          <tr>
            <th>Kode</th>
            <th>Nama Cabang</th>
            <th>Status</th>
            {canWrite && <th>Aksi</th>}
          </tr>
        </thead>
        <tbody>
          {branches.map((branch) => (
            <tr key={branch.id}>
              <td>{branch.code}</td>
              <td>{branch.name}</td>
              <td>{branch.is_active ? 'Aktif' : 'Nonaktif'}</td>
              {canWrite && (
                <td>
                  <button
                    type="button"
                    className="btn-secondary"
                    onClick={() => void toggleActive(branch)}
                  >
                    {branch.is_active ? 'Nonaktifkan' : 'Aktifkan'}
                  </button>
                </td>
              )}
            </tr>
          ))}
        </tbody>
      </table>
    </section>
  );
}
