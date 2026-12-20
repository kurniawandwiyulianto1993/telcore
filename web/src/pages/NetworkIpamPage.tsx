import type React from 'react';
import { useCallback, useEffect, useState } from 'react';
import { useAuth } from '../auth/AuthContext';
import { DevicesAndPassiveSection } from '../features/network-ipam/DevicesAndPassiveSection';
import { IpamSection } from '../features/network-ipam/IpamSection';
import { PopSection } from '../features/network-ipam/PopSection';
import { ProvisioningJobsSection } from '../features/network-ipam/ProvisioningJobsSection';
import {
  createIpamPrefix,
  createNetworkDevice,
  createOdc,
  createOdp,
  createPop,
  fetchNetworkIpamSnapshot,
  releaseIpamAllocation,
  retryProvisioningJob,
} from '../features/network-ipam/api';
import type {
  BranchItem,
  DeviceItem,
  IpamAllocationItem,
  IpamPrefixItem,
  OdcItem,
  OdpItem,
  PopItem,
  ProvisioningJobItem,
} from '../features/network-ipam/types';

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
      const snap = await fetchNetworkIpamSnapshot(client);
      setBranches(snap.branches);
      setPops(snap.pops);
      setDevices(snap.devices);
      setOdcs(snap.odcs);
      setOdps(snap.odps);
      setPrefixes(snap.prefixes);
      setAllocations(snap.allocations);
      setProvisioningJobs(snap.provisioningJobs);

      if (snap.branches.length > 0 && !branchId) setBranchId(snap.branches[0].id);
      if (snap.pops.length > 0) {
        if (!devPopId) setDevPopId(snap.pops[0].id);
        if (!odcPopId) setOdcPopId(snap.pops[0].id);
      }
      if (snap.odcs.length > 0 && !odpOdcId) setOdpOdcId(snap.odcs[0].id);
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Gagal memuat data topologi & IPAM');
    }
  }, [client, branchId, devPopId, odcPopId, odpOdcId]);

  useEffect(() => {
    void loadAll();
  }, [loadAll]);

  const runMutation = async (fn: () => Promise<unknown>, okMsg: string, errMsg: string) => {
    setError(null);
    setMessage(null);
    try {
      await fn();
      setMessage(okMsg);
      await loadAll();
    } catch (err) {
      setError(err instanceof Error ? err.message : errMsg);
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

      <PopSection
        canWriteNetwork={canWriteNetwork}
        branches={branches}
        pops={pops}
        branchId={branchId}
        popCode={popCode}
        popName={popName}
        onBranchChange={setBranchId}
        onPopCodeChange={setPopCode}
        onPopNameChange={setPopName}
        onCreatePop={(e) => {
          e.preventDefault();
          void runMutation(
            async () => {
              await createPop(client, {
                branch_id: branchId || branches[0]?.id || '',
                code: popCode,
                name: popName,
              });
              setPopCode('');
              setPopName('');
            },
            'POP berhasil ditambahkan',
            'Gagal menambah POP',
          );
        }}
      />

      <DevicesAndPassiveSection
        canWriteNetwork={canWriteNetwork}
        pops={pops}
        devices={devices}
        odcs={odcs}
        odps={odps}
        devPopId={devPopId}
        devCode={devCode}
        devName={devName}
        devRole={devRole}
        devVendor={devVendor}
        devMgmtIp={devMgmtIp}
        odcCode={odcCode}
        odcName={odcName}
        odpOdcId={odpOdcId}
        odpCode={odpCode}
        odpName={odpName}
        odpSplitter={odpSplitter}
        onChange={{
          devPopId: setDevPopId,
          devCode: setDevCode,
          devName: setDevName,
          devRole: setDevRole,
          devVendor: setDevVendor,
          devMgmtIp: setDevMgmtIp,
          odcCode: setOdcCode,
          odcName: setOdcName,
          odpOdcId: setOdpOdcId,
          odpCode: setOdpCode,
          odpName: setOdpName,
          odpSplitter: setOdpSplitter,
        }}
        onCreateDevice={(e) => {
          e.preventDefault();
          void runMutation(
            async () => {
              await createNetworkDevice(client, {
                pop_id: devPopId || pops[0]?.id,
                code: devCode,
                name: devName,
                role: devRole,
                vendor: devVendor,
                management_ip: devMgmtIp,
              });
              setDevCode('');
              setDevName('');
              setDevMgmtIp('');
            },
            'Perangkat jaringan berhasil ditambahkan',
            'Gagal menambah perangkat',
          );
        }}
        onCreateOdc={(e) => {
          e.preventDefault();
          void runMutation(
            async () => {
              await createOdc(client, {
                pop_id: odcPopId || pops[0]?.id,
                code: odcCode,
                name: odcName,
                splitter_ratio: '1:4',
              });
              setOdcCode('');
              setOdcName('');
            },
            'ODC berhasil ditambahkan',
            'Gagal menambah ODC',
          );
        }}
        onCreateOdp={(e) => {
          e.preventDefault();
          void runMutation(
            async () => {
              await createOdp(client, {
                odc_id: odpOdcId || odcs[0]?.id,
                code: odpCode,
                name: odpName,
                splitter_ratio: odpSplitter,
              });
              setOdpCode('');
              setOdpName('');
            },
            'ODP berhasil ditambahkan',
            'Gagal menambah ODP',
          );
        }}
      />

      <IpamSection
        canWriteIpam={canWriteIpam}
        prefixes={prefixes}
        allocations={allocations}
        pfxCidr={pfxCidr}
        pfxPoolName={pfxPoolName}
        pfxPurpose={pfxPurpose}
        pfxGateway={pfxGateway}
        onChange={{
          pfxCidr: setPfxCidr,
          pfxPoolName: setPfxPoolName,
          pfxPurpose: setPfxPurpose,
          pfxGateway: setPfxGateway,
        }}
        onCreatePrefix={(e) => {
          e.preventDefault();
          void runMutation(
            async () => {
              await createIpamPrefix(client, {
                branch_id: branchId || branches[0]?.id || '',
                name: pfxPoolName || pfxCidr,
                prefix: pfxCidr,
                purpose: pfxPurpose,
                pool_name: pfxPoolName || null,
                gateway: pfxGateway || null,
              });
              setPfxCidr('');
              setPfxPoolName('');
              setPfxGateway('');
            },
            'Subnet IPAM berhasil ditambahkan',
            'Gagal menambah subnet IPAM',
          );
        }}
        onReleaseAllocation={(id) =>
          void runMutation(
            () => releaseIpamAllocation(client, id),
            'Alokasi IPAM berhasil dilepas',
            'Gagal melepas alokasi IPAM',
          )
        }
      />

      <ProvisioningJobsSection
        canExecuteCoa={canExecuteCoa}
        provisioningJobs={provisioningJobs}
        onManualRetryJob={(id) =>
          void runMutation(
            () => retryProvisioningJob(client, id),
            'Job provisioning dijadwalkan ulang untuk retry',
            'Gagal memicu retry manual',
          )
        }
      />
    </div>
  );
}
