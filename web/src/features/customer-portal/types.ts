import type { components } from '../../api/schema';

export type PortalCustomerProfile = components['schemas']['PortalCustomerProfileSchema'];
export type PortalSubscriptionStatus = components['schemas']['PortalSubscriptionStatusSchema'];
export type PortalOverview = components['schemas']['PortalOverviewSchema'];
export type PortalInvoice = components['schemas']['PortalInvoiceSummarySchema'];
export type PortalPaymentIntent = components['schemas']['PortalPaymentIntentSchema'];
export type PortalTicket = components['schemas']['PortalTicketSummarySchema'];
export type PortalUpgradeOption = components['schemas']['PortalUpgradePackageOptionSchema'];

export type PortalTab = 'connection' | 'invoices' | 'tickets' | 'upgrade';
