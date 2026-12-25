use chrono::NaiveDate;
use rust_decimal::Decimal;
use sqlx::PgPool;
use std::str::FromStr;
use telcore_core::{
    build_credit_note_journal, build_debit_note_journal, build_invoice_issued_journal,
    build_payment_received_journal, calculate_invoice_draft, resolve_billing_period,
    AdjustmentType, BillingCycleType, BillingModel, PaymentChannel,
};
use telcore_db::accounting::*;
use telcore_db::billing::adjustments_tax::{AdjustmentRepo, CreateAdjustmentInput};
use telcore_db::billing::payments::{GatewayWebhookSettlementInput, PaymentRepo};
use telcore_db::billing::BillingRepo;
use telcore_db::test_fixtures::{seed_branch, seed_package, seed_service_location};
use uuid::Uuid;

#[sqlx::test(migrations = "./migrations")]
async fn double_entry_db_invariant_reconciliation_and_ar_aging_filters(pool: PgPool) {
    // 1. Verify DB-level DEFERRABLE INITIALLY DEFERRED trigger rejects unbalanced journal on COMMIT
    let mut bad_tx = pool.begin().await.expect("tx");
    let bad_je_id = Uuid::new_v4();
    sqlx::query(
        r#"
        INSERT INTO journal_entries (
            id, entry_number, entry_date, reference_type, reference_id,
            currency, description, total_debit, total_credit, idempotency_key
        )
        VALUES ($1, 'JE-BAD-1', '2026-03-01', 'invoice_issued', $2, 'IDR', 'Bad test', 100.0000, 100.0000, 'bad-je-1')
        "#,
    )
    .bind(bad_je_id)
    .bind(Uuid::new_v4())
    .execute(&mut *bad_tx)
    .await
    .expect("header");
    sqlx::query(
        "INSERT INTO journal_entry_lines (journal_entry_id, account_code, debit, credit, memo) VALUES ($1, '1120', 100.0000, 0, 'dr'), ($1, '4110', 0, 90.0000, 'cr')",
    )
    .bind(bad_je_id)
    .execute(&mut *bad_tx)
    .await
    .expect("lines");
    assert!(
        bad_tx.commit().await.is_err(),
        "DB constraint trigger must reject unbalanced journal at COMMIT"
    );

    let b_jkt = seed_branch(&pool, "ACCJ", "Jakarta Acc").await;
    let b_sby = seed_branch(&pool, "ACCS", "Surabaya Acc").await;

    let sales_a = Uuid::new_v4();
    let sales_b = Uuid::new_v4();

    let c_corp: Uuid = sqlx::query_scalar(
        r#"
        INSERT INTO customers (customer_code, customer_type, full_name, npwp, email, phone, billing_address, sales_user_id)
        VALUES ('C-ACC-1', 'corporate', 'PT Akuntansi Satu', '0123456789012345', 'acc1@ex.com', '081277770001', 'Jl. 1', $1)
        RETURNING id
        "#,
    )
    .bind(sales_a)
    .fetch_one(&pool)
    .await
    .expect("c1");

    let c_res: Uuid = sqlx::query_scalar(
        r#"
        INSERT INTO customers (customer_code, customer_type, full_name, nik, email, phone, billing_address, sales_user_id)
        VALUES ('C-ACC-2', 'residential', 'Budi Akuntansi', '3174011203900088', 'acc2@ex.com', '081277770002', 'Jl. 2', $1)
        RETURNING id
        "#,
    )
    .bind(sales_b)
    .fetch_one(&pool)
    .await
    .expect("c2");

    let l1 = seed_service_location(&pool, c_corp, b_jkt, "HQ").await;
    let l2 = seed_service_location(&pool, c_res, b_sby, "Home").await;
    let pkg_id = seed_package(&pool, "PKG-ACC-1", "Fiber 500M", "1000000.0000").await;

    let sub1: Uuid = sqlx::query_scalar(
        "INSERT INTO subscriptions (subscription_code, customer_id, service_location_id, package_id, status, discount_amount, effective_date, billing_model, billing_cycle_type, billing_day) VALUES ('SUB-ACC-1', $1, $2, $3, 'active', 0.0000, '2026-01-01T00:00:00Z', 'prepaid', 'calendar_first', 1) RETURNING id",
    )
    .bind(c_corp)
    .bind(l1)
    .bind(pkg_id)
    .fetch_one(&pool)
    .await
    .expect("sub1");
    let sub2: Uuid = sqlx::query_scalar(
        "INSERT INTO subscriptions (subscription_code, customer_id, service_location_id, package_id, status, discount_amount, effective_date, billing_model, billing_cycle_type, billing_day) VALUES ('SUB-ACC-2', $1, $2, $3, 'active', 0.0000, '2026-04-01T00:00:00Z', 'postpaid', 'calendar_first', 1) RETURNING id",
    )
    .bind(c_res)
    .bind(l2)
    .bind(pkg_id)
    .fetch_one(&pool)
    .await
    .expect("sub2");

    let jan_date = NaiveDate::from_ymd_opt(2026, 1, 1).expect("jan");
    let chunk = BillingRepo::fetch_active_billable_chunk(&pool, None, 10)
        .await
        .expect("chunk");
    let item1 = chunk
        .iter()
        .find(|i| i.subscription_id == sub1)
        .expect("s1");
    let p1 = resolve_billing_period(
        BillingModel::Prepaid,
        BillingCycleType::CalendarFirst,
        item1.activation_date,
        jan_date,
    )
    .expect("r1")
    .expect("p1");
    let d1 = calculate_invoice_draft(item1, p1, jan_date, 14).expect("d1");
    let run1 = BillingRepo::create_billing_run(&pool, jan_date, "trace-acc-1")
        .await
        .expect("run1");
    BillingRepo::insert_invoices_batch(&pool, run1.id, &[d1], "trace-acc-1", false)
        .await
        .expect("ins1");

    let may_date = NaiveDate::from_ymd_opt(2026, 5, 1).expect("may");
    let item2 = chunk
        .iter()
        .find(|i| i.subscription_id == sub2)
        .expect("s2");
    let p2 = resolve_billing_period(
        BillingModel::Postpaid,
        BillingCycleType::CalendarFirst,
        item2.activation_date,
        may_date,
    )
    .expect("r2")
    .expect("p2");
    let d2 = calculate_invoice_draft(item2, p2, may_date, 14).expect("d2");
    let run2 = BillingRepo::create_billing_run(&pool, may_date, "trace-acc-2")
        .await
        .expect("run2");
    BillingRepo::insert_invoices_batch(&pool, run2.id, &[d2], "trace-acc-2", false)
        .await
        .expect("ins2");

    let inv1 = &BillingRepo::list_invoices_for_subscription(&pool, sub1)
        .await
        .expect("i1")[0];
    let inv2 = &BillingRepo::list_invoices_for_subscription(&pool, sub2)
        .await
        .expect("i2")[0];

    let je_inv1 = build_invoice_issued_journal(
        inv1.id,
        &inv1.invoice_number,
        c_corp,
        Some(b_jkt),
        inv1.issue_date,
        BillingModel::Prepaid,
        inv1.total_amount,
        Decimal::ZERO,
        &inv1.currency,
    )
    .expect("je1");
    AccountingRepo::post_journal_entry(&pool, &je_inv1)
        .await
        .expect("post je1");

    let je_inv2 = build_invoice_issued_journal(
        inv2.id,
        &inv2.invoice_number,
        c_res,
        Some(b_sby),
        inv2.issue_date,
        BillingModel::Postpaid,
        inv2.total_amount,
        Decimal::ZERO,
        &inv2.currency,
    )
    .expect("je2");
    AccountingRepo::post_journal_entry(&pool, &je_inv2)
        .await
        .expect("post je2");

    let pay1 = PaymentRepo::settle_gateway_payment(
        &pool,
        GatewayWebhookSettlementInput {
            invoice_id: inv1.id,
            channel: PaymentChannel::VaDynamic,
            amount: Decimal::from_str("300000.0000").expect("300k"),
            currency: "IDR".to_string(),
            idempotency_key: "acc-pay-1".to_string(),
            external_reference: Some("PG-ACC-1".to_string()),
            trace_id: "trace-acc-pay".to_string(),
        },
    )
    .await
    .expect("pay1");
    let je_pay1 = build_payment_received_journal(
        pay1.payment.id,
        &inv1.invoice_number,
        c_corp,
        Some(b_jkt),
        jan_date,
        pay1.payment.applied_amount,
        pay1.payment.overpayment_amount,
        &pay1.payment.currency,
    )
    .expect("je pay1");
    AccountingRepo::post_journal_entry(&pool, &je_pay1)
        .await
        .expect("post je pay1");

    let cn1 = AdjustmentRepo::create_adjustment(
        &pool,
        CreateAdjustmentInput {
            invoice_id: inv1.id,
            adjustment_type: AdjustmentType::CreditNote,
            amount: Decimal::from_str("200000.0000").expect("200k"),
            reason: "Koreksi minor".to_string(),
            sla_target_percent: None,
            sla_downtime_minutes: None,
            sla_period_minutes: None,
            idempotency_key: "acc-cn-1".to_string(),
            created_by: None,
            trace_id: "trace-acc-cn".to_string(),
        },
    )
    .await
    .expect("cn1");
    let je_cn1 = build_credit_note_journal(
        cn1.id,
        &cn1.note_number,
        c_corp,
        Some(b_jkt),
        jan_date,
        cn1.amount,
        Decimal::ZERO,
        &cn1.currency,
    )
    .expect("je cn1");
    AccountingRepo::post_journal_entry(&pool, &je_cn1)
        .await
        .expect("post je cn1");

    let dn2 = AdjustmentRepo::create_adjustment(
        &pool,
        CreateAdjustmentInput {
            invoice_id: inv2.id,
            adjustment_type: AdjustmentType::DebitNote,
            amount: Decimal::from_str("100000.0000").expect("100k"),
            reason: "Biaya tambahan".to_string(),
            sla_target_percent: None,
            sla_downtime_minutes: None,
            sla_period_minutes: None,
            idempotency_key: "acc-dn-2".to_string(),
            created_by: None,
            trace_id: "trace-acc-dn".to_string(),
        },
    )
    .await
    .expect("dn2");
    let je_dn2 = build_debit_note_journal(
        dn2.id,
        &dn2.note_number,
        c_res,
        Some(b_sby),
        may_date,
        dn2.amount,
        Decimal::ZERO,
        &dn2.currency,
    )
    .expect("je dn2");
    AccountingRepo::post_journal_entry(&pool, &je_dn2)
        .await
        .expect("post je dn2");

    let recon = AccountingRepo::reconcile_ar_subledger(&pool)
        .await
        .expect("recon");
    assert_eq!(recon.operational_ar_balance.to_string(), "1600000.0000");
    assert_eq!(recon.gl_ar_balance.to_string(), "1600000.0000");
    assert_eq!(recon.discrepancy.to_string(), "0.0000");

    let as_of = NaiveDate::from_ymd_opt(2026, 5, 15).expect("as_of");
    let aging_all = AccountingRepo::ar_aging_report(
        &pool,
        ArAgingFilter {
            as_of_date: Some(as_of),
            ..Default::default()
        },
    )
    .await
    .expect("aging all");
    assert_eq!(aging_all.bucket_over_90_total.to_string(), "500000.0000");
    assert_eq!(aging_all.bucket_0_30_total.to_string(), "1100000.0000");
    assert_eq!(
        aging_all.grand_total_outstanding.to_string(),
        "1600000.0000"
    );

    let aging_filtered = AccountingRepo::ar_aging_report(
        &pool,
        ArAgingFilter {
            as_of_date: Some(as_of),
            customer_segment: Some("corporate".to_string()),
            branch_id: Some(b_jkt),
            sales_user_id: Some(sales_a),
        },
    )
    .await
    .expect("aging filtered");
    assert_eq!(aging_filtered.rows.len(), 1);
    assert_eq!(
        aging_filtered.grand_total_outstanding.to_string(),
        "500000.0000"
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn journal_reference_types_lookup_enforces_fk_and_supports_extensibility(pool: PgPool) {
    // 1. All 17 active reference types must be seeded in journal_reference_types
    let expected_codes = [
        "invoice_issued",
        "payment_received",
        "deposit_applied",
        "credit_note_approved",
        "debit_note_approved",
        "deferred_revenue_recognition",
        "inventory_inbound",
        "inventory_consumed",
        "inventory_scrap",
        "inventory_returned",
        "cpe_replacement_penalty",
        "inventory_opname_adjustment",
        "manual_journal",
        "ap_bill_recorded",
        "ap_bill_paid",
        "fixed_asset_acquired",
        "fixed_asset_depreciation",
    ];

    let seeded_codes: Vec<String> =
        sqlx::query_scalar("SELECT code FROM journal_reference_types ORDER BY code")
            .fetch_all(&pool)
            .await
            .expect("query journal_reference_types");
    for code in expected_codes {
        assert!(
            seeded_codes.iter().any(|c| c == code),
            "missing seeded journal_reference_types code: {code}"
        );
    }

    // 2. Old CHECK constraint must be dropped and FK constraint must exist
    let check_exists: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM pg_constraint WHERE conname = 'journal_entries_reference_type_check')",
    )
    .fetch_one(&pool)
    .await
    .expect("check constraint lookup");
    assert!(
        !check_exists,
        "journal_entries_reference_type_check must be replaced by FK"
    );

    let fk_exists: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM pg_constraint WHERE conname = 'journal_entries_reference_type_fkey' AND contype = 'f')",
    )
    .fetch_one(&pool)
    .await
    .expect("fk constraint lookup");
    assert!(fk_exists, "journal_entries_reference_type_fkey must exist");

    // 3. Valid registered reference_type succeeds
    let mut ok_tx = pool.begin().await.expect("begin ok_tx");
    let ok_je_id = Uuid::new_v4();
    sqlx::query(
        r#"
        INSERT INTO journal_entries (
            id, entry_number, entry_date, reference_type, reference_id,
            currency, description, total_debit, total_credit, idempotency_key
        )
        VALUES ($1, 'JE-FK-OK-1', '2026-03-01', 'invoice_issued', $2, 'IDR', 'Valid ref type', 100.0000, 100.0000, 'fk-ok-1')
        "#,
    )
    .bind(ok_je_id)
    .bind(Uuid::new_v4())
    .execute(&mut *ok_tx)
    .await
    .expect("valid reference_type must be accepted");
    sqlx::query(
        "INSERT INTO journal_entry_lines (journal_entry_id, account_code, debit, credit, memo) VALUES ($1, '1120', 100.0000, 0, 'dr'), ($1, '4110', 0, 100.0000, 'cr')",
    )
    .bind(ok_je_id)
    .execute(&mut *ok_tx)
    .await
    .expect("lines");
    ok_tx.commit().await.expect("commit valid je");

    // 4. Unregistered reference_type is rejected by FK constraint
    let bad_insert = sqlx::query(
        r#"
        INSERT INTO journal_entries (
            id, entry_number, entry_date, reference_type, reference_id,
            currency, description, total_debit, total_credit, idempotency_key
        )
        VALUES ($1, 'JE-FK-BAD-1', '2026-03-01', 'unregistered_future_type', $2, 'IDR', 'Invalid ref type', 100.0000, 100.0000, 'fk-bad-1')
        "#,
    )
    .bind(Uuid::new_v4())
    .bind(Uuid::new_v4())
    .execute(&pool)
    .await;
    assert!(
        bad_insert.is_err(),
        "unregistered reference_type must be rejected by FK"
    );

    // 5. Adding a new domain reference_type via INSERT ON CONFLICT DO NOTHING works without ALTER TABLE
    sqlx::query(
        r#"
        INSERT INTO journal_reference_types (code, description)
        VALUES ('partner_commission_settled', 'Settlement of reseller/partner commission')
        ON CONFLICT (code) DO NOTHING
        "#,
    )
    .execute(&pool)
    .await
    .expect("insert new reference type");

    let mut ext_tx = pool.begin().await.expect("begin ext_tx");
    let ext_je_id = Uuid::new_v4();
    sqlx::query(
        r#"
        INSERT INTO journal_entries (
            id, entry_number, entry_date, reference_type, reference_id,
            currency, description, total_debit, total_credit, idempotency_key
        )
        VALUES ($1, 'JE-FK-EXT-1', '2026-03-02', 'partner_commission_settled', $2, 'IDR', 'New ref type', 50.0000, 50.0000, 'fk-ext-1')
        "#,
    )
    .bind(ext_je_id)
    .bind(Uuid::new_v4())
    .execute(&mut *ext_tx)
    .await
    .expect("newly inserted reference_type must be accepted");
    sqlx::query(
        "INSERT INTO journal_entry_lines (journal_entry_id, account_code, debit, credit, memo) VALUES ($1, '5220', 50.0000, 0, 'dr'), ($1, '2150', 0, 50.0000, 'cr')",
    )
    .bind(ext_je_id)
    .execute(&mut *ext_tx)
    .await
    .expect("ext lines");
    ext_tx.commit().await.expect("commit ext je");

    // 6. ON DELETE RESTRICT prevents deleting referenced lookup row
    let delete_referenced = sqlx::query(
        "DELETE FROM journal_reference_types WHERE code = 'partner_commission_settled'",
    )
    .execute(&pool)
    .await;
    assert!(
        delete_referenced.is_err(),
        "ON DELETE RESTRICT must block deleting a referenced journal_reference_types row"
    );
}
