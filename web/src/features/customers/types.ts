import type { components } from '../../api/schema';

export type BranchRecord = components['schemas']['BranchOptionSchema'];
export type CustomerRecord = Pick<
  components['schemas']['CustomerRecordSchema'],
  'id' | 'customer_code' | 'customer_type' | 'full_name' | 'email' | 'phone' | 'billing_address'
>;
export type PackageRecord = Pick<
  components['schemas']['ServicePackageRecordSchema'],
  'id' | 'code' | 'name' | 'mrc_amount'
>;
