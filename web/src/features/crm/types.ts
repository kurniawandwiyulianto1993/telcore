export interface OdpCoverageCandidate {
  odp_id: string;
  code: string;
  name: string;
  splitter_ratio: string;
  port_capacity: number;
  used_ports: number;
  available_ports: number;
  straight_line_meters: number;
  estimated_cable_meters: number;
}

export interface CrmLeadRecord {
  id: string;
  lead_code: string;
  full_name: string;
  company_name?: string | null;
  customer_type: string;
  phone: string;
  email?: string | null;
  installation_address: string;
  branch_id: string;
  channel: string;
  status: string;
  nearest_odp_id?: string | null;
  estimated_cable_meters?: number | null;
  converted_customer_id?: string | null;
}
