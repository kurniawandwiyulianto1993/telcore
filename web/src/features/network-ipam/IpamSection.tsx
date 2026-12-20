import type React from 'react';
import type { IpamAllocationItem, IpamPrefixItem } from './types';

interface IpamSectionProps {
  canWriteIpam: boolean;
  prefixes: IpamPrefixItem[];
  allocations: IpamAllocationItem[];
  pfxCidr: string;
  pfxPoolName: string;
  pfxPurpose: string;
  pfxGateway: string;
  onChange: {
    pfxCidr: (v: string) => void;
    pfxPoolName: (v: string) => void;
    pfxPurpose: (v: string) => void;
    pfxGateway: (v: string) => void;
  };
  onCreatePrefix: (e: React.FormEvent) => void;
  onReleaseAllocation: (id: string) => void;
}

export function IpamSection({
  canWriteIpam,
  prefixes,
  allocations,
  pfxCidr,
  pfxPoolName,
  pfxPurpose,
  pfxGateway,
  onChange,
  onCreatePrefix,
  onReleaseAllocation,
}: IpamSectionProps): React.ReactElement {
  return (
    <section className="card">
      <h3>3. IPAM Subnet, Pool Dinamis &amp; Alokasi IPv4 / IPv6 PD</h3>
      {canWriteIpam && (
        <form className="form-grid" onSubmit={onCreatePrefix} style={{ marginBottom: 12 }}>
          <div className="field">
            <label htmlFor="ipam-cidr">Prefix CIDR</label>
            <input
              id="ipam-cidr"
              value={pfxCidr}
              onChange={(e) => onChange.pfxCidr(e.target.value)}
              placeholder="103.10.20.0/24"
              required
            />
          </div>
          <div className="field">
            <label htmlFor="ipam-pool">Nama Pool</label>
            <input
              id="ipam-pool"
              value={pfxPoolName}
              onChange={(e) => onChange.pfxPoolName(e.target.value)}
              placeholder="POOL-JKT-STATIC"
              required
            />
          </div>
          <div className="field">
            <label htmlFor="ipam-purpose">Peruntukan</label>
            <select
              id="ipam-purpose"
              value={pfxPurpose}
              onChange={(e) => onChange.pfxPurpose(e.target.value)}
            >
              <option value="static_ipv4">Static IPv4</option>
              <option value="dynamic_pool">Dynamic Pool</option>
              <option value="ipv6_pd">IPv6 PD</option>
              <option value="container">Container</option>
            </select>
          </div>
          <div className="field">
            <label htmlFor="ipam-gw">Gateway (Opsional)</label>
            <input
              id="ipam-gw"
              value={pfxGateway}
              onChange={(e) => onChange.pfxGateway(e.target.value)}
              placeholder="103.10.20.1"
            />
          </div>
          <button type="submit" className="btn-primary">
            Tambah Subnet IPAM
          </button>
        </form>
      )}

      <table className="data-table" style={{ marginBottom: 16 }}>
        <thead>
          <tr>
            <th>Prefix CIDR</th>
            <th>Versi</th>
            <th>Peruntukan</th>
            <th>Pool</th>
            <th>Gateway</th>
          </tr>
        </thead>
        <tbody>
          {prefixes.map((pfx) => (
            <tr key={pfx.id}>
              <td>{pfx.prefix}</td>
              <td>IPv{pfx.ip_version}</td>
              <td>{pfx.purpose}</td>
              <td>{pfx.pool_name ?? pfx.name}</td>
              <td>{pfx.gateway ?? '-'}</td>
            </tr>
          ))}
        </tbody>
      </table>

      <h4>Alokasi Aktif</h4>
      <table className="data-table">
        <thead>
          <tr>
            <th>CIDR Dialokasikan</th>
            <th>Jenis</th>
            <th>Status</th>
            {canWriteIpam && <th>Aksi</th>}
          </tr>
        </thead>
        <tbody>
          {allocations.map((a) => (
            <tr key={a.id}>
              <td>{a.allocated_cidr}</td>
              <td>{a.allocation_kind}</td>
              <td>{a.status}</td>
              {canWriteIpam && (
                <td>
                  {a.status === 'active' && (
                    <button
                      type="button"
                      className="btn-secondary"
                      onClick={() => onReleaseAllocation(a.id)}
                    >
                      Lepas
                    </button>
                  )}
                </td>
              )}
            </tr>
          ))}
        </tbody>
      </table>
    </section>
  );
}
