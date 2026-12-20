import type React from 'react';
import type { DeviceItem, OdcItem, OdpItem, PopItem } from './types';

interface DevicesAndPassiveSectionProps {
  canWriteNetwork: boolean;
  pops: PopItem[];
  devices: DeviceItem[];
  odcs: OdcItem[];
  odps: OdpItem[];
  devPopId: string;
  devCode: string;
  devName: string;
  devRole: string;
  devVendor: string;
  devMgmtIp: string;
  odcCode: string;
  odcName: string;
  odpOdcId: string;
  odpCode: string;
  odpName: string;
  odpSplitter: string;
  onChange: {
    devPopId: (v: string) => void;
    devCode: (v: string) => void;
    devName: (v: string) => void;
    devRole: (v: string) => void;
    devVendor: (v: string) => void;
    devMgmtIp: (v: string) => void;
    odcCode: (v: string) => void;
    odcName: (v: string) => void;
    odpOdcId: (v: string) => void;
    odpCode: (v: string) => void;
    odpName: (v: string) => void;
    odpSplitter: (v: string) => void;
  };
  onCreateDevice: (e: React.FormEvent) => void;
  onCreateOdc: (e: React.FormEvent) => void;
  onCreateOdp: (e: React.FormEvent) => void;
}

export function DevicesAndPassiveSection({
  canWriteNetwork,
  pops,
  devices,
  odcs,
  odps,
  devPopId,
  devCode,
  devName,
  devRole,
  devVendor,
  devMgmtIp,
  odcCode,
  odcName,
  odpOdcId,
  odpCode,
  odpName,
  odpSplitter,
  onChange,
  onCreateDevice,
  onCreateOdc,
  onCreateOdp,
}: DevicesAndPassiveSectionProps): React.ReactElement {
  return (
    <section className="card">
      <h3>2. Perangkat Aktif (BRAS / OLT) &amp; Jaringan Pasif (ODC → ODP)</h3>
      {canWriteNetwork && pops.length > 0 && (
        <form className="form-grid" onSubmit={onCreateDevice} style={{ marginBottom: 12 }}>
          <div className="field">
            <label htmlFor="dev-pop">POP</label>
            <select
              id="dev-pop"
              value={devPopId}
              onChange={(e) => onChange.devPopId(e.target.value)}
            >
              {pops.map((p) => (
                <option key={p.id} value={p.id}>
                  {p.code}
                </option>
              ))}
            </select>
          </div>
          <div className="field">
            <label htmlFor="dev-code">Kode Perangkat</label>
            <input
              id="dev-code"
              value={devCode}
              onChange={(e) => onChange.devCode(e.target.value)}
              placeholder="OLT-JKT-01"
              required
            />
          </div>
          <div className="field">
            <label htmlFor="dev-name">Nama Perangkat</label>
            <input
              id="dev-name"
              value={devName}
              onChange={(e) => onChange.devName(e.target.value)}
              placeholder="OLT ZTE C320"
              required
            />
          </div>
          <div className="field">
            <label htmlFor="dev-role">Peran</label>
            <select
              id="dev-role"
              value={devRole}
              onChange={(e) => onChange.devRole(e.target.value)}
            >
              <option value="olt">OLT</option>
              <option value="bras">BRAS</option>
              <option value="router">Router</option>
              <option value="switch">Switch</option>
            </select>
          </div>
          <div className="field">
            <label htmlFor="dev-vendor">Vendor</label>
            <input
              id="dev-vendor"
              value={devVendor}
              onChange={(e) => onChange.devVendor(e.target.value)}
              required
            />
          </div>
          <div className="field">
            <label htmlFor="dev-ip">Management IP</label>
            <input
              id="dev-ip"
              value={devMgmtIp}
              onChange={(e) => onChange.devMgmtIp(e.target.value)}
              placeholder="10.20.0.10"
              required
            />
          </div>
          <button type="submit" className="btn-primary">
            Tambah Perangkat
          </button>
        </form>
      )}

      <table className="data-table" style={{ marginBottom: 16 }}>
        <thead>
          <tr>
            <th>Kode</th>
            <th>Nama</th>
            <th>Role</th>
            <th>Vendor</th>
            <th>Management IP</th>
          </tr>
        </thead>
        <tbody>
          {devices.map((d) => (
            <tr key={d.id}>
              <td>{d.code}</td>
              <td>{d.name}</td>
              <td>{d.role.toUpperCase()}</td>
              <td>{d.vendor}</td>
              <td>{d.management_ip}</td>
            </tr>
          ))}
        </tbody>
      </table>

      {canWriteNetwork && pops.length > 0 && (
        <form className="form-grid" onSubmit={onCreateOdc} style={{ marginBottom: 12 }}>
          <div className="field">
            <label htmlFor="odc-code">Kode ODC</label>
            <input
              id="odc-code"
              value={odcCode}
              onChange={(e) => onChange.odcCode(e.target.value)}
              placeholder="ODC-JKT-01"
              required
            />
          </div>
          <div className="field">
            <label htmlFor="odc-name">Nama ODC</label>
            <input
              id="odc-name"
              value={odcName}
              onChange={(e) => onChange.odcName(e.target.value)}
              placeholder="ODC Kuningan"
              required
            />
          </div>
          <button type="submit" className="btn-primary">
            Tambah ODC
          </button>
        </form>
      )}

      {canWriteNetwork && odcs.length > 0 && (
        <form className="form-grid" onSubmit={onCreateOdp} style={{ marginBottom: 12 }}>
          <div className="field">
            <label htmlFor="odp-odc">ODC Induk</label>
            <select
              id="odp-odc"
              value={odpOdcId}
              onChange={(e) => onChange.odpOdcId(e.target.value)}
            >
              {odcs.map((c) => (
                <option key={c.id} value={c.id}>
                  {c.code}
                </option>
              ))}
            </select>
          </div>
          <div className="field">
            <label htmlFor="odp-code">Kode ODP</label>
            <input
              id="odp-code"
              value={odpCode}
              onChange={(e) => onChange.odpCode(e.target.value)}
              placeholder="ODP-JKT-01-01"
              required
            />
          </div>
          <div className="field">
            <label htmlFor="odp-name">Nama ODP</label>
            <input
              id="odp-name"
              value={odpName}
              onChange={(e) => onChange.odpName(e.target.value)}
              placeholder="ODP Melati 01"
              required
            />
          </div>
          <div className="field">
            <label htmlFor="odp-splitter">Rasio Splitter</label>
            <select
              id="odp-splitter"
              value={odpSplitter}
              onChange={(e) => onChange.odpSplitter(e.target.value)}
            >
              <option value="1:8">1:8</option>
              <option value="1:16">1:16</option>
              <option value="1:4">1:4</option>
            </select>
          </div>
          <button type="submit" className="btn-primary">
            Tambah ODP
          </button>
        </form>
      )}

      <table className="data-table">
        <thead>
          <tr>
            <th>Kode ODP</th>
            <th>Nama ODP</th>
            <th>Splitter</th>
            <th>Kapasitas Port</th>
            <th>GPS</th>
          </tr>
        </thead>
        <tbody>
          {odps.map((o) => (
            <tr key={o.id}>
              <td>{o.code}</td>
              <td>{o.name}</td>
              <td>{o.splitter_ratio}</td>
              <td>{o.port_capacity}</td>
              <td>{o.latitude && o.longitude ? `${o.latitude}, ${o.longitude}` : '-'}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </section>
  );
}
