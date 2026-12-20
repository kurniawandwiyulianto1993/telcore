use sqlx::PgPool;
#[allow(unused_imports)]
use telcore_db::crm::customer_portal::*;
use uuid::Uuid;

use telcore_db::test_fixtures::{
    seed_active_subscription, seed_customer, seed_service_location, seed_user,
};

async fn seed_customer_fixture(
    pool: &PgPool,
    suffix: &str,
    branch_id: Uuid,
    package_id: Uuid,
) -> (Uuid, Uuid, Uuid, Uuid, Uuid) {
    let user_id = seed_user(
        pool,
        &format!("portal_{suffix}"),
        &format!("portal_{suffix}@example.com"),
    )
    .await;
    let customer_id = seed_customer(
        pool,
        &format!("CUST-{suffix}"),
        &format!("Customer {suffix}"),
    )
    .await;

    bind_user_to_customer_portal(pool, user_id, customer_id)
        .await
        .expect("bind portal user");

    let loc_id = seed_service_location(pool, customer_id, branch_id, "Rumah Utama").await;
    let sub_id = seed_active_subscription(
        pool,
        &format!("SUB-{suffix}"),
        customer_id,
        loc_id,
        package_id,
    )
    .await;

    let inv_id: Uuid = sqlx::query_scalar(
        r#"
        INSERT INTO invoices (
            invoice_number, subscription_id, customer_id, idempotency_key,
            billing_model, billing_cycle_type, period_start, period_end,
            issue_date, due_date, subtotal_amount, discount_amount, total_amount,
            status, is_prorated, billable_days, cycle_days
        )
        VALUES (
            $1, $2, $3, $4,
            'prepaid', 'calendar_first', '2026-12-01', '2026-12-31',
            '2026-12-01', '2026-12-10', 300000.0000, 0.0000, 333000.0000,
            'issued', FALSE, 31, 31
        )
        RETURNING id
        "#,
    )
    .bind(format!("INV-202612-{suffix}"))
    .bind(sub_id)
    .bind(customer_id)
    .bind(format!("idem-inv-{suffix}"))
    .fetch_one(pool)
    .await
    .expect("insert invoice");

    sqlx::query(
        r#"
        INSERT INTO invoice_items (invoice_id, item_kind, description, quantity, unit_amount, line_amount)
        VALUES ($1, 'package_mrc', 'Paket Fiber 50 Mbps', 1, 300000.0000, 300000.0000)
        "#,
    )
    .bind(inv_id)
    .execute(pool)
    .await
    .expect("insert invoice item");

    let ticket = create_portal_ticket(
        pool,
        customer_id,
        user_id,
        PortalCreateTicketInput {
            category: "connectivity_down".to_string(),
            subject: format!("Gangguan {suffix}"),
            description: "Modem merah".to_string(),
            subscription_id: Some(sub_id),
        },
    )
    .await
    .expect("create ticket");

    // Add an internal NOC note that MUST NOT leak to customer portal
    sqlx::query(
        r#"
        INSERT INTO ticket_comments (ticket_id, visibility, body)
        VALUES ($1, 'internal', 'INTERNAL NOC: Secret escalation note')
        "#,
    )
    .bind(ticket.id)
    .execute(pool)
    .await
    .expect("insert internal note");

    (user_id, customer_id, sub_id, inv_id, ticket.id)
}

#[sqlx::test(migrations = "./migrations")]
async fn customer_portal_isolation_and_anti_idor_enforced(pool: PgPool) {
    let branch_id: Uuid = sqlx::query_scalar(
        "INSERT INTO branches (code, name) VALUES ('MDN', 'Medan') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .expect("insert branch");

    let pkg_50: Uuid = sqlx::query_scalar(
        r#"
        INSERT INTO service_packages (code, name, download_mbps, upload_mbps, otc_amount, mrc_amount, sla_tier, radius_profile)
        VALUES ('HOME-50', 'Fiber Home 50 Mbps', 50, 25, 150000, 300000, 'silver', 'home-50m')
        RETURNING id
        "#,
    )
    .fetch_one(&pool)
    .await
    .expect("insert pkg 50");

    let pkg_100: Uuid = sqlx::query_scalar(
        r#"
        INSERT INTO service_packages (code, name, download_mbps, upload_mbps, otc_amount, mrc_amount, sla_tier, radius_profile)
        VALUES ('HOME-100', 'Fiber Home 100 Mbps', 100, 50, 150000, 480000, 'gold', 'home-100m')
        RETURNING id
        "#,
    )
    .fetch_one(&pool)
    .await
    .expect("insert pkg 100");

    let (alice_user, alice_cust, alice_sub, alice_inv, alice_tkt) =
        seed_customer_fixture(&pool, "ALICE", branch_id, pkg_50).await;
    let (_bob_user, bob_cust, bob_sub, bob_inv, bob_tkt) =
        seed_customer_fixture(&pool, "BOB", branch_id, pkg_50).await;

    assert_eq!(
        resolve_portal_customer_id(&pool, alice_user)
            .await
            .expect("resolve"),
        Some(alice_cust)
    );
    assert_ne!(alice_cust, bob_cust);

    // 1. Alice can access her own overview, invoice PDF, VA/QRIS payment, ticket (no internal notes), upgrade
    let overview = get_portal_overview(&pool, alice_cust)
        .await
        .expect("alice overview");
    assert_eq!(overview.subscriptions.len(), 1);
    assert_eq!(overview.subscriptions[0].connection_state, "online");
    assert_eq!(overview.unpaid_invoice_count, 1);

    let (_inv_no, pdf) = get_portal_invoice_pdf(&pool, alice_cust, alice_inv)
        .await
        .expect("alice pdf");
    assert!(pdf.starts_with(b"%PDF-"));

    let qris = initiate_portal_payment(&pool, alice_cust, alice_inv, "qris", "req-qris-1")
        .await
        .expect("alice qris");
    assert!(qris
        .qris_payload
        .as_deref()
        .unwrap_or("")
        .starts_with("000201"));

    let detail = get_portal_ticket_detail(&pool, alice_cust, alice_tkt)
        .await
        .expect("alice ticket detail");
    assert!(
        detail.comments.is_empty(),
        "internal NOC note must be hidden from customer portal"
    );

    let upgrade_opts = list_portal_upgrade_options(&pool, alice_cust, alice_sub)
        .await
        .expect("upgrade options");
    assert_eq!(upgrade_opts.len(), 1);
    assert_eq!(upgrade_opts[0].id, pkg_100);

    let upgrade = submit_portal_upgrade_request(
        &pool,
        alice_cust,
        alice_user,
        alice_sub,
        pkg_100,
        "next_cycle",
        Some("Butuh bandwidth lebih besar"),
        "req-upg-1",
    )
    .await
    .expect("alice upgrade");
    assert_eq!(upgrade.status, "scheduled");

    // 2. ANTI-IDOR: Alice MUST be blocked (Forbidden) from accessing ANY of Bob's resources
    assert!(matches!(
        get_portal_invoice_pdf(&pool, alice_cust, bob_inv).await,
        Err(PortalDbError::Forbidden(_))
    ));
    assert!(matches!(
        initiate_portal_payment(&pool, alice_cust, bob_inv, "va_bca", "req-idor-1").await,
        Err(PortalDbError::Forbidden(_))
    ));
    assert!(matches!(
        get_portal_ticket_detail(&pool, alice_cust, bob_tkt).await,
        Err(PortalDbError::Forbidden(_))
    ));
    assert!(matches!(
        add_portal_ticket_reply(&pool, alice_cust, alice_user, bob_tkt, "IDOR reply").await,
        Err(PortalDbError::Forbidden(_))
    ));
    assert!(matches!(
        create_portal_ticket(
            &pool,
            alice_cust,
            alice_user,
            PortalCreateTicketInput {
                category: "slow_speed".to_string(),
                subject: "IDOR ticket".to_string(),
                description: "Attempting cross-account sub".to_string(),
                subscription_id: Some(bob_sub),
            },
        )
        .await,
        Err(PortalDbError::Forbidden(_))
    ));
    assert!(matches!(
        list_portal_upgrade_options(&pool, alice_cust, bob_sub).await,
        Err(PortalDbError::Forbidden(_))
    ));
    assert!(matches!(
        submit_portal_upgrade_request(
            &pool,
            alice_cust,
            alice_user,
            bob_sub,
            pkg_100,
            "immediate_prorata",
            None,
            "req-idor-upg",
        )
        .await,
        Err(PortalDbError::Forbidden(_))
    ));
}
