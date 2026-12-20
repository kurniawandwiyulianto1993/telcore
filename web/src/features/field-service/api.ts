import type { TelcoreApiClient } from '../../api/client';
import type {
  IncidentReplacementOutcome,
  MaterialUsagePayload,
  PsbCompletionOutcome,
  WorkOrderRecord,
} from './types';

export async function fetchWorkOrders(
  client: TelcoreApiClient,
  statusFilter: string,
  kindFilter: string,
): Promise<WorkOrderRecord[]> {
  const params = new URLSearchParams();
  if (statusFilter) params.set('status', statusFilter);
  if (kindFilter) params.set('wo_kind', kindFilter);
  const qs = params.toString();
  const url = qs ? `/api/v1/field-service/work-orders?${qs}` : '/api/v1/field-service/work-orders';
  const data = await client.request<WorkOrderRecord[]>(url);
  return Array.isArray(data) ? data : [];
}

export function acceptWorkOrder(client: TelcoreApiClient, id: string): Promise<WorkOrderRecord> {
  return client.request<WorkOrderRecord>(`/api/v1/field-service/work-orders/${id}/accept`, {
    method: 'POST',
  });
}

export function checkinWorkOrder(
  client: TelcoreApiClient,
  id: string,
  latitude: number,
  longitude: number,
): Promise<WorkOrderRecord> {
  return client.request<WorkOrderRecord>(`/api/v1/field-service/work-orders/${id}/checkin`, {
    method: 'POST',
    body: JSON.stringify({ latitude, longitude }),
  });
}

export function completePsbWorkOrder(
  client: TelcoreApiClient,
  id: string,
  payload: {
    cpe_serial_number: string;
    odp_id: string;
    odp_port_number: number;
    optical_rx_dbm: string;
    materials: MaterialUsagePayload[];
    installation_photo_keys: string[];
    baa_signer_name: string;
    baa_signature_data: string;
    notes?: string;
  },
): Promise<PsbCompletionOutcome> {
  return client.request<PsbCompletionOutcome>(
    `/api/v1/field-service/work-orders/${id}/complete-psb`,
    {
      method: 'POST',
      body: JSON.stringify(payload),
    },
  );
}

export function completeReplacementWorkOrder(
  client: TelcoreApiClient,
  id: string,
  payload: {
    old_cpe_serial_number: string;
    new_cpe_serial_number: string;
    optical_rx_dbm: string;
    materials: MaterialUsagePayload[];
    installation_photo_keys: string[];
    notes?: string;
  },
): Promise<IncidentReplacementOutcome> {
  return client.request<IncidentReplacementOutcome>(
    `/api/v1/field-service/work-orders/${id}/complete-replacement`,
    {
      method: 'POST',
      body: JSON.stringify(payload),
    },
  );
}
