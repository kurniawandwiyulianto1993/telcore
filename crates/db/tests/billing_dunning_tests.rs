use chrono::NaiveDate;
use rust_decimal::Decimal;
use sqlx::PgPool;
use std::str::FromStr;
use telcore_db::billing::dunning::*;
use telcore_db::platform::audit::{AuditLogFilter, AuditRepo};
use telcore_db::test_fixtures::{
    seed_active_subscription, seed_branch, seed_customer, seed_package, seed_service_location,
};
use uuid::Uuid;

fn dec(s: &str) -> Decimal {
    Decimal::from_str(s).expect("valid decimal")
}

fn d(y: i32, m: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, day).expect("valid date")
}

async fn seed_active_subscription_with_invoice(
    pool: &PgPool,
    suffix: &str,
    due_date: NaiveDate,
    total_amount: Decimal,
) -> (Uuid, Uuid) {
    let branch_id = seed_branch(
        pool,
        &format!("BR-DUN-{suffix}"),
        &format!("Branch Dunning {suffix}"),
    )
    .await;
    let customer_id = seed_customer(
        pool,
        &format!("CUST-DUN-{suffix}"),
        &format!("Customer Dunning {suffix}"),
    )
    .await;
    let loc_id = seed_service_location(pool, customer_id, branch_id, "Home").await;
    let pkg_id = seed_package(
        pool,
        &format!("PKG-DUN-{suffix}"),
        "Fiber 50M",
        &total_amount.to_string(),
    )
    .await;
    let sub_id = seed_active_subscription(
        pool,
        &format!("SUB-DUN-{suffix}"),
        customer_id,
        loc_id,
        pkg_id,
    )
    .await;

    let inv_id: Uuid = sqlx::query_scalar!(
        r#"
            INSERT INTO invoices (
                invoice_number, subscription_id, customer_id, idempotency_key,
                billing_model, billing_cycle_type, period_start, period_end,
                issue_date, due_date, subtotal_amount, discount_amount, total_amount,
                status, billable_days, cycle_days
            )
            VALUES (
                $1, $2, $3, $4,
                'prepaid', 'calendar_first', $5, $6,
                $5, $7, $8, 0, $8,
                'issued', 30, 30
            )
            RETURNING id
            "#,
        format!("INV-DUN-{suffix}"),
        sub_id,
        customer_id,
        format!("idem-dun-{suffix}"),
        d(2026, 12, 1),
        d(2026, 12, 31),
        due_date,
        total_amount,
    )
    .fetch_one(pool)
    .await
    .expect("insert inv");

    (sub_id, inv_id)
}

#[sqlx::test(migrations = "./migrations")]
async fn ptp_skips_dunning_until_expiry_and_records_audit_log(pool: PgPool) {
    let (sub_id, inv_id) =
        seed_active_subscription_with_invoice(&pool, "PTP1", d(2026, 12, 10), dec("300000")).await;

    let ptp = create_promise_to_pay(
        &pool,
        CreatePromiseToPayInput {
            subscription_id: sub_id,
            invoice_id: Some(inv_id),
            promised_until: d(2026, 12, 18),
            reason: "Pelanggan janji bayar setelah gajian".into(),
            granted_by: None,
            granted_by_username: Some("cs_agent".into()),
            request_id: "req-ptp-1".into(),
        },
    )
    .await
    .expect("create ptp");
    assert_eq!(ptp.status, "active");

    // Verify append-only audit log written
    let audits = AuditRepo::list(
        &pool,
        AuditLogFilter {
            request_id: Some("req-ptp-1".into()),
            resource_type: Some("promise_to_pay".into()),
            branch_id: None,
            limit: 10,
        },
    )
    .await
    .expect("list audit");
    assert_eq!(audits.len(), 1);
    assert_eq!(audits[0].action, "promise_to_pay.granted");

    // Run dunning on 2026-12-16 (overdue 6d > grace 3d, but PTP valid until Dec 18) -> skipped!
    let run1 = run_dunning_cycle(
        &pool,
        RunDunningCycleInput {
            run_date: d(2026, 12, 16),
            policy_code: Some("default".into()),
            trace_id: "tr-ptp-skip".into(),
        },
    )
    .await
    .expect("run1");
    assert_eq!(run1.skipped_by_ptp, 1);
    assert_eq!(run1.suspended_count, 0);

    let status_after_run1: String =
        sqlx::query_scalar!("SELECT status FROM subscriptions WHERE id = $1", sub_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(status_after_run1, "active");

    // Run dunning on 2026-12-19 (after PTP expired) -> suspended + service.suspended outbox!
    let run2 = run_dunning_cycle(
        &pool,
        RunDunningCycleInput {
            run_date: d(2026, 12, 19),
            policy_code: Some("default".into()),
            trace_id: "tr-ptp-expire".into(),
        },
    )
    .await
    .expect("run2");
    assert_eq!(run2.suspended_count, 1);
    assert_eq!(run2.suspended_subscription_ids, vec![sub_id]);

    let status_after_run2: String =
        sqlx::query_scalar!("SELECT status FROM subscriptions WHERE id = $1", sub_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(status_after_run2, "suspended");
}

#[sqlx::test(migrations = "./migrations")]
async fn circuit_breaker_halts_anomalous_mass_isolation_in_db(pool: PgPool) {
    // Configure strict circuit breaker: max 20% with min_active_base = 2
    upsert_dunning_policy(
        &pool,
        UpsertDunningPolicyInput {
            code: "strict_cb".into(),
            name: "Strict Circuit Breaker".into(),
            reminder_offsets_days: vec![-5, -1, 1],
            grace_period_days: 2,
            late_fee_flat: dec("10000"),
            late_fee_percent: dec("2"),
            circuit_breaker_max_percent: dec("20"),
            circuit_breaker_min_active_base: 2,
        },
    )
    .await
    .expect("upsert policy");

    let (sub1, _) =
        seed_active_subscription_with_invoice(&pool, "CB1", d(2026, 12, 10), dec("200000")).await;
    let (sub2, _) =
        seed_active_subscription_with_invoice(&pool, "CB2", d(2026, 12, 10), dec("200000")).await;

    // Both active subscriptions (100% > 20%) are overdue -> circuit breaker trips!
    let summary = run_dunning_cycle(
        &pool,
        RunDunningCycleInput {
            run_date: d(2026, 12, 15),
            policy_code: Some("strict_cb".into()),
            trace_id: "tr-cb-trip".into(),
        },
    )
    .await
    .expect("run cb");

    assert!(summary.circuit_breaker_tripped);
    assert_eq!(summary.suspended_count, 0);
    assert_eq!(summary.circuit_breaker_ratio_percent, dec("100.0000"));

    for sub_id in [sub1, sub2] {
        let status: String =
            sqlx::query_scalar!("SELECT status FROM subscriptions WHERE id = $1", sub_id)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(status, "active");
    }
}
