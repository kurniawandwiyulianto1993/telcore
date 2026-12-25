use chrono::NaiveDate;
use rust_decimal::Decimal;
use sqlx::PgPool;
use std::str::FromStr;
use telcore_core::QuotationLineItem;
use telcore_db::billing::b2b_finance::*;
use telcore_db::crm::b2b_crm::*;
use telcore_db::test_fixtures::{
    seed_active_subscription, seed_branch, seed_customer_with_type, seed_package,
    seed_service_location,
};
use uuid::Uuid;

#[sqlx::test(migrations = "./migrations")]
async fn b2b_crm_multi_currency_promo_auto_expiry_and_bank_reconciliation_e2e(pool: PgPool) {
    let branch_id = seed_branch(&pool, "B2B-HQ", "Cabang B2B").await;
    let cust_id =
        seed_customer_with_type(&pool, "CUST-B2B-29", "PT Mega Logistik", "corporate").await;
    let loc_id = seed_service_location(&pool, cust_id, branch_id, "HQ").await;
    let pkg_id = seed_package(&pool, "PKG-B2B-29", "Dedicated 100", "5000000.0000").await;
    let sub_id = seed_active_subscription(&pool, "SUB-B2B-29", cust_id, loc_id, pkg_id).await;

    // 1. Versioned quotation -> PDF -> 1-click convert to contract
    let q1 = create_quotation_version(
        &pool,
        CreateQuotationInput {
            quote_number: "QT-202612-29".into(),
            customer_id: cust_id,
            currency: "USD".into(),
            valid_until: NaiveDate::from_ymd_opt(2026, 12, 31).unwrap(),
            items: vec![QuotationLineItem {
                description: "Dedicated Fiber 100Mbps".into(),
                quantity: 1,
                unit_price: Decimal::from(1000),
                discount_percent: Decimal::ZERO,
            }],
            created_by: None,
        },
    )
    .await
    .expect("q1");
    assert_eq!(q1.version, 1);

    let q2 = create_quotation_version(
        &pool,
        CreateQuotationInput {
            quote_number: "QT-202612-29".into(),
            customer_id: cust_id,
            currency: "USD".into(),
            valid_until: NaiveDate::from_ymd_opt(2026, 12, 31).unwrap(),
            items: vec![QuotationLineItem {
                description: "Dedicated Fiber 100Mbps".into(),
                quantity: 1,
                unit_price: Decimal::from(1000),
                discount_percent: Decimal::from(10),
            }],
            created_by: None,
        },
    )
    .await
    .expect("q2");
    assert_eq!(q2.version, 2);
    assert_eq!(q2.net_total, Decimal::from(900));

    let pdf = generate_quotation_pdf_bytes(&pool, q2.id)
        .await
        .expect("pdf");
    assert!(pdf.starts_with(b"%PDF-1.4"));

    let contract = convert_quotation_to_contract(
        &pool,
        q2.id,
        "CTR-202612-29",
        NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(),
        NaiveDate::from_ymd_opt(2027, 11, 30).unwrap(),
    )
    .await
    .expect("contract");
    assert_eq!(contract.total_value, Decimal::from(900));

    // 2. Partner & automatic commission
    let partner = create_sales_partner(
        &pool,
        CreatePartnerInput {
            code: "MITRA-01".into(),
            name: "PT Mitra Nusantara".into(),
            partner_type: "reseller".into(),
            commission_percent: Decimal::from(5),
        },
    )
    .await
    .expect("partner");
    let comm = accrue_partner_commission(
        &pool,
        partner.id,
        Some(contract.id),
        None,
        Decimal::from(10_000_000),
    )
    .await
    .expect("comm");
    assert_eq!(comm.commission_amount, Decimal::from(500_000));

    // 3. Multi-currency FX & Split billing
    upsert_fx_rate(
        &pool,
        UpsertFxRateInput {
            currency: "USD".into(),
            effective_date: NaiveDate::from_ymd_opt(2026, 12, 20).unwrap(),
            transaction_rate: Decimal::from(16_000),
            tax_rate: Decimal::from(15_800),
        },
    )
    .await
    .expect("fx");
    let conv = convert_amount_with_latest_fx(
        &pool,
        "USD",
        Decimal::from(900),
        Decimal::from_str("0.11").unwrap(),
    )
    .await
    .expect("conv");
    assert_eq!(conv.idr_transaction_amount, Decimal::from(14_400_000));

    let bg = create_billing_group(
        &pool,
        CreateBillingGroupInput {
            code: "BG-CORP-29".into(),
            customer_id: cust_id,
            mode: "split".into(),
            name: "Split HQ & Branch".into(),
            members: vec![
                BillingGroupMemberInput {
                    subscription_id: Some(sub_id),
                    cost_center_code: "CC-HQ".into(),
                    share_percent: Decimal::from(70),
                },
                BillingGroupMemberInput {
                    subscription_id: Some(sub_id),
                    cost_center_code: "CC-SUB".into(),
                    share_percent: Decimal::from(30),
                },
            ],
        },
    )
    .await
    .expect("bg");
    let splits = calculate_billing_group_split(&pool, bg.id, Decimal::from(1_000_000))
        .await
        .expect("splits");
    assert_eq!(splits[0].allocated_amount, Decimal::from(700_000));
    assert_eq!(splits[1].allocated_amount, Decimal::from(300_000));

    // 4. Promo 50% for 3 months -> auto-expires at month 4 without manual intervention
    create_promo_campaign(
        &pool,
        CreatePromoCampaignInput {
            code: "PROMO50X3".into(),
            name: "Diskon 50% 3 Bulan".into(),
            discount_percent: Some(Decimal::from(50)),
            discount_amount: None,
            duration_months: 3,
            min_amount: Decimal::ZERO,
        },
    )
    .await
    .expect("promo");
    let sp_id = assign_promo_to_subscription(&pool, sub_id, "PROMO50X3")
        .await
        .expect("assign");
    for m in 1..=3 {
        let out = apply_subscription_promo_for_cycle(&pool, sp_id, Decimal::from(500_000))
            .await
            .expect("cycle");
        assert_eq!(out.billing_month_index, m);
        assert!(out.application.applied);
        assert_eq!(out.application.discount_amount, Decimal::from(250_000));
        assert_eq!(out.status, "active");
    }
    let m4 = apply_subscription_promo_for_cycle(&pool, sp_id, Decimal::from(500_000))
        .await
        .expect("m4");
    assert!(!m4.application.applied && m4.application.expired);
    assert_eq!(m4.application.discount_amount, Decimal::ZERO);
    assert_eq!(m4.status, "expired");

    // 5. Auto-debit mandate + Bank Statement MT940 match against open invoice + Finance confirm
    let mandate = create_autodebit_mandate(
        &pool,
        CreateAutodebitMandateInput {
            customer_id: cust_id,
            provider: "BCA_AUTODEBIT".into(),
            account_masked: "****8899".into(),
            max_debit_amount: Decimal::from(20_000_000),
        },
    )
    .await
    .expect("mandate");
    assert_eq!(mandate.status, "active");

    let inv_id: Uuid = sqlx::query_scalar(
        "INSERT INTO invoices (invoice_number, subscription_id, customer_id, idempotency_key,
         billing_model, billing_cycle_type, period_start, period_end, issue_date, due_date, currency,
         subtotal_amount, discount_amount, total_amount, billable_days, cycle_days, status)
         VALUES ('INV-B2B-202612-001', $1, $2, 'idem-b2b-29', 'postpaid', 'calendar_first',
         '2026-11-01', '2026-11-30', '2026-11-01', '2026-11-15', 'IDR', 500000, 0, 555000, 30, 30, 'overdue')
         RETURNING id",
    )
    .bind(sub_id)
    .bind(cust_id)
    .fetch_one(&pool)
    .await
    .expect("inv");

    let churn = compute_customer_churn_risk(&pool, cust_id)
        .await
        .expect("churn");
    assert!(churn.late_payments_count >= 1);

    let mt940 =
        ":20:STMT29\n:61:2612201220C555000,00NTRFINV-B2B-202612-001\n:86:TRSF PT MEGA LOGISTIK\n";
    let imported =
        import_bank_statement_and_match(&pool, "BCA", "mt940", "bca_dec.sta", mt940, None)
            .await
            .expect("import");
    assert_eq!(imported.matched_lines, 1);
    assert_eq!(imported.lines[0].suggested_invoice_id, Some(inv_id));

    let confirmed = confirm_bank_statement_match(&pool, imported.lines[0].id, None)
        .await
        .expect("confirm");
    assert_eq!(confirmed.status, "confirmed");
}
