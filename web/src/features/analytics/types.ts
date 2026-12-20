import type { components } from '../../api/schema';

export type BranchOption = components['schemas']['BranchOptionSchema'];
export type SegmentKpiBreakdown = components['schemas']['SegmentKpiBreakdownSchema'];
export type BranchKpiBreakdown = components['schemas']['BranchKpiBreakdownSchema'];
export type ExecutiveKpiReport = components['schemas']['ExecutiveKpiReportSchema'];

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
