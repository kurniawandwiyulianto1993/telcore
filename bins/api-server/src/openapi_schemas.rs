use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct BranchSummarySchema {
    pub id: String,
    pub code: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    pub is_active: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct BranchOptionSchema {
    pub id: String,
    pub code: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CustomerRecordSchema {
    pub id: String,
    pub customer_code: String,
    pub customer_type: String,
    pub full_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub company_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nik: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub npwp: Option<String>,
    pub phone: String,
    pub email: String,
    pub billing_address: String,
    pub is_active: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ServicePackageRecordSchema {
    pub id: String,
    pub code: String,
    pub name: String,
    pub download_mbps: i32,
    pub upload_mbps: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub burst_ratio: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fup_gb: Option<i32>,
    pub currency: String,
    pub otc_amount: String,
    pub mrc_amount: String,
    pub sla_tier: String,
    pub radius_profile: String,
    pub is_active: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SegmentKpiBreakdownSchema {
    pub segment: String,
    pub active_customers: i64,
    pub active_subscriptions: i64,
    pub mrr: String,
    pub arpu: String,
    pub total_invoiced: String,
    pub total_collected: String,
    pub collection_ratio_percent: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct BranchKpiBreakdownSchema {
    pub branch_id: String,
    pub branch_code: String,
    pub branch_name: String,
    pub active_customers: i64,
    pub active_subscriptions: i64,
    pub mrr: String,
    pub total_invoiced: String,
    pub total_collected: String,
    pub collection_ratio_percent: String,
    pub total_tickets: i64,
    pub sla_compliance_percent: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ExecutiveKpiReportSchema {
    pub period_start: String,
    pub period_end: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch_id: Option<String>,
    pub customer_segment: String,
    pub currency: String,
    pub mrr: String,
    pub active_customers: i64,
    pub active_subscriptions: i64,
    pub arpu: String,
    pub new_subscriptions: i64,
    pub churned_subscriptions: i64,
    pub net_subscription_growth: i64,
    pub churn_rate_percent: String,
    pub total_invoiced: String,
    pub total_collected: String,
    pub subledger_ar_billed: String,
    pub subledger_settled_payments: String,
    pub collection_ratio_percent: String,
    pub total_tickets: i64,
    pub sla_compliant_tickets: i64,
    pub sla_breached_tickets: i64,
    pub sla_compliance_percent: String,
    pub segment_breakdown: Vec<SegmentKpiBreakdownSchema>,
    pub branch_breakdown: Vec<BranchKpiBreakdownSchema>,
    pub query_duration_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PortalCustomerProfileSchema {
    pub id: String,
    pub customer_code: String,
    pub customer_type: String,
    pub full_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub company_name: Option<String>,
    pub phone: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    pub billing_address: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PortalSubscriptionStatusSchema {
    pub id: String,
    pub subscription_code: String,
    pub status: String,
    pub connection_state: String,
    pub package_id: String,
    pub package_code: String,
    pub package_name: String,
    pub download_mbps: i32,
    pub upload_mbps: i32,
    pub mrc_amount: String,
    pub site_label: String,
    pub installation_address: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub odp_code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub odp_port: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latest_rx_dbm: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub optical_health: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PortalOverviewSchema {
    pub customer: PortalCustomerProfileSchema,
    pub subscriptions: Vec<PortalSubscriptionStatusSchema>,
    pub unpaid_invoice_count: i64,
    pub total_outstanding_amount: String,
    pub open_ticket_count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PortalInvoiceSummarySchema {
    pub id: String,
    pub invoice_number: String,
    pub subscription_code: String,
    pub period_start: String,
    pub period_end: String,
    pub due_date: String,
    pub total_amount: String,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PortalPaymentIntentSchema {
    pub id: String,
    pub invoice_id: String,
    pub invoice_number: String,
    pub channel: String,
    pub payment_code: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub qris_payload: Option<String>,
    pub amount_due: String,
    pub instructions: String,
    pub expires_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PortalTicketSummarySchema {
    pub id: String,
    pub ticket_number: String,
    pub category: String,
    pub subject: String,
    pub description: String,
    pub status: String,
    pub priority: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PortalUpgradePackageOptionSchema {
    pub id: String,
    pub code: String,
    pub name: String,
    pub download_mbps: i32,
    pub upload_mbps: i32,
    pub mrc_amount: String,
    pub sla_tier: String,
    pub price_delta: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PortalInvoiceListSchema {
    pub items: Vec<PortalInvoiceSummarySchema>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PortalTicketListSchema {
    pub items: Vec<PortalTicketSummarySchema>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PortalUpgradeOptionListSchema {
    pub items: Vec<PortalUpgradePackageOptionSchema>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct WorkOrderRecordSchema {
    pub id: String,
    pub wo_number: String,
    pub wo_kind: String,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ticket_id: Option<String>,
    pub subscription_id: String,
    pub assigned_technician_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub team_id: Option<String>,
    pub scheduled_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accepted_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checked_in_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checkin_latitude: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checkin_longitude: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub optical_rx_dbm: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub optical_signal_quality: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub installed_device_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replaced_device_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub odp_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub odp_port_number: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_invoice_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub baa_signer_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub baa_signature_data: Option<String>,
    pub installation_photo_keys: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PsbCompletionOutcomeSchema {
    pub work_order: WorkOrderRecordSchema,
    pub subscription_status: String,
    pub installed_device_id: String,
    pub installed_serial_number: String,
    pub odp_assignment_id: String,
    pub first_invoice_id: String,
    pub first_invoice_number: String,
    pub first_invoice_total: String,
    pub provisioning_outbox_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct IncidentReplacementOutcomeSchema {
    pub work_order: WorkOrderRecordSchema,
    pub old_device_id: String,
    pub old_device_status: String,
    pub new_device_id: String,
    pub new_device_status: String,
    pub provisioning_outbox_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct MaterialUsagePayloadSchema {
    pub warehouse_id: String,
    pub item_id: String,
    pub quantity: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct NetworkPopSchema {
    pub id: String,
    pub branch_id: String,
    pub code: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latitude: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub longitude: Option<String>,
    pub is_active: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct NetworkDeviceSchema {
    pub id: String,
    pub pop_id: String,
    pub code: String,
    pub name: String,
    pub role: String,
    pub vendor: String,
    pub management_ip: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub credential_secret_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OdcCabinetSchema {
    pub id: String,
    pub pop_id: String,
    pub code: String,
    pub name: String,
    pub splitter_ratio: String,
    pub port_capacity: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OdpBoxSchema {
    pub id: String,
    pub odc_id: String,
    pub code: String,
    pub name: String,
    pub splitter_ratio: String,
    pub port_capacity: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latitude: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub longitude: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct IpamPrefixSchema {
    pub id: String,
    pub branch_id: String,
    pub name: String,
    pub prefix: String,
    pub ip_version: i16,
    pub purpose: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pool_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gateway: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct IpamAllocationSchema {
    pub id: String,
    pub prefix_id: String,
    pub subscription_id: String,
    pub allocated_cidr: String,
    pub allocation_kind: String,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ProvisioningJobSchema {
    pub id: String,
    pub event_type: String,
    pub username: String,
    pub nas_ip: String,
    pub strategy: String,
    pub packet_type: String,
    pub status: String,
    pub attempts: i32,
    pub max_attempts: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nas_response_code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nas_response_message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct GenericRecordSchema {
    pub id: String,
}

// --- Schemas for web/src/pages/* & web/src/features/* ---

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ArReconciliationSummarySchema {
    pub total_invoiced: String,
    pub total_approved_debits: String,
    pub total_approved_credits: String,
    pub total_payments_applied: String,
    pub operational_ar_balance: String,
    pub gl_ar_debit_total: String,
    pub gl_ar_credit_total: String,
    pub gl_ar_balance: String,
    pub discrepancy: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ArAgingRowSchema {
    pub invoice_id: String,
    pub invoice_number: String,
    pub customer_code: String,
    pub customer_name: String,
    pub customer_segment: String,
    pub branch_code: String,
    pub due_date: String,
    pub days_overdue: i64,
    pub bucket: String,
    pub outstanding_amount: String,
    pub currency: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ArAgingReportSchema {
    pub as_of_date: String,
    pub bucket_0_30_total: String,
    pub bucket_31_60_total: String,
    pub bucket_61_90_total: String,
    pub bucket_over_90_total: String,
    pub grand_total_outstanding: String,
    pub rows: Vec<ArAgingRowSchema>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct JournalRowSchema {
    pub entry_number: String,
    pub entry_date: String,
    pub reference_type: String,
    pub account_code: String,
    pub account_name: String,
    pub debit: String,
    pub credit: String,
    pub currency: String,
    pub memo: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct AuditLogRowSchema {
    pub id: String,
    pub action: String,
    pub entity_type: String,
    pub entity_id: String,
    pub trace_id: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OutboxDlqRowSchema {
    pub id: String,
    pub event_type: String,
    pub aggregate_id: String,
    pub retry_count: i32,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct InvoiceRecordSchema {
    pub id: String,
    pub invoice_number: String,
    pub customer_id: String,
    pub subscription_id: String,
    pub issue_date: String,
    pub due_date: String,
    pub total_amount: String,
    pub paid_amount: String,
    pub status: String,
    pub currency: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct BillingRunResultSchema {
    pub billing_run_id: String,
    pub run_date: String,
    pub eligible_count: i64,
    pub created_count: i64,
    pub skipped_duplicate_count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CoaRowSchema {
    pub code: String,
    pub name: String,
    pub account_type: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ManualPaymentRecordSchema {
    pub id: String,
    pub invoice_id: Option<String>,
    pub amount: String,
    pub bank_name: Option<String>,
    pub proof_storage_key: Option<String>,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct VerifyPaymentResponseSchema {
    pub invoice_status: String,
    pub invoice_paid_amount: String,
    pub deposit_balance_after: String,
    pub duplicate: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OntOpticalSnapshotSchema {
    pub id: String,
    pub onu_serial: String,
    pub oper_status: String,
    pub rx_power_dbm: Option<String>,
    pub tx_power_dbm: Option<String>,
    pub temperature_c: Option<String>,
    pub voltage_v: Option<String>,
    pub health: String,
    pub sampled_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PppoeSessionDiagnosticsSchema {
    pub username: Option<String>,
    pub access_method: Option<String>,
    pub online: bool,
    pub framed_ip: Option<String>,
    pub nas_ip: Option<String>,
    pub acct_session_id: Option<String>,
    pub uptime_seconds: i64,
    pub input_octets: i64,
    pub output_octets: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct TrafficSampleSchema {
    pub id: String,
    pub rx_mbps: String,
    pub tx_mbps: String,
    pub sampled_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OltProvisionLogSchema {
    pub id: String,
    pub vendor: String,
    pub pon_slot: i32,
    pub pon_port: i32,
    pub onu_id: i32,
    pub onu_serial: String,
    pub vlan_id: i32,
    pub status: String,
    pub vendor_response: Option<String>,
    pub executed_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SubscriptionDiagnosticsReportSchema {
    pub subscription_id: String,
    pub subscription_status: String,
    pub branch_id: String,
    pub customer_name: String,
    pub package_name: String,
    pub olt_device_id: Option<String>,
    pub olt_code: Option<String>,
    pub olt_vendor: Option<String>,
    pub onu_serial: Option<String>,
    pub optical: Option<OntOpticalSnapshotSchema>,
    pub pppoe_session: PppoeSessionDiagnosticsSchema,
    pub traffic_samples: Vec<TrafficSampleSchema>,
    pub recent_provisioning_logs: Vec<OltProvisionLogSchema>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PayrollRecapSummarySchema {
    pub base_salary: String,
    pub allowance_total: String,
    pub overtime_pay: String,
    pub psb_commission: String,
    pub gross_pay: String,
    pub net_pay: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct EmployeePayrollRecapRowSchema {
    pub employee_id: String,
    pub employee_code: String,
    pub full_name: String,
    pub department: String,
    pub days_present: i64,
    pub total_overtime_hours: String,
    pub total_psb_installations: i64,
    pub payroll: PayrollRecapSummarySchema,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct FinancialStatementsSnapshotSchema {
    pub period: Option<String>,
    pub total_assets: Option<String>,
    pub total_liabilities: Option<String>,
    pub total_equity: Option<String>,
    pub total_revenue: Option<String>,
    pub total_expenses: Option<String>,
    pub net_income: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OdpCoverageCandidateSchema {
    pub odp_id: String,
    pub code: String,
    pub name: String,
    pub splitter_ratio: String,
    pub port_capacity: i32,
    pub used_ports: i32,
    pub available_ports: i32,
    pub straight_line_meters: f64,
    pub estimated_cable_meters: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CrmLeadRecordSchema {
    pub id: String,
    pub lead_code: String,
    pub full_name: String,
    pub company_name: Option<String>,
    pub customer_type: String,
    pub phone: String,
    pub email: Option<String>,
    pub installation_address: String,
    pub branch_id: String,
    pub channel: String,
    pub status: String,
    pub nearest_odp_id: Option<String>,
    pub estimated_cable_meters: Option<f64>,
    pub converted_customer_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct WarehouseRecordSchema {
    pub id: String,
    pub code: String,
    pub name: String,
    pub warehouse_kind: String,
    pub branch_id: Option<String>,
    pub technician_user_id: Option<String>,
    pub is_active: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct StockBalanceRecordSchema {
    pub warehouse_id: String,
    pub warehouse_code: String,
    pub warehouse_kind: String,
    pub item_id: String,
    pub sku: String,
    pub item_name: String,
    pub uom: String,
    pub quantity_on_hand: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SerializedDeviceRecordSchema {
    pub id: String,
    pub item_id: String,
    pub serial_number: String,
    pub mac_address: Option<String>,
    pub status: String,
    pub ownership: String,
    pub unit_cost: String,
    pub current_warehouse_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PurchaseRequestRecordSchema {
    pub id: String,
    pub pr_number: String,
    pub target_warehouse_id: String,
    pub item_id: String,
    pub requested_qty: String,
    pub estimated_unit_cost: String,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PurchaseOrderRecordSchema {
    pub id: String,
    pub po_number: String,
    pub purchase_request_id: String,
    pub vendor_name: String,
    pub ordered_qty: String,
    pub received_qty: String,
    pub unit_cost: String,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct TicketRecordSchema {
    pub id: String,
    pub ticket_number: String,
    pub ticket_type: String,
    pub category: String,
    pub subject: String,
    pub description: String,
    pub status: String,
    pub priority: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct TicketCommentRecordSchema {
    pub id: String,
    pub ticket_id: String,
    pub visibility: String,
    pub body: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SlaClockSnapshotSchema {
    pub target_minutes: i64,
    pub elapsed_minutes: i64,
    pub percent_used: String,
    pub breached: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct TicketSlaEvaluationSchema {
    pub ticket_id: String,
    pub ticket_number: String,
    pub priority: String,
    pub status: String,
    pub response_sla: SlaClockSnapshotSchema,
    pub resolution_sla: SlaClockSnapshotSchema,
}
