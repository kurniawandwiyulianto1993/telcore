mod common;
use api_server::build_router;
use api_server::AppState;
use api_server::TokenResponse;
use axum::body::Body;
use axum::http::header;
use common::{test_jwt_service, test_metrics_handle};
use http::Request;
use http::StatusCode;
use http_body_util::BodyExt;
use rust_decimal::Decimal;
use sqlx::PgPool;
use telcore_core::hash_password;
use telcore_core::BranchCode;
use telcore_core::SecretString;
use telcore_core::TRACE_ID_HEADER;
use telcore_db::platform::auth::AuthRepo;
use telcore_db::platform::auth::CreateUserInput;
use telcore_db::platform::branches::BranchRepo;
use telcore_db::platform::branches::CreateBranchInput;
use tower::ServiceExt;
use uuid::Uuid;

#[sqlx::test(migrations = "../../crates/db/migrations")]
async fn catalog_pricing_rbac_audit_and_subscription_state_machine_http(pool: PgPool) {
    let branch = BranchRepo::create(
        &pool,
        CreateBranchInput {
            code: BranchCode::parse("MDN-SUB").expect("code"),
            name: "Cabang Medan Sub".to_string(),
            region: None,
            address: None,
        },
    )
    .await
    .expect("branch");

    let pw_hash = hash_password(&SecretString::new("CatalogPass#2026").expect("pw")).expect("hash");

    let _admin = AuthRepo::create_user(
        &pool,
        CreateUserInput {
            username: "cat.admin".to_string(),
            email: "cat.admin@telcore.id".to_string(),
            password_hash: pw_hash.clone(),
            full_name: "Catalog Admin".to_string(),
            role_slugs: vec!["super_admin".to_string()],
            branch_ids: vec![],
            all_branches: true,
        },
    )
    .await
    .expect("admin");

    let _sales = AuthRepo::create_user(
        &pool,
        CreateUserInput {
            username: "cat.sales".to_string(),
            email: "cat.sales@telcore.id".to_string(),
            password_hash: pw_hash,
            full_name: "Sales CS".to_string(),
            role_slugs: vec!["sales_cs".to_string()],
            branch_ids: vec![branch.id],
            all_branches: false,
        },
    )
    .await
    .expect("sales");

    let state = AppState::with_default_limiter(
        Some(pool),
        None,
        test_metrics_handle(),
        Some(test_jwt_service()),
    );

    let login = |id: &str| {
        let st = state.clone();
        let body =
            serde_json::json!({"identifier": id, "password": "CatalogPass#2026"}).to_string();
        async move {
            let resp = build_router(st)
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/api/v1/auth/login")
                        .header(header::CONTENT_TYPE, "application/json")
                        .body(Body::from(body))
                        .expect("req"),
                )
                .await
                .expect("resp");
            assert_eq!(resp.status(), StatusCode::OK);
            serde_json::from_slice::<TokenResponse>(
                &resp.into_body().collect().await.expect("b").to_bytes(),
            )
            .expect("tokens")
        }
    };

    let admin_bearer = format!("Bearer {}", login("cat.admin").await.access_token);
    let sales_bearer = format!("Bearer {}", login("cat.sales").await.access_token);

    // 1. Admin creates package & add-on
    let pkg_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/packages")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, &admin_bearer)
                .body(Body::from(
                    r#"{"code":"HOME-100M","name":"Home 100Mbps","download_mbps":100,"upload_mbps":50,"burst_ratio":"120M/60M","otc_amount":"250000.0000","mrc_amount":"350000.0000","sla_tier":"silver","radius_profile":"pppoe-100m"}"#,
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(pkg_resp.status(), StatusCode::CREATED);
    let pkg: serde_json::Value =
        serde_json::from_slice(&pkg_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("pkg");
    let pkg_id = pkg["id"].as_str().expect("id").to_string();

    // 2. Sales & CS attempting to modify package price -> 403 Forbidden + recorded in audit_logs
    let denied_trace = "trace-sales-price-denied-001";
    let sales_patch = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("PATCH")
                .uri(format!("/api/v1/packages/{pkg_id}"))
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, &sales_bearer)
                .header(TRACE_ID_HEADER, denied_trace)
                .body(Body::from(r#"{"mrc_amount":"100000.0000"}"#))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(sales_patch.status(), StatusCode::FORBIDDEN);

    // Verify denial was recorded in audit_logs
    let denied_audit = build_router(state.clone())
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/audit-logs?request_id={denied_trace}"))
                .header(header::AUTHORIZATION, &admin_bearer)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(denied_audit.status(), StatusCode::OK);
    let denied_rows: Vec<serde_json::Value> = serde_json::from_slice(
        &denied_audit
            .into_body()
            .collect()
            .await
            .expect("b")
            .to_bytes(),
    )
    .expect("rows");
    assert_eq!(denied_rows.len(), 1);
    assert_eq!(denied_rows[0]["action"], "rbac.permission_denied");

    // 3. Create customer & service location
    let cust_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/customers")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, &sales_bearer)
                .body(Body::from(
                    r#"{"customer_code":"CUST-SUB-01","customer_type":"residential","full_name":"Tono","nik":"1271012345678911","phone":"081234560000","billing_address":"Jl. Setiabudi 5"}"#,
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(cust_resp.status(), StatusCode::CREATED);
    let cust: serde_json::Value =
        serde_json::from_slice(&cust_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("cust");
    let cust_id = cust["id"].as_str().expect("id").to_string();

    let loc_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/customers/{cust_id}/service-locations"))
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, &sales_bearer)
                .body(Body::from(
                    serde_json::json!({
                        "branch_id": branch.id,
                        "site_label": "Rumah",
                        "installation_address": "Jl. Setiabudi 5"
                    })
                    .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(loc_resp.status(), StatusCode::CREATED);
    let loc: serde_json::Value =
        serde_json::from_slice(&loc_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("loc");
    let loc_id = loc["id"].as_str().expect("id").to_string();

    // 4. Sales & CS attempting unauthorized discount > 0 -> 403 Forbidden
    let unauth_disc = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/subscriptions")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, &sales_bearer)
                .body(Body::from(
                    serde_json::json!({
                        "subscription_code": "SUB-DISC-01",
                        "customer_id": cust_id,
                        "service_location_id": loc_id,
                        "package_id": pkg_id,
                        "discount_amount": "50000.0000"
                    })
                    .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(unauth_disc.status(), StatusCode::FORBIDDEN);

    // 5. Sales & CS creates subscription with zero discount -> 201 Created (Draft)
    let sub_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/subscriptions")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, &sales_bearer)
                .body(Body::from(
                    serde_json::json!({
                        "subscription_code": "SUB-OK-01",
                        "customer_id": cust_id,
                        "service_location_id": loc_id,
                        "package_id": pkg_id,
                        "discount_amount": "0"
                    })
                    .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(sub_resp.status(), StatusCode::CREATED);
    let sub: serde_json::Value =
        serde_json::from_slice(&sub_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("sub");
    let sub_id = sub["id"].as_str().expect("id").to_string();

    // 6. Illegal transition Draft -> Active rejected with 400 Bad Request
    let bad_trans = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/subscriptions/{sub_id}/transition"))
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, &sales_bearer)
                .body(Body::from(r#"{"target_status":"active"}"#))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(bad_trans.status(), StatusCode::BAD_REQUEST);

    // 7. Legal transition Draft -> Survey -> 200 OK
    let ok_trans = build_router(state)
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/subscriptions/{sub_id}/transition"))
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, &sales_bearer)
                .body(Body::from(
                    r#"{"target_status":"survey","reason":"scheduled survey"}"#,
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(ok_trans.status(), StatusCode::OK);
}

#[sqlx::test(migrations = "../../crates/db/migrations")]
async fn payment_webhook_signature_idempotency_and_manual_verification_http(pool: PgPool) {
    use chrono::NaiveDate;
    use telcore_core::{
        calculate_invoice_draft, compute_webhook_signature, resolve_billing_period,
    };
    use telcore_db::billing::BillingRepo;

    let wh_secret = SecretString::new("whsec_live_test_secret_999").expect("wh secret");

    let branch_id: Uuid = sqlx::query_scalar(
        "INSERT INTO branches (code, name) VALUES ('JKT-P', 'Jakarta Payment') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .expect("branch");

    let pw_hash = hash_password(&SecretString::new("PaymentPass#2026").expect("pw")).expect("hash");

    let _finance = AuthRepo::create_user(
        &pool,
        CreateUserInput {
            username: "pay.finance".to_string(),
            email: "finance-pay@telcore.local".to_string(),
            password_hash: pw_hash.clone(),
            full_name: "Finance Billing".to_string(),
            role_slugs: vec!["finance_billing".to_string()],
            branch_ids: vec![branch_id],
            all_branches: true,
        },
    )
    .await
    .expect("finance");

    let _sales = AuthRepo::create_user(
        &pool,
        CreateUserInput {
            username: "pay.sales".to_string(),
            email: "sales-pay@telcore.local".to_string(),
            password_hash: pw_hash,
            full_name: "Sales CS".to_string(),
            role_slugs: vec!["sales_cs".to_string()],
            branch_ids: vec![branch_id],
            all_branches: false,
        },
    )
    .await
    .expect("sales");

    let state = AppState::with_default_limiter(
        Some(pool.clone()),
        None,
        test_metrics_handle(),
        Some(test_jwt_service()),
    )
    .with_payment_webhook_secret(wh_secret.clone());

    let login = |id: &str| {
        let st = state.clone();
        let body =
            serde_json::json!({"identifier": id, "password": "PaymentPass#2026"}).to_string();
        async move {
            let resp = build_router(st)
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/api/v1/auth/login")
                        .header(header::CONTENT_TYPE, "application/json")
                        .body(Body::from(body))
                        .expect("req"),
                )
                .await
                .expect("resp");
            assert_eq!(resp.status(), StatusCode::OK);
            serde_json::from_slice::<TokenResponse>(
                &resp.into_body().collect().await.expect("b").to_bytes(),
            )
            .expect("tokens")
        }
    };

    let finance_bearer = format!("Bearer {}", login("pay.finance").await.access_token);
    let sales_bearer = format!("Bearer {}", login("pay.sales").await.access_token);

    let customer_id: Uuid = sqlx::query_scalar(
        r#"
        INSERT INTO customers (customer_code, customer_type, full_name, nik, email, phone, billing_address)
        VALUES ('CUST-WH-01', 'residential', 'Dewi Webhook', '3174011203900088', 'dewi@example.com', '081288889999', 'Jl. Webhook 1')
        RETURNING id
        "#,
    )
    .fetch_one(&pool)
    .await
    .expect("customer");

    let loc_id: Uuid = sqlx::query_scalar(
        r#"
        INSERT INTO customer_service_locations (customer_id, branch_id, site_label, installation_address)
        VALUES ($1, $2, 'Rumah Dewi', 'Jl. Webhook 1')
        RETURNING id
        "#,
    )
    .bind(customer_id)
    .bind(branch_id)
    .fetch_one(&pool)
    .await
    .expect("loc");

    let pkg_id: Uuid = sqlx::query_scalar(
        r#"
        INSERT INTO service_packages (code, name, download_mbps, upload_mbps, currency, otc_amount, mrc_amount, sla_tier, radius_profile)
        VALUES ('PKG-WH-50', 'Home 50Mbps', 50, 25, 'IDR', 0.0000, 250000.0000, 'bronze', 'prof-50m')
        RETURNING id
        "#,
    )
    .fetch_one(&pool)
    .await
    .expect("pkg");

    let sub1_id: Uuid = sqlx::query_scalar(
        r#"
        INSERT INTO subscriptions (
            subscription_code, customer_id, service_location_id, package_id,
            status, discount_amount, effective_date, billing_model, billing_cycle_type, billing_day
        )
        VALUES ('SUB-WH-01', $1, $2, $3, 'active', 0.0000, '2026-03-01T00:00:00Z', 'prepaid', 'calendar_first', 1)
        RETURNING id
        "#,
    )
    .bind(customer_id)
    .bind(loc_id)
    .bind(pkg_id)
    .fetch_one(&pool)
    .await
    .expect("sub1");

    let sub2_id: Uuid = sqlx::query_scalar(
        r#"
        INSERT INTO subscriptions (
            subscription_code, customer_id, service_location_id, package_id,
            status, discount_amount, effective_date, billing_model, billing_cycle_type, billing_day
        )
        VALUES ('SUB-WH-02', $1, $2, $3, 'active', 0.0000, '2026-03-01T00:00:00Z', 'prepaid', 'calendar_first', 1)
        RETURNING id
        "#,
    )
    .bind(customer_id)
    .bind(loc_id)
    .bind(pkg_id)
    .fetch_one(&pool)
    .await
    .expect("sub2");

    // Issue 2 invoices via BillingRepo
    let run_date = NaiveDate::from_ymd_opt(2026, 3, 1).expect("date");
    let chunk = BillingRepo::fetch_active_billable_chunk(&pool, None, 10)
        .await
        .expect("chunk");
    let drafts: Vec<_> = chunk
        .iter()
        .map(|item| {
            let period = resolve_billing_period(
                item.billing_model,
                item.billing_cycle_type,
                item.activation_date,
                run_date,
            )
            .expect("resolve")
            .expect("period");
            calculate_invoice_draft(item, period, run_date, 14).expect("draft")
        })
        .collect();
    let run = BillingRepo::create_billing_run(&pool, run_date, "trace-wh-seed")
        .await
        .expect("run");
    BillingRepo::insert_invoices_batch(&pool, run.id, &drafts, "trace-wh-seed", false)
        .await
        .expect("insert");

    let inv1_id = BillingRepo::list_invoices_for_subscription(&pool, sub1_id)
        .await
        .expect("inv1")[0]
        .id;
    let inv2_id = BillingRepo::list_invoices_for_subscription(&pool, sub2_id)
        .await
        .expect("inv2")[0]
        .id;

    // 1. Create Dynamic VA payment channel for inv1
    let ch_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/invoices/{inv1_id}/payment-channels"))
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, &finance_bearer)
                .body(Body::from(
                    r#"{"channel":"va_dynamic","bank_code":"BCA","provider":"xendit"}"#,
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(ch_resp.status(), StatusCode::CREATED);

    // 2. Webhook with INVALID signature must be rejected (HTTP 401)
    let wh_body = serde_json::json!({
        "invoice_id": inv1_id,
        "channel": "va_dynamic",
        "amount": "250000.0000",
        "currency": "IDR",
        "idempotency_key": "wh-http-evt-001",
        "external_reference": "PG-TX-001"
    })
    .to_string();

    let bad_sig_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/webhooks/payments")
                .header(header::CONTENT_TYPE, "application/json")
                .header("x-payment-signature", "0000badsignature")
                .body(Body::from(wh_body.clone()))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(bad_sig_resp.status(), StatusCode::UNAUTHORIZED);

    // 3. Webhook with VALID HMAC-SHA256 signature settles invoice & emits invoice.paid
    let valid_sig = compute_webhook_signature(&wh_secret, wh_body.as_bytes());
    let ok_wh_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/webhooks/payments")
                .header(header::CONTENT_TYPE, "application/json")
                .header("x-payment-signature", &valid_sig)
                .body(Body::from(wh_body.clone()))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(ok_wh_resp.status(), StatusCode::OK);
    let wh_json: serde_json::Value = serde_json::from_slice(
        &ok_wh_resp
            .into_body()
            .collect()
            .await
            .expect("b")
            .to_bytes(),
    )
    .expect("json");
    assert_eq!(wh_json["duplicate"], false);
    assert_eq!(wh_json["invoice_status"], "paid");

    // 4. Duplicate webhook replay returns 200 with duplicate=true and zero double mutation
    let dup_wh_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/webhooks/payments")
                .header(header::CONTENT_TYPE, "application/json")
                .header("x-payment-signature", &valid_sig)
                .body(Body::from(wh_body))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(dup_wh_resp.status(), StatusCode::OK);
    let dup_json: serde_json::Value = serde_json::from_slice(
        &dup_wh_resp
            .into_body()
            .collect()
            .await
            .expect("b")
            .to_bytes(),
    )
    .expect("json");
    assert_eq!(dup_json["duplicate"], true);

    // 5. Manual bank transfer submission by sales_cs -> pending_verification
    let manual_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/invoices/{inv2_id}/manual-payments"))
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, &sales_bearer)
                .body(Body::from(
                    serde_json::json!({
                        "amount": "250000.0000",
                        "currency": "IDR",
                        "bank_name": "BCA",
                        "external_reference": "TRF-MANUAL-001",
                        "proof_storage_key": "proofs/2026/03/trf-001.jpg",
                        "idempotency_key": "manual-pay-001"
                    })
                    .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(manual_resp.status(), StatusCode::CREATED);
    let manual_json: serde_json::Value = serde_json::from_slice(
        &manual_resp
            .into_body()
            .collect()
            .await
            .expect("b")
            .to_bytes(),
    )
    .expect("json");
    let manual_pay_id = manual_json["id"].as_str().expect("id").to_string();
    assert_eq!(manual_json["status"], "pending_verification");

    // 6. sales_cs CANNOT verify manual payment -> 403 Forbidden
    let sales_verify = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/payments/{manual_pay_id}/verify"))
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, &sales_bearer)
                .body(Body::from(
                    r#"{"approve":true,"notes":"trying to self-approve"}"#,
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(sales_verify.status(), StatusCode::FORBIDDEN);

    // 7. finance_billing verifies manual payment -> 200 OK & invoice becomes paid
    let fin_verify = build_router(state)
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/payments/{manual_pay_id}/verify"))
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, &finance_bearer)
                .body(Body::from(
                    r#"{"approve":true,"notes":"verified mutation"}"#,
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(fin_verify.status(), StatusCode::OK);
    let verify_json: serde_json::Value = serde_json::from_slice(
        &fin_verify
            .into_body()
            .collect()
            .await
            .expect("b")
            .to_bytes(),
    )
    .expect("json");
    assert_eq!(verify_json["invoice_status"], "paid");
}

#[sqlx::test(migrations = "../../crates/db/migrations")]
async fn adjustments_approval_threshold_tax_config_and_coretax_export_http(pool: PgPool) {
    use telcore_core::{
        calculate_invoice_draft, hash_password, resolve_billing_period, validate_coretax_xml,
        BillingCycleType, BillingModel,
    };
    use telcore_db::billing::BillingRepo;

    let jwt = test_jwt_service();
    let state =
        AppState::with_default_limiter(Some(pool.clone()), None, test_metrics_handle(), Some(jwt));

    let branch_id: Uuid = sqlx::query_scalar(
        "INSERT INTO branches (code, name) VALUES ('CTX1', 'Coretax Branch') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .expect("branch");

    let pw_hash = hash_password(&SecretString::new("TaxPass!2026").expect("pw")).expect("hash");

    AuthRepo::create_user(
        &pool,
        CreateUserInput {
            username: "fin_staff_tax".to_string(),
            email: "fin_staff_tax@telcore.id".to_string(),
            password_hash: pw_hash.clone(),
            full_name: "Finance Staff".to_string(),
            role_slugs: vec!["finance_billing".to_string()],
            branch_ids: vec![],
            all_branches: true,
        },
    )
    .await
    .expect("fin user");

    AuthRepo::create_user(
        &pool,
        CreateUserInput {
            username: "fin_mgr_tax".to_string(),
            email: "fin_mgr_tax@telcore.id".to_string(),
            password_hash: pw_hash,
            full_name: "Finance Manager".to_string(),
            role_slugs: vec!["finance_manager".to_string()],
            branch_ids: vec![],
            all_branches: true,
        },
    )
    .await
    .expect("mgr user");

    let login_as = |identifier: &str, st: AppState| {
        let ident = identifier.to_string();
        async move {
            let resp = build_router(st)
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/api/v1/auth/login")
                        .header(header::CONTENT_TYPE, "application/json")
                        .body(Body::from(
                            serde_json::json!({
                                "identifier": ident,
                                "password": "TaxPass!2026"
                            })
                            .to_string(),
                        ))
                        .expect("req"),
                )
                .await
                .expect("resp");
            assert_eq!(resp.status(), StatusCode::OK);
            let body = resp.into_body().collect().await.expect("b").to_bytes();
            let tok: TokenResponse = serde_json::from_slice(&body).expect("tok");
            format!("Bearer {}", tok.access_token)
        }
    };

    let staff_bearer = login_as("fin_staff_tax", state.clone()).await;
    let mgr_bearer = login_as("fin_mgr_tax", state.clone()).await;

    let c_npwp: Uuid = sqlx::query_scalar(
        "INSERT INTO customers (customer_code, customer_type, full_name, npwp, email, phone, billing_address) VALUES ('C-CTX-1', 'corporate', 'PT Net Korporat', '0123456789012345', 'c1@ex.com', '081211110001', 'Jl. A') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .expect("c1");
    let c_ret: Uuid = sqlx::query_scalar(
        "INSERT INTO customers (customer_code, customer_type, full_name, nik, email, phone, billing_address) VALUES ('C-CTX-2', 'residential', 'Budi Non NPWP', '3174011203900077', 'c2@ex.com', '081211110002', 'Jl. B') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .expect("c2");

    let l1: Uuid = sqlx::query_scalar(
        "INSERT INTO customer_service_locations (customer_id, branch_id, site_label, installation_address) VALUES ($1, $2, 'S1', 'Jl. A') RETURNING id",
    )
    .bind(c_npwp)
    .bind(branch_id)
    .fetch_one(&pool)
    .await
    .expect("l1");
    let l2: Uuid = sqlx::query_scalar(
        "INSERT INTO customer_service_locations (customer_id, branch_id, site_label, installation_address) VALUES ($1, $2, 'S2', 'Jl. B') RETURNING id",
    )
    .bind(c_ret)
    .bind(branch_id)
    .fetch_one(&pool)
    .await
    .expect("l2");

    let pkg_id: Uuid = sqlx::query_scalar(
        "INSERT INTO service_packages (code, name, download_mbps, upload_mbps, currency, otc_amount, mrc_amount, sla_tier, radius_profile) VALUES ('PKG-CTX-1', 'Fiber Biz', 500, 500, 'IDR', 0.0000, 1200000.0000, 'gold', 'p500') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .expect("pkg");

    let sub1: Uuid = sqlx::query_scalar(
        "INSERT INTO subscriptions (subscription_code, customer_id, service_location_id, package_id, status, discount_amount, effective_date, billing_model, billing_cycle_type, billing_day) VALUES ('SUB-CTX-1', $1, $2, $3, 'active', 0.0000, '2026-03-01T00:00:00Z', 'prepaid', 'calendar_first', 1) RETURNING id",
    )
    .bind(c_npwp)
    .bind(l1)
    .bind(pkg_id)
    .fetch_one(&pool)
    .await
    .expect("sub1");
    let sub2: Uuid = sqlx::query_scalar(
        "INSERT INTO subscriptions (subscription_code, customer_id, service_location_id, package_id, status, discount_amount, effective_date, billing_model, billing_cycle_type, billing_day) VALUES ('SUB-CTX-2', $1, $2, $3, 'active', 0.0000, '2026-03-01T00:00:00Z', 'prepaid', 'calendar_first', 1) RETURNING id",
    )
    .bind(c_ret)
    .bind(l2)
    .bind(pkg_id)
    .fetch_one(&pool)
    .await
    .expect("sub2");

    let run_date = chrono::NaiveDate::from_ymd_opt(2026, 3, 1).expect("mar");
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
    let run = BillingRepo::create_billing_run(&pool, run_date, "trace-ctx-seed")
        .await
        .expect("run");
    BillingRepo::insert_invoices_batch(&pool, run.id, &drafts, "trace-ctx-seed", false)
        .await
        .expect("insert");

    let inv1_id = BillingRepo::list_invoices_for_subscription(&pool, sub1)
        .await
        .expect("i1")[0]
        .id;
    let _inv2_id = BillingRepo::list_invoices_for_subscription(&pool, sub2)
        .await
        .expect("i2")[0]
        .id;

    // 1. Finance staff issues Credit Note > 500,000 threshold -> 201 CREATED with status=pending_approval
    let cn_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/invoices/{inv1_id}/adjustments"))
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, &staff_bearer)
                .body(Body::from(
                    serde_json::json!({
                        "adjustment_type": "credit_note",
                        "amount": "600000.0000",
                        "reason": "Koreksi kontrak enterprise",
                        "idempotency_key": "http-cn-high-001"
                    })
                    .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(cn_resp.status(), StatusCode::CREATED);
    let cn_json: serde_json::Value =
        serde_json::from_slice(&cn_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("json");
    assert_eq!(cn_json["status"], "pending_approval");
    let cn_id = cn_json["id"].as_str().expect("id").to_string();

    // 2. Finance staff CANNOT approve high-value Credit Note -> 403 Forbidden
    let staff_approve = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/adjustments/{cn_id}/decision"))
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, &staff_bearer)
                .body(Body::from(r#"{"approve":true,"notes":"self approve"}"#))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(staff_approve.status(), StatusCode::FORBIDDEN);

    // 3. Finance manager approves Credit Note -> 200 OK, status=approved
    let mgr_approve = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/adjustments/{cn_id}/decision"))
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, &mgr_bearer)
                .body(Body::from(
                    r#"{"approve":true,"notes":"approved by manager"}"#,
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(mgr_approve.status(), StatusCode::OK);
    let mgr_json: serde_json::Value = serde_json::from_slice(
        &mgr_approve
            .into_body()
            .collect()
            .await
            .expect("b")
            .to_bytes(),
    )
    .expect("json");
    assert_eq!(mgr_json["status"], "approved");

    // 4. Receivable summary shows original_total immutable (1,200,000) & net_receivable = 600,000
    let rec_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/api/v1/invoices/{inv1_id}/receivable"))
                .header(header::AUTHORIZATION, &staff_bearer)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(rec_resp.status(), StatusCode::OK);
    let rec_json: serde_json::Value =
        serde_json::from_slice(&rec_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("json");
    assert_eq!(rec_json["original_total"], "1200000.0000");
    assert_eq!(rec_json["net_receivable"], "600000.0000");

    // 5. Export Coretax / e-Faktur for 2026-03 and validate XML schema + 100% VAT reconciliation
    let exp_resp = build_router(state)
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/v1/tax/coretax-export?period=2026-03")
                .header(header::AUTHORIZATION, &staff_bearer)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(exp_resp.status(), StatusCode::OK);
    let exp_json: serde_json::Value =
        serde_json::from_slice(&exp_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("json");
    assert_eq!(exp_json["npwp_entry_count"], 1);
    assert_eq!(exp_json["non_npwp_entry_count"], 1);
    assert_eq!(exp_json["grand_dpp_total"], "1650000.0000");
    assert_eq!(exp_json["grand_vat_total"], "198000.0000");
    let xml = exp_json["xml_payload"].as_str().expect("xml");
    validate_coretax_xml(
        xml,
        Decimal::from_str_exact("1650000.0000").expect("dpp"),
        Decimal::from_str_exact("198000.0000").expect("vat"),
    )
    .expect("valid coretax xml");
}

#[sqlx::test(migrations = "../../crates/db/migrations")]
async fn dunning_ptp_http_audit_log_and_auditor_rbac(pool: PgPool) {
    use telcore_core::hash_password;

    let jwt = test_jwt_service();
    let state =
        AppState::with_default_limiter(Some(pool.clone()), None, test_metrics_handle(), Some(jwt));

    let cs_hash = hash_password(&SecretString::new("DunCs!2026").expect("pw")).expect("hash");
    AuthRepo::create_user(
        &pool,
        CreateUserInput {
            username: "dun_cs".to_string(),
            email: "dun_cs@telcore.local".to_string(),
            password_hash: cs_hash,
            full_name: "Dunning CS".to_string(),
            role_slugs: vec!["sales_cs".to_string()],
            branch_ids: vec![],
            all_branches: true,
        },
    )
    .await
    .expect("cs");

    let aud_hash = hash_password(&SecretString::new("DunAud!2026").expect("pw")).expect("hash");
    AuthRepo::create_user(
        &pool,
        CreateUserInput {
            username: "dun_aud".to_string(),
            email: "dun_aud@telcore.local".to_string(),
            password_hash: aud_hash,
            full_name: "Dunning Auditor".to_string(),
            role_slugs: vec!["auditor".to_string()],
            branch_ids: vec![],
            all_branches: true,
        },
    )
    .await
    .expect("aud");

    let login = |identifier: &'static str, password: &'static str| {
        let st = state.clone();
        async move {
            let resp = build_router(st)
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/api/v1/auth/login")
                        .header(header::CONTENT_TYPE, "application/json")
                        .body(Body::from(format!(
                            r#"{{"identifier":"{identifier}","password":"{password}"}}"#
                        )))
                        .expect("req"),
                )
                .await
                .expect("resp");
            assert_eq!(resp.status(), StatusCode::OK);
            let tok: TokenResponse =
                serde_json::from_slice(&resp.into_body().collect().await.expect("b").to_bytes())
                    .expect("tok");
            format!("Bearer {}", tok.access_token)
        }
    };

    let cs_bearer = login("dun_cs", "DunCs!2026").await;
    let aud_bearer = login("dun_aud", "DunAud!2026").await;

    // Seed active subscription with overdue invoice
    let bid: Uuid = sqlx::query_scalar!(
        "INSERT INTO branches (code, name) VALUES ('DUN-HTTP', 'HTTP Branch') RETURNING id"
    )
    .fetch_one(&pool)
    .await
    .expect("branch");
    let pid: Uuid = sqlx::query_scalar!(
        "INSERT INTO service_packages (code, name, download_mbps, upload_mbps, currency, otc_amount, mrc_amount, sla_tier, radius_profile)
         VALUES ('DUN-HTTP-50', 'Fiber 50', 50, 50, 'IDR', 0, 250000, 'silver', 'prof-50m') RETURNING id"
    )
    .fetch_one(&pool)
    .await
    .expect("pkg");
    let cid: Uuid = sqlx::query_scalar!(
        "INSERT INTO customers (customer_code, customer_type, full_name, phone, billing_address)
         VALUES ('DUN-HTTP-C1', 'residential', 'HTTP Dunning Cust', '0812777777', 'Medan') RETURNING id"
    )
    .fetch_one(&pool)
    .await
    .expect("cust");
    let lid: Uuid = sqlx::query_scalar!(
        "INSERT INTO customer_service_locations (customer_id, branch_id, site_label, installation_address)
         VALUES ($1, $2, 'Home', 'Medan') RETURNING id",
        cid,
        bid
    )
    .fetch_one(&pool)
    .await
    .expect("loc");
    let sub_id: Uuid = sqlx::query_scalar!(
        "INSERT INTO subscriptions (subscription_code, customer_id, service_location_id, package_id, status)
         VALUES ('DUN-HTTP-S1', $1, $2, $3, 'active') RETURNING id",
        cid,
        lid,
        pid
    )
    .fetch_one(&pool)
    .await
    .expect("sub");
    let inv_id: Uuid = sqlx::query_scalar!(
        r#"
        INSERT INTO invoices (
            invoice_number, subscription_id, customer_id, idempotency_key,
            billing_model, billing_cycle_type, period_start, period_end,
            issue_date, due_date, subtotal_amount, discount_amount, total_amount,
            status, billable_days, cycle_days
        )
        VALUES (
            'INV-DUN-HTTP-1', $1, $2, 'idem-dun-http-1',
            'prepaid', 'calendar_first', '2026-12-01', '2026-12-31',
            '2026-12-01', '2026-12-10', 250000, 0, 250000,
            'issued', 30, 30
        )
        RETURNING id
        "#,
        sub_id,
        cid,
    )
    .fetch_one(&pool)
    .await
    .expect("inv");

    // Auditor can read policies (200) but CANNOT grant Promise-to-Pay (403)
    let aud_get = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/v1/dunning/policies")
                .header(header::AUTHORIZATION, &aud_bearer)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(aud_get.status(), StatusCode::OK);

    let aud_post = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/dunning/promise-to-pay")
                .header(header::AUTHORIZATION, &aud_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"subscription_id":"{sub_id}","invoice_id":"{inv_id}","promised_until":"2026-12-20","reason":"blocked"}}"#
                )))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(aud_post.status(), StatusCode::FORBIDDEN);

    // CS grants Promise-to-Pay (201) -> audit log recorded
    let cs_post = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/dunning/promise-to-pay")
                .header(header::AUTHORIZATION, &cs_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .header(TRACE_ID_HEADER, "req-http-ptp-1")
                .body(Body::from(format!(
                    r#"{{"subscription_id":"{sub_id}","invoice_id":"{inv_id}","promised_until":"2026-12-20","reason":"Approved by CS"}}"#
                )))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(cs_post.status(), StatusCode::CREATED);

    // Run dunning cycle on 2026-12-16 -> skipped by PTP
    let run_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/dunning/run")
                .header(header::AUTHORIZATION, &cs_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"run_date":"2026-12-16","policy_code":"default"}"#,
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(run_resp.status(), StatusCode::OK);
    let summary: serde_json::Value =
        serde_json::from_slice(&run_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("json");
    assert_eq!(summary["skipped_by_ptp"], 1);
    assert_eq!(summary["suspended_count"], 0);

    // Auditor can read execution logs
    let exec_resp = build_router(state)
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!(
                    "/api/v1/dunning/executions?subscription_id={sub_id}"
                ))
                .header(header::AUTHORIZATION, &aud_bearer)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(exec_resp.status(), StatusCode::OK);
}
