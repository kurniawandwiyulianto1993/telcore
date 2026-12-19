use crate::DbError;
use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use telcore_core::{AdjustmentType, CoretaxExportSummary, DppMode, TaxMode};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaxConfigRecord {
    pub id: Uuid,
    pub code: String,
    pub name: String,
    pub tax_mode: String,
    pub dpp_mode: String,
    pub vat_rate: Decimal,
    pub dpp_numerator: i32,
    pub dpp_denominator: i32,
    pub credit_note_approval_threshold: Decimal,
    pub seller_npwp: String,
    pub seller_name: String,
    pub effective_from: NaiveDate,
    pub effective_to: Option<NaiveDate>,
    pub is_active: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct UpsertTaxConfigInput {
    pub code: String,
    pub name: String,
    pub tax_mode: TaxMode,
    pub dpp_mode: DppMode,
    pub vat_rate: Decimal,
    pub dpp_numerator: i32,
    pub dpp_denominator: i32,
    pub credit_note_approval_threshold: Decimal,
    pub seller_npwp: String,
    pub seller_name: String,
    pub effective_from: NaiveDate,
    pub effective_to: Option<NaiveDate>,
    pub is_active: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BillingAdjustmentRecord {
    pub id: Uuid,
    pub note_number: String,
    pub invoice_id: Uuid,
    pub customer_id: Uuid,
    pub adjustment_type: String,
    pub status: String,
    pub currency: String,
    pub amount: Decimal,
    pub reason: String,
    pub sla_target_percent: Option<Decimal>,
    pub sla_downtime_minutes: Option<i32>,
    pub sla_period_minutes: Option<i32>,
    pub requires_manager_approval: bool,
    pub approval_threshold_snapshot: Decimal,
    pub idempotency_key: String,
    pub created_by: Option<Uuid>,
    pub approved_by: Option<Uuid>,
    pub approved_at: Option<DateTime<Utc>>,
    pub approval_notes: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct CreateAdjustmentInput {
    pub invoice_id: Uuid,
    pub adjustment_type: AdjustmentType,
    pub amount: Decimal,
    pub reason: String,
    pub sla_target_percent: Option<Decimal>,
    pub sla_downtime_minutes: Option<i32>,
    pub sla_period_minutes: Option<i32>,
    pub idempotency_key: String,
    pub created_by: Option<Uuid>,
    pub trace_id: String,
}

#[derive(Debug, Clone)]
pub struct DecideAdjustmentInput {
    pub adjustment_id: Uuid,
    pub approve: bool,
    pub decided_by: Uuid,
    pub notes: Option<String>,
    pub trace_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InvoiceReceivableSummary {
    pub invoice_id: Uuid,
    pub invoice_number: String,
    pub currency: String,
    pub original_total: Decimal,
    pub approved_credit_total: Decimal,
    pub approved_debit_total: Decimal,
    pub pending_credit_total: Decimal,
    pub paid_amount: Decimal,
    pub net_receivable: Decimal,
}

pub struct TaxConfigRepo;

impl TaxConfigRepo {
    pub async fn get_active(_pool: &PgPool) -> Result<TaxConfigRecord, DbError> {
        Err(DbError::Validation(
            "TaxConfigRepo::get_active not implemented yet".to_string(),
        ))
    }

    pub async fn upsert_config(
        _pool: &PgPool,
        _input: UpsertTaxConfigInput,
    ) -> Result<TaxConfigRecord, DbError> {
        Err(DbError::Validation(
            "TaxConfigRepo::upsert_config not implemented yet".to_string(),
        ))
    }
}

pub struct AdjustmentRepo;

impl AdjustmentRepo {
    pub async fn create_adjustment(
        _pool: &PgPool,
        _input: CreateAdjustmentInput,
    ) -> Result<BillingAdjustmentRecord, DbError> {
        Err(DbError::Validation(
            "AdjustmentRepo::create_adjustment not implemented yet".to_string(),
        ))
    }

    pub async fn decide_adjustment(
        _pool: &PgPool,
        _input: DecideAdjustmentInput,
    ) -> Result<BillingAdjustmentRecord, DbError> {
        Err(DbError::Validation(
            "AdjustmentRepo::decide_adjustment not implemented yet".to_string(),
        ))
    }

    pub async fn get_invoice_receivable_summary(
        _pool: &PgPool,
        _invoice_id: Uuid,
    ) -> Result<InvoiceReceivableSummary, DbError> {
        Err(DbError::Validation(
            "AdjustmentRepo::get_invoice_receivable_summary not implemented yet".to_string(),
        ))
    }

    pub async fn generate_coretax_export(
        _pool: &PgPool,
        _tax_period_ym: &str,
        _tax_config_code: Option<&str>,
    ) -> Result<CoretaxExportSummary, DbError> {
        Err(DbError::Validation(
            "AdjustmentRepo::generate_coretax_export not implemented yet".to_string(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::billing::BillingRepo;
    use std::str::FromStr;
    use telcore_core::{
        calculate_invoice_draft, resolve_billing_period, validate_coretax_xml, BillingCycleType,
        BillingModel,
    };

    #[sqlx::test(migrations = "./migrations")]
    async fn adjustments_approval_immutability_and_coretax_export_match_subledger(pool: PgPool) {
        // Seed branch, 1 corporate NPWP customer, 1 retail non-NPWP customer, package, and 2 active subscriptions
        let branch_id: Uuid = sqlx::query_scalar(
            "INSERT INTO branches (code, name) VALUES ('TAX1', 'Jakarta Tax') RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .expect("branch");

        let corp_cust_id: Uuid = sqlx::query_scalar(
            r#"
            INSERT INTO customers (customer_code, customer_type, full_name, npwp, email, phone, billing_address)
            VALUES ('CUST-TAX-NPWP', 'corporate', 'PT Pelanggan NPWP', '0123456789012345', 'corp@example.com', '081200001111', 'Jl. Sudirman 1')
            RETURNING id
            "#,
        )
        .fetch_one(&pool)
        .await
        .expect("corp");

        let retail_cust_id: Uuid = sqlx::query_scalar(
            r#"
            INSERT INTO customers (customer_code, customer_type, full_name, nik, email, phone, billing_address)
            VALUES ('CUST-TAX-RET', 'residential', 'Siti Retail', '3174011203900099', 'siti@example.com', '081200002222', 'Jl. Melati 2')
            RETURNING id
            "#,
        )
        .fetch_one(&pool)
        .await
        .expect("retail");

        let loc_corp: Uuid = sqlx::query_scalar(
            "INSERT INTO customer_service_locations (customer_id, branch_id, site_label, installation_address) VALUES ($1, $2, 'HQ', 'Jl. Sudirman 1') RETURNING id",
        )
        .bind(corp_cust_id)
        .bind(branch_id)
        .fetch_one(&pool)
        .await
        .expect("loc1");

        let loc_ret: Uuid = sqlx::query_scalar(
            "INSERT INTO customer_service_locations (customer_id, branch_id, site_label, installation_address) VALUES ($1, $2, 'Home', 'Jl. Melati 2') RETURNING id",
        )
        .bind(retail_cust_id)
        .bind(branch_id)
        .fetch_one(&pool)
        .await
        .expect("loc2");

        let pkg_id: Uuid = sqlx::query_scalar(
            r#"
            INSERT INTO service_packages (code, name, download_mbps, upload_mbps, currency, otc_amount, mrc_amount, sla_tier, radius_profile)
            VALUES ('PKG-TAX-1G', 'Dedicated 1Gbps', 1000, 1000, 'IDR', 0.0000, 1200000.0000, 'platinum', 'prof-1g')
            RETURNING id
            "#,
        )
        .fetch_one(&pool)
        .await
        .expect("pkg");

        let sub_corp: Uuid = sqlx::query_scalar(
            r#"
            INSERT INTO subscriptions (subscription_code, customer_id, service_location_id, package_id, status, discount_amount, effective_date, billing_model, billing_cycle_type, billing_day)
            VALUES ('SUB-TAX-1', $1, $2, $3, 'active', 0.0000, '2026-03-01T00:00:00Z', 'prepaid', 'calendar_first', 1)
            RETURNING id
            "#,
        )
        .bind(corp_cust_id)
        .bind(loc_corp)
        .bind(pkg_id)
        .fetch_one(&pool)
        .await
        .expect("sub1");

        let sub_ret: Uuid = sqlx::query_scalar(
            r#"
            INSERT INTO subscriptions (subscription_code, customer_id, service_location_id, package_id, status, discount_amount, effective_date, billing_model, billing_cycle_type, billing_day)
            VALUES ('SUB-TAX-2', $1, $2, $3, 'active', 0.0000, '2026-03-01T00:00:00Z', 'prepaid', 'calendar_first', 1)
            RETURNING id
            "#,
        )
        .bind(retail_cust_id)
        .bind(loc_ret)
        .bind(pkg_id)
        .fetch_one(&pool)
        .await
        .expect("sub2");

        // Issue March 2026 invoices (1,200,000.0000 each)
        let run_date = NaiveDate::from_ymd_opt(2026, 3, 1).expect("mar");
        let chunk = BillingRepo::fetch_active_billable_chunk(&pool, None, 10)
            .await
            .expect("chunk");
        let drafts: Vec<_> = chunk
            .iter()
            .map(|item| {
                let period = resolve_billing_period(
                    BillingModel::Prepaid,
                    BillingCycleType::CalendarFirst,
                    item.activation_date,
                    run_date,
                )
                .expect("res")
                .expect("per");
                calculate_invoice_draft(item, period, run_date, 14).expect("draft")
            })
            .collect();
        let run = BillingRepo::create_billing_run(&pool, run_date, "trace-tax-seed")
            .await
            .expect("run");
        BillingRepo::insert_invoices_batch(&pool, run.id, &drafts, "trace-tax-seed", false)
            .await
            .expect("insert");

        let inv_corp = &BillingRepo::list_invoices_for_subscription(&pool, sub_corp)
            .await
            .expect("inv1")[0];
        let inv_ret = &BillingRepo::list_invoices_for_subscription(&pool, sub_ret)
            .await
            .expect("inv2")[0];

        // 1. High-value Credit Note (600,000 > 500,000 threshold) MUST be pending_approval
        let high_cn = AdjustmentRepo::create_adjustment(
            &pool,
            CreateAdjustmentInput {
                invoice_id: inv_corp.id,
                adjustment_type: AdjustmentType::CreditNote,
                amount: Decimal::from_str("600000.0000").expect("600k"),
                reason: "Koreksi tarif kontrak korporat".to_string(),
                sla_target_percent: None,
                sla_downtime_minutes: None,
                sla_period_minutes: None,
                idempotency_key: "cn-high-001".to_string(),
                created_by: None,
                trace_id: "trace-cn-1".to_string(),
            },
        )
        .await
        .expect("high cn");
        assert_eq!(high_cn.status, "pending_approval");
        assert!(high_cn.requires_manager_approval);

        // Pending Credit Note MUST NOT reduce net_receivable yet, and invoice total is immutable!
        let rec_before = AdjustmentRepo::get_invoice_receivable_summary(&pool, inv_corp.id)
            .await
            .expect("rec before");
        assert_eq!(rec_before.original_total.to_string(), "1200000.0000");
        assert_eq!(rec_before.approved_credit_total.to_string(), "0.0000");
        assert_eq!(rec_before.pending_credit_total.to_string(), "600000.0000");
        assert_eq!(rec_before.net_receivable.to_string(), "1200000.0000");

        // 2. Manager approves high-value Credit Note -> now net_receivable drops to 600,000.0000
        let manager_id = Uuid::new_v4();
        let approved_cn = AdjustmentRepo::decide_adjustment(
            &pool,
            DecideAdjustmentInput {
                adjustment_id: high_cn.id,
                approve: true,
                decided_by: manager_id,
                notes: Some("Disetujui Finance Manager".to_string()),
                trace_id: "trace-cn-approve".to_string(),
            },
        )
        .await
        .expect("approve cn");
        assert_eq!(approved_cn.status, "approved");

        let rec_after = AdjustmentRepo::get_invoice_receivable_summary(&pool, inv_corp.id)
            .await
            .expect("rec after");
        assert_eq!(rec_after.original_total.to_string(), "1200000.0000");
        assert_eq!(rec_after.approved_credit_total.to_string(), "600000.0000");
        assert_eq!(rec_after.net_receivable.to_string(), "600000.0000");

        // Direct DELETE on billing_adjustments is forbidden by trigger
        assert!(sqlx::query("DELETE FROM billing_adjustments WHERE id = $1")
            .bind(high_cn.id)
            .execute(&pool)
            .await
            .is_err());

        // 3. Debit Note on retail invoice (0 -> auto-approved, +120,000 -> net 1,320,000? Let's use +0 or +0... wait: use +0 is invalid; let's add Debit Note 0? No, add 0? No, add 0 is not > 0; add 0? Let's add 120,000 -> retail net base = 1,320,000? Let's use 0? No, 120,000 is clean: 1,200,000 + 120,000 = 1,320,000; DPP 11/12 = 1,210,000; PPN 12% = 145,200!)
        let dn = AdjustmentRepo::create_adjustment(
            &pool,
            CreateAdjustmentInput {
                invoice_id: inv_ret.id,
                adjustment_type: AdjustmentType::DebitNote,
                amount: Decimal::from_str("120000.0000").expect("120k"),
                reason: "Tambahan biaya kabel penarikan".to_string(),
                sla_target_percent: None,
                sla_downtime_minutes: None,
                sla_period_minutes: None,
                idempotency_key: "dn-ret-001".to_string(),
                created_by: None,
                trace_id: "trace-dn-1".to_string(),
            },
        )
        .await
        .expect("dn");
        assert_eq!(dn.status, "approved");

        // 4. Generate Coretax export for 2026-03 using default PPN_12_NILAI_LAIN (11/12 * 12% = 11% effective)
        // Corp NPWP net base = 1,200,000 - 600,000 = 600,000 => DPP = 550,000.0000, VAT = 66,000.0000
        // Retail non-NPWP net base = 1,200,000 + 120,000 = 1,320,000 => DPP = 1,210,000.0000, VAT = 145,200.0000
        // Grand DPP = 1,760,000.0000, Grand VAT = 211,200.0000
        let export = AdjustmentRepo::generate_coretax_export(&pool, "2026-03", None)
            .await
            .expect("coretax export");
        assert_eq!(export.npwp_entry_count, 1);
        assert_eq!(export.non_npwp_entry_count, 1);
        assert_eq!(export.npwp_dpp_total.to_string(), "550000.0000");
        assert_eq!(export.npwp_vat_total.to_string(), "66000.0000");
        assert_eq!(export.non_npwp_dpp_total.to_string(), "1210000.0000");
        assert_eq!(export.non_npwp_vat_total.to_string(), "145200.0000");
        assert_eq!(export.grand_dpp_total.to_string(), "1760000.0000");
        assert_eq!(export.grand_vat_total.to_string(), "211200.0000");
        validate_coretax_xml(
            &export.xml_payload,
            export.grand_dpp_total,
            export.grand_vat_total,
        )
        .expect("xml matches subledger 100%");
    }
}
