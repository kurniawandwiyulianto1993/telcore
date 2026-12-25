use chrono::{Duration, Utc};
use rust_decimal::Decimal;
use sqlx::PgPool;
use telcore_core::CustomerSegmentFilter;
use telcore_core::COA_ACCOUNTS_RECEIVABLE;
use telcore_core::COA_SERVICE_REVENUE;
use telcore_db::platform::analytics::*;
use uuid::Uuid;

fn d(s: &str) -> Decimal {
    Decimal::from_str_exact(s).unwrap()
}

#[sqlx::test(migrations = "./migrations")]
async fn executive_kpis_match_subledger_invoices_payments_and_sla_across_filters(pool: PgPool) {
    let suffix = Uuid::new_v4().simple().to_string()[..6].to_uppercase();
    let today = Utc::now().date_naive();

    let branch_id = Uuid::new_v4();
    sqlx::query("INSERT INTO branches (id, code, name, is_active) VALUES ($1, $2, $3, true)")
        .bind(branch_id)
        .bind(format!("AN{}", &suffix[..4]))
        .bind(format!("Analytics Branch {suffix}"))
        .execute(&pool)
        .await
        .expect("branch");

    let pkg_res_id = Uuid::new_v4();
    let pkg_corp_id = Uuid::new_v4();
    for (pid, code, name, mrc, tier) in [
        (
            pkg_res_id,
            format!("ANRES{suffix}"),
            "Home 50M",
            d("300000.0000"),
            "bronze",
        ),
        (
            pkg_corp_id,
            format!("ANCORP{suffix}"),
            "Dedicated 200M",
            d("1000000.0000"),
            "gold",
        ),
    ] {
        sqlx::query(
            r#"
            INSERT INTO service_packages (
                id, code, name, download_mbps, upload_mbps, currency,
                otc_amount, mrc_amount, sla_tier, radius_profile, is_active
            )
            VALUES ($1, $2, $3, 100, 100, 'IDR', 0, $4, $5, 'prof-an', true)
            "#,
        )
        .bind(pid)
        .bind(code)
        .bind(name)
        .bind(mrc)
        .bind(tier)
        .execute(&pool)
        .await
        .expect("package");
    }

    let c_res_id = Uuid::new_v4();
    let c_corp_id = Uuid::new_v4();
    let c_churn_id = Uuid::new_v4();
    for (cid, code, ctype, name) in [
        (
            c_res_id,
            format!("CRES-{suffix}"),
            "residential",
            "Andi Res",
        ),
        (
            c_corp_id,
            format!("CCORP-{suffix}"),
            "corporate",
            "PT Maju Fiber",
        ),
        (
            c_churn_id,
            format!("CCHURN-{suffix}"),
            "residential",
            "Budi Churn",
        ),
    ] {
        sqlx::query(
            r#"
            INSERT INTO customers (
                id, customer_code, customer_type, full_name, phone, billing_address, is_active
            )
            VALUES ($1, $2, $3, $4, '0812000000', 'Jl. Analytics', true)
            "#,
        )
        .bind(cid)
        .bind(code)
        .bind(ctype)
        .bind(name)
        .execute(&pool)
        .await
        .expect("customer");
    }

    let loc_res_id = Uuid::new_v4();
    let loc_corp_id = Uuid::new_v4();
    let loc_churn_id = Uuid::new_v4();
    for (lid, cid, label) in [
        (loc_res_id, c_res_id, "Rumah"),
        (loc_corp_id, c_corp_id, "HQ"),
        (loc_churn_id, c_churn_id, "Rumah Lama"),
    ] {
        sqlx::query(
            r#"
            INSERT INTO customer_service_locations (
                id, customer_id, branch_id, site_label, installation_address, is_active
            )
            VALUES ($1, $2, $3, $4, 'Jl. Site', true)
            "#,
        )
        .bind(lid)
        .bind(cid)
        .bind(branch_id)
        .bind(label)
        .execute(&pool)
        .await
        .expect("location");
    }

    let sub_res_id = Uuid::new_v4();
    let sub_corp_id = Uuid::new_v4();
    let sub_churn_id = Uuid::new_v4();
    for (sid, code, cid, lid, pid, status, disc) in [
        (
            sub_res_id,
            format!("SRES-{suffix}"),
            c_res_id,
            loc_res_id,
            pkg_res_id,
            "active",
            d("0.0000"),
        ),
        (
            sub_corp_id,
            format!("SCORP-{suffix}"),
            c_corp_id,
            loc_corp_id,
            pkg_corp_id,
            "active",
            d("100000.0000"),
        ),
        (
            sub_churn_id,
            format!("SCHURN-{suffix}"),
            c_churn_id,
            loc_churn_id,
            pkg_res_id,
            "terminated",
            d("0.0000"),
        ),
    ] {
        sqlx::query(
            r#"
            INSERT INTO subscriptions (
                id, subscription_code, customer_id, service_location_id, package_id,
                status, discount_amount, effective_date
            )
            VALUES ($1, $2, $3, $4, $5, $6, $7, NOW())
            "#,
        )
        .bind(sid)
        .bind(code)
        .bind(cid)
        .bind(lid)
        .bind(pid)
        .bind(status)
        .bind(disc)
        .execute(&pool)
        .await
        .expect("subscription");

        // Record activation history
        sqlx::query(
            r#"
            INSERT INTO subscription_status_history (
                subscription_id, from_status, to_status, effective_date, request_id
            )
            VALUES ($1, 'provisioning', 'active', NOW(), $2)
            "#,
        )
        .bind(sid)
        .bind(format!("req-act-{sid}"))
        .execute(&pool)
        .await
        .expect("act history");
    }

    // Record termination history for sub_churn
    sqlx::query(
        r#"
        INSERT INTO subscription_status_history (
            subscription_id, from_status, to_status, effective_date, request_id
        )
        VALUES ($1, 'active', 'terminated', NOW(), $2)
        "#,
    )
    .bind(sub_churn_id)
    .bind(format!("req-term-{suffix}"))
    .execute(&pool)
    .await
    .expect("term history");

    // Insert 2 invoices + balanced sub-ledger journal entries + settled payments
    // Residential: invoiced 300,000, paid 300,000
    // Corporate: invoiced 900,000, paid 450,000
    let inv_res_id = Uuid::new_v4();
    let inv_corp_id = Uuid::new_v4();
    for (inv_id, inv_no, sub_id, cust_id, total, paid) in [
        (
            inv_res_id,
            format!("INV-AN-RES-{suffix}"),
            sub_res_id,
            c_res_id,
            d("300000.0000"),
            d("300000.0000"),
        ),
        (
            inv_corp_id,
            format!("INV-AN-CORP-{suffix}"),
            sub_corp_id,
            c_corp_id,
            d("900000.0000"),
            d("450000.0000"),
        ),
    ] {
        let status = if paid >= total {
            "paid"
        } else {
            "partially_paid"
        };
        sqlx::query(
            r#"
            INSERT INTO invoices (
                id, invoice_number, subscription_id, customer_id, branch_id, idempotency_key,
                billing_model, billing_cycle_type, period_start, period_end, issue_date, due_date,
                currency, subtotal_amount, discount_amount, total_amount, paid_amount, status,
                is_prorated, billable_days, cycle_days
            )
            VALUES (
                $1, $2, $3, $4, $5, $6,
                'prepaid', 'calendar_first', $7, $7, $7, $8,
                'IDR', $9, 0, $9, $10, $11,
                false, 30, 30
            )
            "#,
        )
        .bind(inv_id)
        .bind(&inv_no)
        .bind(sub_id)
        .bind(cust_id)
        .bind(branch_id)
        .bind(format!("idem-{inv_no}"))
        .bind(today)
        .bind(today + Duration::days(14))
        .bind(total)
        .bind(paid)
        .bind(status)
        .execute(&pool)
        .await
        .expect("invoice");

        // Balanced sub-ledger journal entry for invoice_issued
        let mut tx = pool.begin().await.expect("tx");
        let je_id = Uuid::new_v4();
        sqlx::query(
            r#"
            INSERT INTO journal_entries (
                id, entry_number, entry_date, reference_type, reference_id,
                customer_id, branch_id, currency, description,
                total_debit, total_credit, idempotency_key
            )
            VALUES ($1, $2, $3, 'invoice_issued', $4, $5, $6, 'IDR', 'Invoice issued', $7, $7, $8)
            "#,
        )
        .bind(je_id)
        .bind(format!("JE-{inv_no}"))
        .bind(today)
        .bind(inv_id)
        .bind(cust_id)
        .bind(branch_id)
        .bind(total)
        .bind(format!("je-idem-{inv_no}"))
        .execute(&mut *tx)
        .await
        .expect("je");

        sqlx::query(
            r#"
            INSERT INTO journal_entry_lines (
                journal_entry_id, account_code, memo, debit, credit
            )
            VALUES
                ($1, $2, 'AR', $4, 0),
                ($1, $3, 'Revenue', 0, $4)
            "#,
        )
        .bind(je_id)
        .bind(COA_ACCOUNTS_RECEIVABLE)
        .bind(COA_SERVICE_REVENUE)
        .bind(total)
        .execute(&mut *tx)
        .await
        .expect("je lines");
        tx.commit().await.expect("commit je");

        // Settled payment matching paid_amount
        sqlx::query(
            r#"
            INSERT INTO payments (
                invoice_id, customer_id, channel, amount, applied_amount, overpayment_amount,
                currency, status, idempotency_key
            )
            VALUES ($1, $2, 'va_static', $3, $3, 0, 'IDR', 'settled', $4)
            "#,
        )
        .bind(inv_id)
        .bind(cust_id)
        .bind(paid)
        .bind(format!("pay-idem-{inv_no}"))
        .execute(&pool)
        .await
        .expect("payment");
    }

    // Insert 2 tickets: 1 SLA compliant (30m <= 240m), 1 SLA breached (300m > 240m)
    sqlx::query(
        r#"
        INSERT INTO tickets (
            ticket_number, ticket_type, category, subject, description, status,
            impact, urgency, priority, branch_id, customer_id, subscription_id,
            calendar_mode, response_target_minutes, resolution_target_minutes,
            created_at, resolved_at
        )
        VALUES
            ($1, 'incident', 'los_red_light', 'LOS Compliant', 'desc', 'resolved',
             'medium', 'medium', 'p3', $3, $4, $5, '24x7', 30, 240,
             NOW() - INTERVAL '1 hour', NOW() - INTERVAL '30 minutes'),
            ($2, 'incident', 'los_red_light', 'LOS Breached', 'desc', 'resolved',
             'high', 'high', 'p1', $3, $6, $7, '24x7', 15, 240,
             NOW() - INTERVAL '6 hours', NOW() - INTERVAL '1 hour')
        "#,
    )
    .bind(format!("TKT-AN-OK-{suffix}"))
    .bind(format!("TKT-AN-BR-{suffix}"))
    .bind(branch_id)
    .bind(c_res_id)
    .bind(sub_res_id)
    .bind(c_corp_id)
    .bind(sub_corp_id)
    .execute(&pool)
    .await
    .expect("tickets");

    // Query all segments for branch_id
    let report = get_executive_kpis(
        &pool,
        ExecutiveKpiQuery {
            period_start: today - Duration::days(1),
            period_end: today,
            branch_id: Some(branch_id),
            allowed_branch_ids: None,
            customer_segment: CustomerSegmentFilter::All,
        },
    )
    .await
    .expect("kpi report");

    // MRR = 300,000 + (1,000,000 - 100,000) = 1,200,000
    assert_eq!(report.mrr, d("1200000.0000"));
    assert_eq!(report.active_customers, 2);
    assert_eq!(report.active_subscriptions, 2);
    assert_eq!(report.arpu, d("600000.00"));
    assert_eq!(report.new_subscriptions, 3);
    assert_eq!(report.churned_subscriptions, 1);
    assert_eq!(report.net_subscription_growth, 2);
    assert_eq!(report.churn_rate_percent, d("33.33"));
    // Invoices & Sub-ledger match 1:1
    assert_eq!(report.total_invoiced, d("1200000.0000"));
    assert_eq!(report.subledger_ar_billed, d("1200000.0000"));
    assert_eq!(report.total_collected, d("750000.0000"));
    assert_eq!(report.subledger_settled_payments, d("750000.0000"));
    assert_eq!(report.collection_ratio_percent, d("62.50"));
    // SLA = 1 compliant / 2 total = 50.00%
    assert_eq!(report.total_tickets, 2);
    assert_eq!(report.sla_compliant_tickets, 1);
    assert_eq!(report.sla_breached_tickets, 1);
    assert_eq!(report.sla_compliance_percent, d("50.00"));
    assert_eq!(report.segment_breakdown.len(), 2);
    assert_eq!(report.branch_breakdown.len(), 1);

    // Filter by corporate segment only
    let corp_only = get_executive_kpis(
        &pool,
        ExecutiveKpiQuery {
            period_start: today - Duration::days(1),
            period_end: today,
            branch_id: Some(branch_id),
            allowed_branch_ids: None,
            customer_segment: CustomerSegmentFilter::Corporate,
        },
    )
    .await
    .expect("corp report");
    assert_eq!(corp_only.mrr, d("900000.0000"));
    assert_eq!(corp_only.active_customers, 1);
    assert_eq!(corp_only.total_invoiced, d("900000.0000"));
    assert_eq!(corp_only.total_collected, d("450000.0000"));
    assert_eq!(corp_only.collection_ratio_percent, d("50.00"));
    assert_eq!(corp_only.total_tickets, 1);
    assert_eq!(corp_only.sla_compliance_percent, d("0.00"));
}

#[sqlx::test(migrations = "./migrations")]
async fn executive_dashboard_query_p95_latency_stays_under_200ms(pool: PgPool) {
    let today = Utc::now().date_naive();
    let mut samples = Vec::with_capacity(20);
    for _ in 0..20 {
        let report = get_executive_kpis(
            &pool,
            ExecutiveKpiQuery {
                period_start: today - Duration::days(30),
                period_end: today,
                branch_id: None,
                allowed_branch_ids: None,
                customer_segment: CustomerSegmentFilter::All,
            },
        )
        .await
        .expect("kpi report");
        samples.push(report.query_duration_ms);
    }
    samples.sort_unstable();
    let p95_idx = (samples.len() * 95).div_ceil(100) - 1;
    let p95_ms = samples[p95_idx.min(samples.len() - 1)];
    assert!(
        p95_ms < 200,
        "expected executive dashboard p95 < 200ms, got {p95_ms}ms (samples: {samples:?})"
    );
}
