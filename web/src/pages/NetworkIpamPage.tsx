import React, { useCallback, useEffect, useState } from 'react';
import { useAuth } from '../auth/AuthContext';

interface BranchItem {
  id: string;
  code: string;
  name: string;
}

interface PopItem {
  id: string;
  branch_id: string;
  code: string;
  name: string;
  latitude?: string | null;
  longitude?: string | null;
  is_active: boolean;
}

interface DeviceItem {
  id: string;
  pop_id: string;
  code: string;
  name: string;
  role: string;
  vendor: string;
  management_ip: string;
  credential_secret_id?: string | null;
}

interface OdcItem {
  id: string;
  pop_id: string;
  code: string;
  name: string;
  splitter_ratio: string;
  port_capacity: number;
}

interface OdpItem {
  id: string;
  odc_id: string;
  code: string;
  name: string;
  splitter_ratio: string;
  port_capacity: number;
  latitude?: string | null;
  longitude?: string | null;
}

interface IpamPrefixItem {
  id: string;
  branch_id: string;
  name: string;
  prefix: string;
  ip_version: number;
  purpose: string;
  pool_name?: string | null;
  gateway?: string | null;
}

interface IpamAllocationItem {
  id: string;
  prefix_id: string;
  subscription_id: string;
  allocated_cidr: string;
  allocation_kind: string;
  status: string;
}

interface ProvisioningJobItem {
  id: string;
  event_type: string;
  username: string;
  nas_ip: string;
  strategy: string;
  packet_type: string;
  status: string;
  attempts: number;
  max_attempts: number;
  nas_response_code?: string | null;
  nas_response_message?: string | null;
  last_error?: string | null;
}

export function NetworkIpamPage(): React.ReactElement {
  const { client, isAuditor, hasPermission } = useAuth();
  const canWriteNetwork = !isAuditor && hasPermission('network:write');
  const canWriteIpam = !isAuditor && hasPermission('ipam:write');
  const canExecuteCoa = !isAuditor && hasPermission('network:coa_execute');

  const [branches, setBranches] = useState<BranchItem[]>([]);
  const [pops, setPops] = useState<PopItem[]>([]);
  const [devices, setDevices] = useState<DeviceItem[]>([]);
  const [odcs, setOdcs] = useState<OdcItem[]>([]);
  const [odps, setOdps] = useState<OdpItem[]>([]);
  const [prefixes, setPrefixes] = useState<IpamPrefixItem[]>([]);
  const [allocations, setAllocations] = useState<IpamAllocationItem[]>([]);
  const [provisioningJobs, setProvisioningJobs] = useState<ProvisioningJobItem[]>([]);

  const [branchId, setBranchId] = useState('');
  const [popCode, setPopCode] = useState('');
  const [popName, setPopName] = useState('');

  const [devPopId, setDevPopId] = useState('');
  const [devCode, setDevCode] = useState('');
  const [devName, setDevName] = useState('');
  const [devRole, setDevRole] = useState('olt');
  const [devVendor, setDevVendor] = useState('ZTE');
  const [devMgmtIp, setDevMgmtIp] = useState('');

  const [odcPopId, setOdcPopId] = useState('');
  const [odcCode, setOdcCode] = useState('');
  const [odcName, setOdcName] = useState('');

  const [odpOdcId, setOdpOdcId] = useState('');
  const [odpCode, setOdpCode] = useState('');
  const [odpName, setOdpName] = useState('');
  const [odpSplitter, setOdpSplitter] = useState('1:8');

  const [pfxCidr, setPfxCidr] = useState('');
  const [pfxPoolName, setPfxPoolName] = useState('');
  const [pfxPurpose, setPfxPurpose] = useState('static_ipv4');
  const [pfxGateway, setPfxGateway] = useState('');

  const [message, setMessage] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const loadAll = useCallback(async () => {
    try {
      const [brData, popData, devData, odcData, odpData, pfxData, allocData, jobData] = await Promise.all([
        client.request<BranchItem[]>('/api/v1/branches').catch(() => []),
        client.request<PopItem[]>('/api/v1/network/pops').catch(() => []),
        client.request<DeviceItem[]>('/api/v1/network/devices').catch(() => []),
        client.request<OdcItem[]>('/api/v1/network/odcs').catch(() => []),
        client.request<OdpItem[]>('/api/v1/network/odps').catch(() => []),
        client.request<IpamPrefixItem[]>('/api/v1/ipam/prefixes').catch(() => []),
        client.request<IpamAllocationItem[]>('/api/v1/ipam/allocations').catch(() => []),
        client.request<ProvisioningJobItem[]>('/api/v1/network/provisioning-jobs').catch(() => []),
      ]);
      const brList = Array.isArray(brData) ? brData : [];
      const popList = Array.isArray(popData) ? popData : [];
      const odcList = Array.isArray(odcData) ? odcData : [];
      setBranches(brList);
      setPops(popList);
      setDevices(Array.isArray(devData) ? devData : []);
      setOdcs(odcList);
      setOdps(Array.isArray(odpData) ? odpData : []);
      setPrefixes(Array.isArray(pfxData) ? pfxData : []);
      setAllocations(Array.isArray(allocData) ? allocData : []);
      setProvisioningJobs(Array.isArray(jobData) ? jobData : []);

      if (brList.length > 0 && !branchId) {
        setBranchId(brList[0].id);
      }
      if (popList.length > 0) {
        if (!devPopId) setDevPopId(popList[0].id);
        if (!odcPopId) setOdcPopId(popList[0].id);
      }
      if (odcList.length > 0 && !odpOdcId) {
        setOdpOdcId(odcList[0].id);
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Gagal memuat data topologi & IPAM');
    }
  }, [client, branchId, devPopId, odcPopId, odpOdcId]);

  useEffect(() => {
    void loadAll();
  }, [loadAll]);

  const onCreatePop = async (e: React.FormEvent) => {
    e.preventDefault();
    setError(null);
    setMessage(null);
    try {
      const targetBranch = branchId || branches[0]?.id || '';
      await client.request('/api/v1/network/pops', {
        method: 'POST',
        body: JSON.stringify({
          branch_id: targetBranch,
          code: popCode,
          name: popName,
        }),
      });
      setPopCode('');
      setPopName('');
      setMessage('POP berhasil ditambahkan');
      await loadAll();
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Gagal menambah POP');
    }
  };

  const onCreateDevice = async (e: React.FormEvent) => {
    e.preventDefault();
    setError(null);
    setMessage(null);
    try {
      await client.request('/api/v1/network/devices', {
        method: 'POST',
        body: JSON.stringify({
          pop_id: devPopId || pops[0]?.id,
          code: devCode,
          name: devName,
          role: devRole,
          vendor: devVendor,
          management_ip: devMgmtIp,
        }),
      });
      setDevCode('');
      setDevName('');
      setDevMgmtIp('');
      setMessage('Perangkat jaringan berhasil ditambahkan');
      await loadAll();
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Gagal menambah perangkat');
    }
  };

  const onCreateOdc = async (e: React.FormEvent) => {
    e.preventDefault();
    setError(null);
    setMessage(null);
    try {
      await client.request('/api/v1/network/odcs', {
        method: 'POST',
        body: JSON.stringify({
          pop_id: odcPopId || pops[0]?.id,
          code: odcCode,
          name: odcName,
          splitter_ratio: '1:4',
        }),
      });
      setOdcCode('');
      setOdcName('');
      setMessage('ODC berhasil ditambahkan');
      await loadAll();
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Gagal menambah ODC');
    }
  };

  const onCreateOdp = async (e: React.FormEvent) => {
    e.preventDefault();
    setError(null);
    setMessage(null);
    try {
      await client.request('/api/v1/network/odps', {
        method: 'POST',
        body: JSON.stringify({
          odc_id: odpOdcId || odcs[0]?.id,
          code: odpCode,
          name: odpName,
          splitter_ratio: odpSplitter,
        }),
      });
      setOdpCode('');
      setOdpName('');
      setMessage('ODP berhasil ditambahkan');
      await loadAll();
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Gagal menambah ODP');
    }
  };

  const onCreatePrefix = async (e: React.FormEvent) => {
    e.preventDefault();
    setError(null);
    setMessage(null);
    try {
      const targetBranch = branchId || branches[0]?.id || '';
      await client.request('/api/v1/ipam/prefixes', {
        method: 'POST',
        body: JSON.stringify({
          branch_id: targetBranch,
          name: pfxPoolName || pfxCidr,
          prefix: pfxCidr,
          purpose: pfxPurpose,
          pool_name: pfxPoolName || null,
          gateway: pfxGateway || null,
        }),
      });
      setPfxCidr('');
      setPfxPoolName('');
      setPfxGateway('');
      setMessage('Subnet IPAM berhasil ditambahkan');
      await loadAll();
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Gagal menambah subnet IPAM');
    }
  };

  const onReleaseAllocation = async (id: string) => {
    setError(null);
    setMessage(null);
    try {
      await client.request(`/api/v1/ipam/allocations/${id}/release`, { method: 'POST' });
      setMessage('Alokasi IPAM berhasil dilepas');
      await loadAll();
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Gagal melepas alokasi IPAM');
    }
  };

  const onManualRetryJob = async (id: string) => {
    setError(null);
    setMessage(null);
    try {
      await client.request(`/api/v1/network/provisioning-jobs/${id}/retry`, { method: 'POST' });
      setMessage('Job provisioning dijadwalkan ulang untuk retry');
      await loadAll();
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Gagal memicu retry manual');
    }
  };

  return (
    <div style={{ display: 'grid', gap: 16 }}>
      <section className="card">
        <h2>Topologi Jaringan &amp; IPAM</h2>
        <p>
          Inventori hierarki aktif/pasif (POP → BRAS/OLT → ODC → ODP) serta manajemen prefix/subnet
          IPv4 &amp; IPv6 PD berbasis PostgreSQL INET/CIDR.
        </p>
        {message && <div className="status-banner">{message}</div>}
        {error && <div className="error-banner">{error}</div>}
      </section>

      <section className="card">
        <h3>1. POP (Point of Presence)</h3>
        {canWriteNetwork && (
          <form className="form-grid" onSubmit={onCreatePop} style={{ marginBottom: 12 }}>
            <div className="field">
              <label htmlFor="pop-branch">Cabang</label>
              <select
                id="pop-branch"
                value={branchId}
                onChange={(e) => setBranchId(e.target.value)}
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
                onChange={(e) => setPopCode(e.target.value)}
                placeholder="POP-JKT-01"
                required
              />
            </div>
            <div className="field">
              <label htmlFor="pop-name">Nama POP</label>
              <input
                id="pop-name"
                value={popName}
                onChange={(e) => setPopName(e.target.value)}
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

      <section className="card">
        <h3>2. Perangkat Aktif (BRAS / OLT) &amp; Jaringan Pasif (ODC → ODP)</h3>
        {canWriteNetwork && pops.length > 0 && (
          <form className="form-grid" onSubmit={onCreateDevice} style={{ marginBottom: 12 }}>
            <div className="field">
              <label htmlFor="dev-pop">POP</label>
              <select id="dev-pop" value={devPopId} onChange={(e) => setDevPopId(e.target.value)}>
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
                onChange={(e) => setDevCode(e.target.value)}
                placeholder="OLT-JKT-01"
                required
              />
            </div>
            <div className="field">
              <label htmlFor="dev-name">Nama Perangkat</label>
              <input
                id="dev-name"
                value={devName}
                onChange={(e) => setDevName(e.target.value)}
                placeholder="OLT ZTE C320"
                required
              />
            </div>
            <div className="field">
              <label htmlFor="dev-role">Peran</label>
              <select id="dev-role" value={devRole} onChange={(e) => setDevRole(e.target.value)}>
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
                onChange={(e) => setDevVendor(e.target.value)}
                required
              />
            </div>
            <div className="field">
              <label htmlFor="dev-ip">Management IP</label>
              <input
                id="dev-ip"
                value={devMgmtIp}
                onChange={(e) => setDevMgmtIp(e.target.value)}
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
                onChange={(e) => setOdcCode(e.target.value)}
                placeholder="ODC-JKT-01"
                required
              />
            </div>
            <div className="field">
              <label htmlFor="odc-name">Nama ODC</label>
              <input
                id="odc-name"
                value={odcName}
                onChange={(e) => setOdcName(e.target.value)}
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
              <select id="odp-odc" value={odpOdcId} onChange={(e) => setOdpOdcId(e.target.value)}>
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
                onChange={(e) => setOdpCode(e.target.value)}
                placeholder="ODP-JKT-01-01"
                required
              />
            </div>
            <div className="field">
              <label htmlFor="odp-name">Nama ODP</label>
              <input
                id="odp-name"
                value={odpName}
                onChange={(e) => setOdpName(e.target.value)}
                placeholder="ODP Melati 01"
                required
              />
            </div>
            <div className="field">
              <label htmlFor="odp-splitter">Rasio Splitter</label>
              <select
                id="odp-splitter"
                value={odpSplitter}
                onChange={(e) => setOdpSplitter(e.target.value)}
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

      <section className="card">
        <h3>3. IPAM Subnet, Pool Dinamis &amp; Alokasi IPv4 / IPv6 PD</h3>
        {canWriteIpam && (
          <form className="form-grid" onSubmit={onCreatePrefix} style={{ marginBottom: 12 }}>
            <div className="field">
              <label htmlFor="ipam-cidr">Prefix CIDR</label>
              <input
                id="ipam-cidr"
                value={pfxCidr}
                onChange={(e) => setPfxCidr(e.target.value)}
                placeholder="103.10.20.0/24"
                required
              />
            </div>
            <div className="field">
              <label htmlFor="ipam-pool">Nama Pool</label>
              <input
                id="ipam-pool"
                value={pfxPoolName}
                onChange={(e) => setPfxPoolName(e.target.value)}
                placeholder="POOL-JKT-STATIC"
                required
              />
            </div>
            <div className="field">
              <label htmlFor="ipam-purpose">Peruntukan</label>
              <select
                id="ipam-purpose"
                value={pfxPurpose}
                onChange={(e) => setPfxPurpose(e.target.value)}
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
                onChange={(e) => setPfxGateway(e.target.value)}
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
                        onClick={() => void onReleaseAllocation(a.id)}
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

      <section className="card">
        <h3>4. Antrean Provisioning &amp; RADIUS CoA / Disconnect</h3>
        <table className="data-table">
          <thead>
            <tr>
              <th>Event</th>
              <th>Username</th>
              <th>NAS / Strategi</th>
              <th>Status</th>
              <th>Percobaan</th>
              <th>Respons NAS</th>
              {canExecuteCoa && <th>Aksi</th>}
            </tr>
          </thead>
          <tbody>
            {provisioningJobs.map((j) => (
              <tr key={j.id}>
                <td>{j.event_type}</td>
                <td>{j.username}</td>
                <td>
                  {j.nas_ip} ({j.strategy.toUpperCase()})
                </td>
                <td>{j.status}</td>
                <td>
                  {j.attempts}/{j.max_attempts}
                </td>
                <td>
                  {j.nas_response_code
                    ? `${j.nas_response_code}${j.nas_response_message ? `: ${j.nas_response_message}` : ''}`
                    : (j.last_error ?? '-')}
                </td>
                {canExecuteCoa && (
                  <td>
                    {(j.status === 'failed' || j.status === 'retrying') && (
                      <button
                        type="button"
                        className="btn-secondary"
                        onClick={() => void onManualRetryJob(j.id)}
                      >
                        Retry Manual
                      </button>
                    )}
                  </td>
                )}
              </tr>
            ))}
          </tbody>
        </table>
      </section>
    </div>
  );
}
