import type { TelcoreApiClient } from '../../api/client';
import type {
  PortalInvoice,
  PortalOverview,
  PortalPaymentIntent,
  PortalTicket,
  PortalUpgradeOption,
} from './types';

export interface PortalSnapshot {
  overview: PortalOverview;
  invoices: PortalInvoice[];
  tickets: PortalTicket[];
  upgradeOptions: PortalUpgradeOption[];
  firstSubscriptionId: string;
}

export async function fetchPortalSnapshot(client: TelcoreApiClient): Promise<PortalSnapshot> {
  const [overview, invRes, tktRes] = await Promise.all([
    client.request<PortalOverview>('/api/v1/portal/overview'),
    client.request<{ items: PortalInvoice[] }>('/api/v1/portal/invoices'),
    client.request<{ items: PortalTicket[] }>('/api/v1/portal/tickets'),
  ]);

  let upgradeOptions: PortalUpgradeOption[] = [];
  const firstSubscriptionId = overview.subscriptions[0]?.id ?? '';
  if (firstSubscriptionId) {
    const upgRes = await client.request<{ items: PortalUpgradeOption[] }>(
      `/api/v1/portal/subscriptions/${firstSubscriptionId}/upgrade-options`,
    );
    upgradeOptions = upgRes.items;
  }

  return {
    overview,
    invoices: invRes.items,
    tickets: tktRes.items,
    upgradeOptions,
    firstSubscriptionId,
  };
}

export function createPortalPaymentIntent(
  client: TelcoreApiClient,
  invoiceId: string,
  channel: string,
): Promise<PortalPaymentIntent> {
  return client.request<PortalPaymentIntent>(`/api/v1/portal/invoices/${invoiceId}/pay`, {
    method: 'POST',
    body: JSON.stringify({ channel }),
  });
}

export function downloadPortalInvoicePdf(
  client: TelcoreApiClient,
  invoiceId: string,
): Promise<Blob> {
  return client.downloadBlob(`/api/v1/portal/invoices/${invoiceId}/pdf`);
}

export function createPortalTicket(
  client: TelcoreApiClient,
  payload: {
    category: string;
    subject: string;
    description: string;
    subscription_id?: string;
  },
): Promise<PortalTicket> {
  return client.request<PortalTicket>('/api/v1/portal/tickets', {
    method: 'POST',
    body: JSON.stringify(payload),
  });
}

export function requestPortalUpgrade(
  client: TelcoreApiClient,
  subscriptionId: string,
  targetPackageId: string,
  reason: string,
): Promise<unknown> {
  return client.request(`/api/v1/portal/subscriptions/${subscriptionId}/upgrade`, {
    method: 'POST',
    body: JSON.stringify({
      target_package_id: targetPackageId,
      effective_mode: 'next_cycle',
      reason: reason || 'Pengajuan upgrade mandiri melalui Portal Pelanggan',
    }),
  });
}
