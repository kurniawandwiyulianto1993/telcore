// Bounded-context module tree
pub mod accounting;
pub mod billing;
pub mod crm;
pub mod field_service;
pub mod hr;
pub mod inventory;
pub mod oss;
pub mod platform;
pub mod ticketing;

// Backward-compatible module paths for downstream crates
pub use billing::catalog;
pub use crm::{crm_pipeline, customer, customer_portal};
pub use inventory::{advanced as inventory_advanced, procurement};
pub use oss::{coa, monitoring_outage, network, olt, radius};
pub use platform::{
    analytics, auth, branch, enterprise as platform_enterprise, mfa_sso, money, outbox, rbac,
    secret, trace,
};

/// Backward-compatible re-export module combining GL/AP/Assets (`accounting::gl_ap_assets`) and HR (`hr`).
pub mod accounting_hr {
    pub use crate::accounting::gl_ap_assets::*;
    pub use crate::hr::*;
}

/// Backward-compatible re-export module combining B2B CRM (`crm::b2b_crm`) and B2B Finance (`billing::b2b_finance`).
pub mod b2b_billing {
    pub use crate::billing::b2b_finance::*;
    pub use crate::crm::b2b_crm::*;
}

/// Backward-compatible re-export module combining Carrier OSS (`oss::carrier`), Auto-Dispatch (`field_service::dispatch_offline`), and KB/CSAT (`ticketing::kb_csat`).
pub mod ops_advanced {
    pub use crate::field_service::dispatch_offline::*;
    pub use crate::oss::carrier::*;
    pub use crate::ticketing::kb_csat::*;
}

// Root-level convenience re-exports
pub use accounting::{
    build_credit_note_journal, build_debit_note_journal, build_deposit_applied_journal,
    build_financial_statements, build_invoice_issued_journal, build_payment_received_journal,
    calculate_monthly_straight_line_depreciation, classify_aging_bucket, export_accounting_xlsx,
    export_ar_aging_csv, export_journals_csv, validate_journal_draft,
    validate_manual_journal_lines, AccountBalanceRow, AccountingError, AccountingHrError,
    AgingBucket, ArAgingRow, FinancialStatements, InvoiceExportRow, JournalEntryDraft,
    JournalExportRow, JournalLineDraft, JournalReferenceType, ManualJournalLineInput,
    MonthlyDepreciationResult, COA_ACCOUNTS_RECEIVABLE, COA_CASH_BANK, COA_CUSTOMER_DEPOSIT,
    COA_DEFERRED_REVENUE, COA_SALES_RETURNS, COA_SERVICE_REVENUE, COA_VAT_OUTPUT,
};
pub use billing::catalog::{
    validate_package_spec, AddonKind, CatalogCode, CatalogError, SlaTier, SubscriptionStatus,
};
pub use billing::{
    apply_time_bounded_promo, billing_idempotency_key, build_coretax_export,
    calculate_invoice_draft, calculate_late_fee, calculate_payment_settlement, calculate_prorata,
    calculate_sla_restitution, calculate_tax_breakdown, compute_webhook_signature,
    convert_multi_currency_invoice, days_in_month, determine_adjustment_initial_status,
    evaluate_circuit_breaker, evaluate_dunning_candidate, format_reminder_stage,
    format_sequential_invoice_number, generate_dynamic_va_number, generate_qris_payload,
    generate_static_va_number, invoice_pdf_storage_key, match_bank_transactions_to_invoices,
    parse_bank_statement_csv, parse_bank_statement_mt940, render_invoice_pdf,
    resolve_billing_period, split_bill_across_cost_centers, validate_coretax_xml,
    verify_webhook_signature, AdjustmentStatus, AdjustmentType, BankMatchSuggestion, BillableAddon,
    BillingCycleType, BillingError, BillingModel, BillingPeriod, CircuitBreakerDecision,
    CoretaxExportSummary, DppMode, DunningAction, DunningCandidate, DunningChannel,
    DunningEvaluation, DunningPolicyConfig, FlexibleTaxBreakdown, InvoiceDraft, InvoiceLineDraft,
    InvoiceLineKind, InvoicePdfDocument, InvoicePdfLineItem, InvoiceStatus,
    MultiCurrencyConversion, OpenInvoiceCandidate, ParsedBankTransaction, PaymentChannel,
    PaymentSettlement, PaymentStatus, PromoApplication, PromoRule, SlaRestitutionCalculation,
    SlaRestitutionInput, SplitAllocationResult, SplitAllocationSpec, SubscriptionBillableItem,
    TaxMode, TaxRule, TaxSubledgerEntry,
};
pub use crm::b2b_crm::{
    calculate_partner_commission, calculate_quotation_totals, evaluate_churn_risk,
    render_quotation_pdf, B2bBillingError, ChurnRiskEvaluation, ChurnRiskLevel, QuotationLineItem,
    QuotationPdfInput, QuotationTotals,
};
pub use crm::crm_pipeline::{
    add_contract_months, calculate_early_termination_penalty, encode_base64,
    estimate_drop_cable_meters, haversine_distance_meters, render_baa_pdf, sha256_hex,
    validate_lead_transition, BaaDocument, CrmPipelineError, EarlyTerminationPenalty, LeadChannel,
    LeadStatus, ServiceChangeEffectiveMode, ServiceChangeType,
};
pub use crm::customer::{
    validate_customer_identity, validate_storage_key, ContactPerson, CustomerCode, CustomerType,
    CustomerValidationError, Nik, Npwp, ValidatedCustomerIdentity,
};
pub use crm::customer_portal::{
    build_portal_payment_instruction, ensure_same_customer, filter_customer_visible_comments,
    validate_portal_ticket_input, validate_self_service_upgrade, PortalCommentRecord, PortalError,
    PortalPaymentChannel, PortalPaymentInstruction, ValidatedPortalTicketInput,
};
pub use field_service::{
    can_technician_view_work_order, rank_technicians_for_dispatch, validate_gps_checkin,
    validate_optical_attenuation_dbm, validate_work_order_transition, DispatchRecommendation,
    FieldServiceError, OpticalSignalQuality, TechnicianCandidate, WorkOrderKind, WorkOrderStatus,
};
pub use hr::{calculate_employee_payroll_input, PayrollRecapInput, PayrollRecapSummary};
pub use inventory::advanced::{
    build_stock_opname_adjustment_journal, compute_stock_opname_variance,
    compute_vendor_lead_time_days, evaluate_reorder_point, evaluate_three_way_match,
    evaluate_warranty_status, validate_rma_transition, InventoryAdvancedError,
    ReorderAlertProposal, RmaStatus, StockOpnameVariance, ThreeWayMatchResult, ThreeWayMatchStatus,
    WarrantyStatus, COA_INVENTORY_OPNAME_VARIANCE,
};
pub use inventory::procurement::{
    is_company_owned_cpe, resolve_po_receipt_status, validate_dismantle_transition,
    validate_goods_receipt_serials, validate_pr_transition, DismantleStatus, PoStatus, PrStatus,
    ProcurementError, COA_ACCOUNTS_RECEIVABLE_PENALTY, COA_CPE_REPLACEMENT_PENALTY_REVENUE,
};
pub use inventory::{
    calculate_stock_value, normalize_mac_address, normalize_serial_number, validate_cpe_transition,
    CpeOwnership, CpeStatus, InventoryError, InventoryItemKind, WarehouseKind,
    COA_INSTALLATION_COGS, COA_INVENTORY, COA_INVENTORY_GRNI, COA_INVENTORY_SCRAP_EXPENSE,
};
pub use oss::carrier::{validate_asn, validate_vlan_id, OpsAdvancedError};
pub use oss::coa::{
    compute_retry_delay_secs, decode_rfc5176_response, encode_rfc5176_packet,
    encode_rfc5176_response, select_packet_code, CoaError, NasStrategy, NasVendorProfile,
    ProvisioningEventType, RadiusPacketCode, Rfc5176Request, Rfc5176Response,
};
pub use oss::monitoring_outage::{
    build_mass_outage_resolution_message, map_alert_severity_to_impact_urgency,
    parse_prometheus_alertmanager_webhook, parse_zabbix_webhook, AlertStatus, AlertTargetKind,
    MonitoringError, MonitoringSource, NormalizedMonitoringAlert,
};
pub use oss::network::{
    validate_gps_coordinates, validate_network_code, validate_splitter_ratio, AllocationKind,
    CidrPrefix, DeviceRole, IpamPurpose, NetworkError,
};
pub use oss::olt::{
    adapter_for_vendor, classify_optical_health, CDataOltAdapter, HuaweiOltAdapter, OltError,
    OltVendor, OltVendorAdapter, OntOperStatus, OntOpticalHealth, OntOpticalStatus,
    OntProvisionCommandPlan, OntProvisionRequest, UnconfiguredOnt, ZteOltAdapter,
};
pub use oss::radius::{
    aggregate_quota_usage, build_radius_sync_plan, validate_radius_username, AccessMethod,
    QuotaUsageSummary, RadacctSample, RadiusAccountSpec, RadiusAvPair, RadiusError,
    RadiusServiceState, RadiusSyncPlan, RadiusUserGroupEntry,
};
pub use platform::analytics::{
    compute_arpu, compute_churn_rate_percent, compute_collection_ratio_percent,
    compute_sla_compliance_percent, validate_analytics_date_range, AnalyticsError,
    CustomerSegmentFilter, MAX_ANALYTICS_RANGE_DAYS,
};
pub use platform::auth::{
    generate_refresh_token, hash_password, hash_refresh_token, login_backoff_seconds,
    verify_password, AccessTokenClaims, AuthError, JwtService, LoginRateLimiter, RateLimitDecision,
    LOGIN_IP_MAX_FAILURES, LOGIN_PAIR_MAX_FAILURES, LOGIN_RATE_LIMIT_WINDOW_SECS,
};
pub use platform::branch::{validate_branch_name, BranchCode, BranchError};
pub use platform::enterprise::{
    advance_approval_step, build_public_openapi_spec, compute_webhook_retry_backoff,
    evaluate_approval_workflow, format_entity_invoice_number, generate_public_api_key,
    hash_public_api_key, normalize_entity_code, normalize_entity_npwp, sign_outbound_webhook,
    verify_outbound_webhook_signature, ApprovalEvaluation, ApprovalRequestStatus,
    ApprovalResourceType, ApprovalRuleStep, EntityKind, GeneratedApiKey, PlatformEnterpriseError,
};
pub use platform::mfa_sso::{
    build_otpauth_uri, decode_base32, decrypt_mfa_material, encode_base32, encode_oidc_hs256_token,
    encrypt_mfa_material, generate_recovery_codes, generate_totp_code, generate_totp_secret,
    hash_recovery_code, requires_mandatory_2fa, resolve_oidc_rbac_mapping, totp_time_step,
    verify_oidc_id_token, verify_totp_code, MfaSsoError, OidcIdTokenClaims, OidcMatchType,
    OidcProviderVerificationConfig, OidcRoleMappingRule, OidcSigningAlg, ResolvedOidcAccess,
    DEFAULT_TOTP_DIGITS, DEFAULT_TOTP_PERIOD_SECS, DEFAULT_TOTP_SKEW_STEPS,
};
pub use platform::money::{Currency, Money, MoneyError, TaxBreakdown, TaxRate};
pub use platform::outbox::OutboxRetryPolicy;
pub use platform::rbac::{is_write_permission, AuthContext, AuthzError, RoleSlug};
pub use platform::secret::{
    EncryptedPayload, MasterKey, SecretCipher, SecretError, SecretKind, SecretString,
    AES_GCM_NONCE_LEN, MASTER_KEY_LEN,
};
pub use platform::trace::{IdempotencyKey, TraceError, TraceId, TRACE_ID_HEADER};
pub use ticketing::{
    aggregate_csat_nps, compute_elapsed_sla_minutes, compute_priority, evaluate_sla_status,
    should_dispatch_customer_notification, suggest_kb_articles, validate_attachment_key,
    validate_ticket_category, validate_ticket_transition, CommentVisibility, CsatNpsAnalytics,
    CsatNpsSample, ImpactLevel, KbArticleCandidate, SlaCalendar, SlaClockSnapshot,
    SlaEscalationLevel, SlaPauseInterval, TicketPriority, TicketStatus, TicketType, TicketingError,
    UrgencyLevel,
};
