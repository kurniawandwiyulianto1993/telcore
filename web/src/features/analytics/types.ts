export interface BranchOption {
  id: string;
  code: string;
  name: string;
}

export interface SegmentKpiBreakdown {
  segment: string;
  active_customers: number;
  active_subscriptions: number;
  mrr: string;
  arpu: string;
  total_invoiced: string;
  total_collected: string;
  collection_ratio_percent: string;
}

export interface BranchKpiBreakdown {
  branch_id: string;
  branch_code: string;
  branch_name: string;
  active_customers: number;
  active_subscriptions: number;
  mrr: string;
  total_invoiced: string;
  total_collected: string;
  collection_ratio_percent: string;
  total_tickets: number;
  sla_compliance_percent: string;
}

export interface ExecutiveKpiReport {
  period_start: string;
  period_end: string;
  branch_id?: string | null;
  customer_segment: string;
  currency: string;
  mrr: string;
  active_customers: number;
  active_subscriptions: number;
  arpu: string;
  new_subscriptions: number;
  churned_subscriptions: number;
  net_subscription_growth: number;
  churn_rate_percent: string;
  total_invoiced: string;
  total_collected: string;
  subledger_ar_billed: string;
  subledger_settled_payments: string;
  collection_ratio_percent: string;
  total_tickets: number;
  sla_compliant_tickets: number;
  sla_breached_tickets: number;
  sla_compliance_percent: string;
  segment_breakdown: SegmentKpiBreakdown[];
  branch_breakdown: BranchKpiBreakdown[];
  query_duration_ms: number;
}

export function formatIdr(val: string | number): string {
  const num = Number(val);
  if (Number.isNaN(num)) return String(val);
  return new Intl.NumberFormat('id-ID', {
    style: 'currency',
    currency: 'IDR',
    maximumFractionDigits: 2,
  }).format(num);
}

export function clampPercent(val: string | number): number {
  const n = Number(val);
  if (Number.isNaN(n)) return 0;
  return Math.max(0, Math.min(100, n));
}
