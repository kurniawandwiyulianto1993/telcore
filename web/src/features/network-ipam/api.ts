import type { TelcoreApiClient } from '../../api/client';
import type {
  BranchItem,
  DeviceItem,
  IpamAllocationItem,
  IpamPrefixItem,
  NetworkIpamSnapshot,
  OdcItem,
  OdpItem,
  PopItem,
  ProvisioningJobItem,
} from './types';

export async function fetchNetworkIpamSnapshot(
  client: TelcoreApiClient,
): Promise<NetworkIpamSnapshot> {
  const [brData, popData, devData, odcData, odpData, pfxData, allocData, jobData] =
    await Promise.all([
      client.request<BranchItem[]>('/api/v1/branches').catch(() => []),
      client.request<PopItem[]>('/api/v1/network/pops').catch(() => []),
      client.request<DeviceItem[]>('/api/v1/network/devices').catch(() => []),
      client.request<OdcItem[]>('/api/v1/network/odcs').catch(() => []),
      client.request<OdpItem[]>('/api/v1/network/odps').catch(() => []),
      client.request<IpamPrefixItem[]>('/api/v1/ipam/prefixes').catch(() => []),
      client.request<IpamAllocationItem[]>('/api/v1/ipam/allocations').catch(() => []),
      client.request<ProvisioningJobItem[]>('/api/v1/network/provisioning-jobs').catch(() => []),
    ]);

  return {
    branches: Array.isArray(brData) ? brData : [],
    pops: Array.isArray(popData) ? popData : [],
    devices: Array.isArray(devData) ? devData : [],
    odcs: Array.isArray(odcData) ? odcData : [],
    odps: Array.isArray(odpData) ? odpData : [],
    prefixes: Array.isArray(pfxData) ? pfxData : [],
    allocations: Array.isArray(allocData) ? allocData : [],
    provisioningJobs: Array.isArray(jobData) ? jobData : [],
  };
}

export function createPop(
  client: TelcoreApiClient,
  payload: { branch_id: string; code: string; name: string },
): Promise<unknown> {
  return client.request('/api/v1/network/pops', {
    method: 'POST',
    body: JSON.stringify(payload),
  });
}

export function createNetworkDevice(
  client: TelcoreApiClient,
  payload: {
    pop_id?: string;
    code: string;
    name: string;
    role: string;
    vendor: string;
    management_ip: string;
  },
): Promise<unknown> {
  return client.request('/api/v1/network/devices', {
    method: 'POST',
    body: JSON.stringify(payload),
  });
}

export function createOdc(
  client: TelcoreApiClient,
  payload: { pop_id?: string; code: string; name: string; splitter_ratio: string },
): Promise<unknown> {
  return client.request('/api/v1/network/odcs', {
    method: 'POST',
    body: JSON.stringify(payload),
  });
}

export function createOdp(
  client: TelcoreApiClient,
  payload: { odc_id?: string; code: string; name: string; splitter_ratio: string },
): Promise<unknown> {
  return client.request('/api/v1/network/odps', {
    method: 'POST',
    body: JSON.stringify(payload),
  });
}

export function createIpamPrefix(
  client: TelcoreApiClient,
  payload: {
    branch_id: string;
    name: string;
    prefix: string;
    purpose: string;
    pool_name: string | null;
    gateway: string | null;
  },
): Promise<unknown> {
  return client.request('/api/v1/ipam/prefixes', {
    method: 'POST',
    body: JSON.stringify(payload),
  });
}

export function releaseIpamAllocation(client: TelcoreApiClient, id: string): Promise<unknown> {
  return client.request(`/api/v1/ipam/allocations/${id}/release`, { method: 'POST' });
}

export function retryProvisioningJob(client: TelcoreApiClient, id: string): Promise<unknown> {
  return client.request(`/api/v1/network/provisioning-jobs/${id}/retry`, { method: 'POST' });
}
