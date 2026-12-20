export interface WorkOrderRecord {
  id: string;
  wo_number: string;
  wo_kind: 'psb' | 'incident_replacement' | 'maintenance' | string;
  status: string;
  branch_id?: string | null;
  ticket_id?: string | null;
  subscription_id: string;
  assigned_technician_id: string;
  team_id?: string | null;
  scheduled_at: string;
  accepted_at?: string | null;
  checked_in_at?: string | null;
  checkin_latitude?: number | null;
  checkin_longitude?: number | null;
  optical_rx_dbm?: string | number | null;
  optical_signal_quality?: string | null;
  installed_device_id?: string | null;
  replaced_device_id?: string | null;
  odp_id?: string | null;
  odp_port_number?: number | null;
  first_invoice_id?: string | null;
  baa_signer_name?: string | null;
  baa_signature_data?: string | null;
  installation_photo_keys: string[];
  notes?: string | null;
  completed_at?: string | null;
}

export interface PsbCompletionOutcome {
  work_order: WorkOrderRecord;
  subscription_status: string;
  installed_device_id: string;
  installed_serial_number: string;
  odp_assignment_id: string;
  first_invoice_id: string;
  first_invoice_number: string;
  first_invoice_total: string | number;
  provisioning_outbox_id: string;
}

export interface IncidentReplacementOutcome {
  work_order: WorkOrderRecord;
  old_device_id: string;
  old_device_status: string;
  new_device_id: string;
  new_device_status: string;
  provisioning_outbox_id: string;
}

export interface MaterialUsagePayload {
  warehouse_id: string;
  item_id: string;
  quantity: string;
}
