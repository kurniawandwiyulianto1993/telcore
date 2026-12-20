import type { components } from '../../api/schema';

export type BranchItem = components['schemas']['BranchOptionSchema'];
export type PopItem = components['schemas']['NetworkPopSchema'];
export type DeviceItem = components['schemas']['NetworkDeviceSchema'];
export type OdcItem = components['schemas']['OdcCabinetSchema'];
export type OdpItem = components['schemas']['OdpBoxSchema'];
export type IpamPrefixItem = components['schemas']['IpamPrefixSchema'];
export type IpamAllocationItem = components['schemas']['IpamAllocationSchema'];
export type ProvisioningJobItem = components['schemas']['ProvisioningJobSchema'];

export interface NetworkIpamSnapshot {
  branches: BranchItem[];
  pops: PopItem[];
  devices: DeviceItem[];
  odcs: OdcItem[];
  odps: OdpItem[];
  prefixes: IpamPrefixItem[];
  allocations: IpamAllocationItem[];
  provisioningJobs: ProvisioningJobItem[];
}
