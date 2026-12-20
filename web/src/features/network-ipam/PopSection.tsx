import type React from 'react';
import type { BranchItem, PopItem } from './types';

interface PopSectionProps {
  canWriteNetwork: boolean;
  branches: BranchItem[];
  pops: PopItem[];
  branchId: string;
  popCode: string;
  popName: string;
  onBranchChange: (v: string) => void;
  onPopCodeChange: (v: string) => void;
  onPopNameChange: (v: string) => void;
  onCreatePop: (e: React.FormEvent) => void;
}

export function PopSection({
  canWriteNetwork,
  branches,
  pops,
  branchId,
  popCode,
  popName,
  onBranchChange,
  onPopCodeChange,
  onPopNameChange,
  onCreatePop,
}: PopSectionProps): React.ReactElement {
  return (
    <section className="card">
      <h3>1. POP (Point of Presence)</h3>
      {canWriteNetwork && (
        <form className="form-grid" onSubmit={onCreatePop} style={{ marginBottom: 12 }}>
          <div className="field">
            <label htmlFor="pop-branch">Cabang</label>
            <select
              id="pop-branch"
              value={branchId}
              onChange={(e) => onBranchChange(e.target.value)}
            >
              {branches.map((b) => (
                <option key={b.id} value={b.id}>
                  {b.code} - {b.name}
                </option>
              ))}
            </select>
          </div>
          <div className="field">
            <label htmlFor="pop-code">Kode POP</label>
            <input
              id="pop-code"
              value={popCode}
              onChange={(e) => onPopCodeChange(e.target.value)}
              placeholder="POP-JKT-01"
              required
            />
          </div>
          <div className="field">
            <label htmlFor="pop-name">Nama POP</label>
            <input
              id="pop-name"
              value={popName}
              onChange={(e) => onPopNameChange(e.target.value)}
              placeholder="POP Cyber Jakarta"
              required
            />
          </div>
          <button type="submit" className="btn-primary">
            Tambah POP
          </button>
        </form>
      )}
      <table className="data-table">
        <thead>
          <tr>
            <th>Kode</th>
            <th>Nama POP</th>
            <th>Koordinat GPS</th>
            <th>Status</th>
          </tr>
        </thead>
        <tbody>
          {pops.map((p) => (
            <tr key={p.id}>
              <td>{p.code}</td>
              <td>{p.name}</td>
              <td>{p.latitude && p.longitude ? `${p.latitude}, ${p.longitude}` : '-'}</td>
              <td>{p.is_active ? 'Aktif' : 'Nonaktif'}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </section>
  );
}
