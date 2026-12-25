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
