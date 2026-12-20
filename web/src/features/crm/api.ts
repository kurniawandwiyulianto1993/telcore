import type { TelcoreApiClient } from '../../api/client';
import type { CrmLeadRecord, OdpCoverageCandidate } from './types';

export async function listLeads(client: TelcoreApiClient): Promise<CrmLeadRecord[]> {
  return client.request<CrmLeadRecord[]>('/api/v1/crm/leads');
}

export async function createLead(
  client: TelcoreApiClient,
  payload: {
    full_name: string;
    customer_type: string;
    phone: string;
    email?: string;
    installation_address: string;
    branch_id: string;
    channel: string;
  },
): Promise<CrmLeadRecord> {
  return client.request<CrmLeadRecord>('/api/v1/crm/leads', {
    method: 'POST',
    body: JSON.stringify(payload),
  });
}

export async function checkOdpCoverage(
  client: TelcoreApiClient,
  params: { latitude: string; longitude: string; radius_meters?: string },
): Promise<OdpCoverageCandidate[]> {
  const qs = new URLSearchParams({
    latitude: params.latitude,
    longitude: params.longitude,
  });
  if (params.radius_meters) {
    qs.set('radius_meters', params.radius_meters);
  }
  return client.request<OdpCoverageCandidate[]>(`/api/v1/crm/coverage/odp?${qs.toString()}`);
}

export async function transitionLead(
  client: TelcoreApiClient,
  leadId: string,
  status: string,
): Promise<CrmLeadRecord> {
  return client.request<CrmLeadRecord>(`/api/v1/crm/leads/${leadId}/transition`, {
    method: 'POST',
    body: JSON.stringify({ status }),
  });
}

export async function convertLead(
  client: TelcoreApiClient,
  leadId: string,
  payload: { package_id?: string },
): Promise<unknown> {
  return client.request(`/api/v1/crm/leads/${leadId}/convert`, {
    method: 'POST',
    body: JSON.stringify(payload),
  });
}
