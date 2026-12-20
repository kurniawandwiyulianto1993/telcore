export interface BranchRecord {
  id: string;
  code: string;
  name: string;
}

export interface CustomerRecord {
  id: string;
  customer_code: string;
  customer_type: string;
  full_name: string;
  email: string;
  phone: string;
  billing_address: string;
}

export interface PackageRecord {
  id: string;
  code: string;
  name: string;
  mrc_amount: string;
}
