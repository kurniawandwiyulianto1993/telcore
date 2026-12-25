use chrono::NaiveDate;
use rust_decimal::Decimal;
use sqlx::PgPool;
use std::str::FromStr;
use telcore_core::AdjustmentType;
use telcore_core::{
    calculate_invoice_draft, resolve_billing_period, validate_coretax_xml, BillingCycleType,
    BillingModel,
};
use telcore_db::billing::adjustments_tax::*;
use telcore_db::billing::BillingRepo;
use telcore_db::test_fixtures::{seed_branch, seed_package, seed_service_location};
use uuid::Uuid;

#[sqlx::test(migrations = "./migrations")]
async fn adjustments_approval_immutability_and_coretax_export_match_subledger(pool: PgPool) {
    let branch_id = seed_branch(&pool, "TAX1", "Jakarta Tax").await;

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

    let loc_corp = seed_service_location(&pool, corp_cust_id, branch_id, "HQ").await;
    let loc_ret = seed_service_location(&pool, retail_cust_id, branch_id, "Home").await;
    let pkg_id = seed_package(&pool, "PKG-TAX-1G", "Dedicated 1Gbps", "1200000.0000").await;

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

    // 3. Debit Note on retail invoice (+120,000 -> net 1,320,000)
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

    // 4. Generate Coretax export for 2026-03 using default PPN_12_NILAI_LAIN (11/12 * 12%)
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
