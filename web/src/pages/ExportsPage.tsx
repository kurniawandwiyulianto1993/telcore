import type React from 'react';
import { useEffect, useState } from 'react';
import type { components } from '../api/schema';
import { useAuth } from '../auth/AuthContext';

type CoaRow = components['schemas']['ChartOfAccountRecord'];

export function ExportsPage(): React.ReactElement {
  const { client, hasPermission } = useAuth();
  const [coa, setCoa] = useState<CoaRow[]>([]);
  const [preview, setPreview] = useState<string>('');
  const [error, setError] = useState<string | null>(null);

  const canExportTax = hasPermission('tax:export');
  const canExportAccounting = hasPermission('accounting:export');

  useEffect(() => {
    void (async () => {
      try {
        const rows = await client.request<CoaRow[]>('/api/v1/accounting/coa');
        setCoa(Array.isArray(rows) ? rows : []);
      } catch (err) {
        setError(err instanceof Error ? err.message : 'Gagal memuat Chart of Accounts');
      }
    })();
  }, [client]);

  const fetchPreview = async (url: string) => {
    setError(null);
    try {
      const text = await client.requestText(url);
      setPreview(text);
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Gagal mengunduh ekspor');
    }
  };

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 16 }}>
      {error && <div className="error-banner">{error}</div>}

      <section className="card">
        <h2>Ekspor Pajak CoreTax &amp; Jurnal Akuntansi</h2>
        <div style={{ display: 'flex', gap: 10, flexWrap: 'wrap', marginBottom: 12 }}>
          {canExportTax && (
            <button
              type="button"
              className="btn-primary"
              onClick={() => void fetchPreview('/api/v1/tax/coretax-export')}
            >
              Unduh Ekspor CoreTax CSV
            </button>
          )}
          {canExportAccounting && (
            <>
              <button
                type="button"
                className="btn-secondary"
                onClick={() =>
                  void fetchPreview('/api/v1/accounting/export?format=csv&dataset=journals')
                }
              >
                Pratinjau Jurnal CSV
              </button>
              <button
                type="button"
                className="btn-secondary"
                onClick={() =>
                  void fetchPreview('/api/v1/accounting/export?format=csv&dataset=ar_aging')
                }
              >
                Pratinjau AR Aging CSV
              </button>
            </>
          )}
        </div>
        {preview && (
          <pre
            style={{
              background: '#f8fafc',
              border: '1px solid #e2e8f0',
              padding: 12,
              borderRadius: 6,
              overflowX: 'auto',
              fontSize: '0.8rem',
            }}
          >
            {preview}
          </pre>
        )}
      </section>

      <section className="card">
        <h3>Chart of Accounts (COA)</h3>
        <table className="data-table">
          <thead>
            <tr>
              <th>Kode Akun</th>
              <th>Nama Akun</th>
              <th>Tipe</th>
            </tr>
          </thead>
          <tbody>
            {coa.map((row) => (
              <tr key={row.code}>
                <td>{row.code}</td>
                <td>{row.name}</td>
                <td>{row.category}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </section>
    </div>
  );
}
