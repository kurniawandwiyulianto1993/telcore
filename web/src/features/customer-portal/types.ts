export interface PortalCustomerProfile {
  id: string;
  customer_code: string;
  customer_type: string;
  full_name: string;
  company_name?: string | null;
  phone: string;
  email?: string | null;
  billing_address: string;
}

export interface PortalSubscriptionStatus {
  id: string;
  subscription_code: string;
  status: string;
  connection_state: string;
  package_id: string;
  package_code: string;
  package_name: string;
  download_mbps: number;
  upload_mbps: number;
  mrc_amount: string;
  site_label: string;
  installation_address: string;
  odp_code?: string | null;
  odp_port?: number | null;
  latest_rx_dbm?: string | null;
  optical_health?: string | null;
}

export interface PortalOverview {
  customer: PortalCustomerProfile;
  subscriptions: PortalSubscriptionStatus[];
  unpaid_invoice_count: number;
  total_outstanding_amount: string;
  open_ticket_count: number;
}

export interface PortalInvoice {
  id: string;
  invoice_number: string;
  subscription_code: string;
  period_start: string;
  period_end: string;
  due_date: string;
  total_amount: string;
  status: string;
}

export interface PortalPaymentIntent {
  id: string;
  invoice_id: string;
  invoice_number: string;
  channel: string;
  payment_code: string;
  qris_payload?: string | null;
  amount_due: string;
  instructions: string;
  expires_at: string;
}

export interface PortalTicket {
  id: string;
  ticket_number: string;
  category: string;
  subject: string;
  description: string;
  status: string;
  priority: string;
  created_at: string;
}

export interface PortalUpgradeOption {
  id: string;
  code: string;
  name: string;
  download_mbps: number;
  upload_mbps: number;
  mrc_amount: string;
  sla_tier: string;
  price_delta: string;
}

export type PortalTab = 'connection' | 'invoices' | 'tickets' | 'upgrade';
