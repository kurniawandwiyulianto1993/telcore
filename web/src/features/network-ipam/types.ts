export interface BranchItem {
  id: string;
  code: string;
  name: string;
}

export interface PopItem {
  id: string;
  branch_id: string;
  code: string;
  name: string;
  latitude?: string | null;
  longitude?: string | null;
  is_active: boolean;
}

export interface DeviceItem {
  id: string;
  pop_id: string;
  code: string;
  name: string;
  role: string;
  vendor: string;
  management_ip: string;
  credential_secret_id?: string | null;
}

export interface OdcItem {
  id: string;
  pop_id: string;
  code: string;
  name: string;
  splitter_ratio: string;
  port_capacity: number;
}

export interface OdpItem {
  id: string;
  odc_id: string;
  code: string;
  name: string;
  splitter_ratio: string;
  port_capacity: number;
  latitude?: string | null;
  longitude?: string | null;
}

export interface IpamPrefixItem {
  id: string;
  branch_id: string;
  name: string;
  prefix: string;
  ip_version: number;
  purpose: string;
  pool_name?: string | null;
  gateway?: string | null;
}

export interface IpamAllocationItem {
  id: string;
  prefix_id: string;
  subscription_id: string;
  allocated_cidr: string;
  allocation_kind: string;
  status: string;
}

export interface ProvisioningJobItem {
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
