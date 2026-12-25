use rust_decimal::Decimal;
use sqlx::PgPool;
use telcore_core::verify_outbound_webhook_signature;
use telcore_core::{ApprovalRuleStep, MasterKey};
use telcore_db::platform::enterprise::*;
use uuid::Uuid;

#[sqlx::test(migrations = "./migrations")]
async fn multi_entity_isolation_approval_builder_api_key_and_webhook_retries_e2e(pool: PgPool) {
    let master_key = MasterKey::from_bytes([0x55; 32]);

    // 1. Multi-Entity isolation (NPWP, invoice numbers, tax report)
    let ent_a = create_legal_entity(
        &pool,
        CreateLegalEntityInput {
            code: "PT-ALPHA".into(),
            name: "PT Alpha Net".into(),
            entity_kind: "subsidiary".into(),
            parent_entity_id: None,
            npwp: "01.111.111.1-111.000".into(),
            tax_address: "Medan".into(),
            invoice_prefix: "ALPHA".into(),
        },
    )
    .await
    .expect("ent_a");
    let ent_b = create_legal_entity(
        &pool,
        CreateLegalEntityInput {
            code: "PT-BETA".into(),
            name: "PT Beta Reseller".into(),
            entity_kind: "reseller".into(),
            parent_entity_id: Some(ent_a.id),
            npwp: "02.222.222.2-222.000".into(),
            tax_address: "Jakarta".into(),
            invoice_prefix: "BETA".into(),
        },
    )
    .await
    .expect("ent_b");

    let inv_a1 = allocate_entity_invoice_number(&pool, ent_a.id, "202612")
        .await
        .expect("a1");
    let inv_b1 = allocate_entity_invoice_number(&pool, ent_b.id, "202612")
        .await
        .expect("b1");
    assert_eq!(inv_a1, "INV-ALPHA-202612-000001");
    assert_eq!(inv_b1, "INV-BETA-202612-000001");

    // Seed minimal customer/subscription/invoices for each entity to verify isolated tax report
    let br_a: Uuid = sqlx::query_scalar(
        "INSERT INTO branches (code, name, legal_entity_id) VALUES ('BR-EA', 'Cabang A', $1) RETURNING id",
    )
    .bind(ent_a.id)
    .fetch_one(&pool)
    .await
    .expect("br_a");
    let cust_id: Uuid = sqlx::query_scalar(
        "INSERT INTO customers (customer_code, customer_type, full_name, phone, billing_address)
         VALUES ('CUST-E28', 'residential', 'Budi Multi', '081200028', 'Medan') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .expect("cust");
    let loc_id: Uuid = sqlx::query_scalar(
        "INSERT INTO customer_service_locations (customer_id, branch_id, site_label, installation_address)
         VALUES ($1, $2, 'Home', 'Medan') RETURNING id",
    )
    .bind(cust_id)
    .bind(br_a)
    .fetch_one(&pool)
    .await
    .expect("loc");
    let pkg_id: Uuid = sqlx::query_scalar(
        "INSERT INTO service_packages (code, name, download_mbps, upload_mbps, otc_amount, mrc_amount, sla_tier, radius_profile)
         VALUES ('PKG-E28', 'Fiber 50', 50, 50, 0, 100000, 'silver', 'prof-50') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .expect("pkg");
    let sub_id: Uuid = sqlx::query_scalar(
        "INSERT INTO subscriptions (subscription_code, customer_id, service_location_id, package_id, status)
         VALUES ('SUB-E28', $1, $2, $3, 'active') RETURNING id",
    )
    .bind(cust_id)
    .bind(loc_id)
    .bind(pkg_id)
    .fetch_one(&pool)
    .await
    .expect("sub");

    sqlx::query(
        "INSERT INTO invoices (invoice_number, subscription_id, customer_id, legal_entity_id, idempotency_key,
         billing_model, billing_cycle_type, period_start, period_end, issue_date, due_date, currency, subtotal_amount, discount_amount, total_amount, billable_days, cycle_days, status)
         VALUES ($1, $2, $3, $4, 'idem-ea-1', 'postpaid', 'calendar_first', '2026-12-01', '2026-12-31', '2026-12-01', '2026-12-15', 'IDR', 100000, 0, 111000, 31, 31, 'issued')",
    )
    .bind(&inv_a1)
    .bind(sub_id)
    .bind(cust_id)
    .bind(ent_a.id)
    .execute(&pool)
    .await
    .expect("inv a");

    sqlx::query(
        "INSERT INTO invoices (invoice_number, subscription_id, customer_id, legal_entity_id, idempotency_key,
         billing_model, billing_cycle_type, period_start, period_end, issue_date, due_date, currency, subtotal_amount, discount_amount, total_amount, billable_days, cycle_days, status)
         VALUES ($1, $2, $3, $4, 'idem-eb-1', 'postpaid', 'calendar_first', '2026-12-01', '2026-12-31', '2026-12-01', '2026-12-15', 'IDR', 500000, 0, 555000, 31, 31, 'issued')",
    )
    .bind(&inv_b1)
    .bind(sub_id)
    .bind(cust_id)
    .bind(ent_b.id)
    .execute(&pool)
    .await
    .expect("inv b");

    let tax_a = entity_tax_report_summary(&pool, ent_a.id)
        .await
        .expect("tax a");
    let tax_b = entity_tax_report_summary(&pool, ent_b.id)
        .await
        .expect("tax b");
    assert_eq!(tax_a.npwp, "011111111111000");
    assert_eq!(tax_a.tax_amount, Decimal::from(11000));
    assert_eq!(tax_b.npwp, "022222222222000");
    assert_eq!(tax_b.tax_amount, Decimal::from(55000));

    // 2. Custom Approval Workflow Builder (2-step dynamic threshold)
    let wf = create_approval_workflow(
        &pool,
        CreateApprovalWorkflowInput {
            legal_entity_id: Some(ent_a.id),
            name: "Diskon Enterprise".into(),
            resource_type: "discount".into(),
            steps: vec![
                ApprovalRuleStep {
                    step_order: 1,
                    approver_role: "branch_manager".into(),
                    min_threshold: Decimal::from(10),
                    max_threshold: None,
                },
                ApprovalRuleStep {
                    step_order: 2,
                    approver_role: "finance_director".into(),
                    min_threshold: Decimal::from(25),
                    max_threshold: None,
                },
            ],
        },
    )
    .await
    .expect("wf");

    let req = submit_approval_request(
        &pool,
        SubmitApprovalRequestInput {
            legal_entity_id: Some(ent_a.id),
            workflow_id: wf.id,
            resource_id: Uuid::new_v4(),
            metric_value: Decimal::from(30),
            requested_by: None,
        },
    )
    .await
    .expect("req");
    assert_eq!(req.status, "pending");
    assert_eq!(req.total_steps, 2);

    let step1 = decide_approval_request(
        &pool,
        req.id,
        DecideApprovalInput {
            approve: true,
            actor_id: None,
            actor_role: "branch_manager".into(),
            notes: Some("OK L1".into()),
        },
    )
    .await
    .expect("step1");
    assert_eq!(step1.status, "pending");
    assert_eq!(step1.current_step, 2);

    let step2 = decide_approval_request(
        &pool,
        req.id,
        DecideApprovalInput {
            approve: true,
            actor_id: None,
            actor_role: "finance_director".into(),
            notes: Some("OK L2".into()),
        },
    )
    .await
    .expect("step2");
    assert_eq!(step2.status, "approved");

    // 3. Public API Key create -> verify -> revoke
    let key = create_public_api_key(
        &pool,
        CreatePublicApiKeyInput {
            legal_entity_id: ent_a.id,
            name: "ERP Integrator".into(),
            scopes: vec!["read".into(), "webhooks".into()],
            created_by: None,
        },
    )
    .await
    .expect("key");
    let verified = verify_public_api_key(&pool, &key.plaintext_key)
        .await
        .expect("verify")
        .expect("some");
    assert_eq!(verified.entity_code, "PT-ALPHA");

    revoke_public_api_key(&pool, key.id).await.expect("revoke");
    assert!(verify_public_api_key(&pool, &key.plaintext_key)
        .await
        .expect("verify2")
        .is_none());

    // 4. Outbound Webhook subscription + HMAC + retry backoff + delivery logs
    let sub = create_webhook_subscription(
        &pool,
        &master_key,
        CreateWebhookSubscriptionInput {
            legal_entity_id: ent_a.id,
            name: "Billing Listener".into(),
            target_url: "https://partner.example.com/webhooks/telcore".into(),
            event_types: vec!["invoice.paid".into(), "customer.activated".into()],
            signing_secret: "whsec_partner_secret_123".into(),
            max_attempts: Some(3),
            created_by: None,
        },
    )
    .await
    .expect("sub");

    let payload = serde_json::json!({ "invoice_number": inv_a1, "amount": "111000" });
    let deliveries = enqueue_webhook_event(
        &pool,
        &master_key,
        ent_a.id,
        "invoice.paid",
        payload.clone(),
    )
    .await
    .expect("enqueue");
    assert_eq!(deliveries.len(), 1);
    let d = &deliveries[0];
    let payload_bytes = serde_json::to_vec(&payload).unwrap();
    assert!(verify_outbound_webhook_signature(
        "whsec_partner_secret_123",
        d.timestamp_unix,
        &payload_bytes,
        &d.signature
    ));

    // Attempt 1 fails with 503 -> retrying with backoff
    let r1 = record_webhook_delivery_attempt(&pool, d.id, Some(503), Some("upstream timeout"))
        .await
        .expect("r1");
    assert_eq!(r1.status, "retrying");
    assert_eq!(r1.attempts, 1);
    assert!(r1.next_attempt_at > r1.created_at);

    // Attempt 2 succeeds with 200 -> delivered
    let r2 = record_webhook_delivery_attempt(&pool, d.id, Some(200), None)
        .await
        .expect("r2");
    assert_eq!(r2.status, "delivered");
    assert_eq!(r2.attempts, 2);
    assert!(r2.delivered_at.is_some());

    let logs = list_webhook_deliveries(&pool, sub.id).await.expect("logs");
    assert_eq!(logs.len(), 1);
}
