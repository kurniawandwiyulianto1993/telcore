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
use telcore_core::JwtService;
use telcore_core::SecretString;
use telcore_db::accounting::AccountingRepo;
use telcore_db::billing::BillingRepo;
use telcore_db::platform::auth::AuthRepo;
use telcore_db::platform::auth::CreateUserInput;
use tower::ServiceExt;
use uuid::Uuid;

#[sqlx::test(migrations = "../../crates/db/migrations")]
async fn accounting_journals_reconciliation_ar_aging_and_csv_xlsx_export_http(pool: PgPool) {
    use telcore_core::{
        build_invoice_issued_journal, calculate_invoice_draft, hash_password,
        resolve_billing_period, BillingCycleType, BillingModel,
    };

    let jwt = test_jwt_service();
    let state =
        AppState::with_default_limiter(Some(pool.clone()), None, test_metrics_handle(), Some(jwt));

    let pw_hash = hash_password(&SecretString::new("AccPass!2026").expect("pw")).expect("hash");
    AuthRepo::create_user(
        &pool,
        CreateUserInput {
            username: "acc_auditor".to_string(),
            email: "acc_auditor@telcore.id".to_string(),
            password_hash: pw_hash,
            full_name: "Accounting Auditor".to_string(),
            role_slugs: vec!["finance_billing".to_string()],
            branch_ids: vec![],
            all_branches: true,
        },
    )
    .await
    .expect("user");

    let login_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/auth/login")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"identifier":"acc_auditor","password":"AccPass!2026"}"#,
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(login_resp.status(), StatusCode::OK);
    let tok: TokenResponse = serde_json::from_slice(
        &login_resp
            .into_body()
            .collect()
            .await
            .expect("b")
            .to_bytes(),
    )
    .expect("tok");
    let bearer = format!("Bearer {}", tok.access_token);

    let branch_id: Uuid = sqlx::query_scalar(
        "INSERT INTO branches (code, name) VALUES ('AHP1', 'Jakarta HTTP Acc') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .expect("branch");
    let cust_id: Uuid = sqlx::query_scalar(
        "INSERT INTO customers (customer_code, customer_type, full_name, npwp, email, phone, billing_address) VALUES ('C-AHP-1', 'corporate', 'PT HTTP Acc', '0123456789012345', 'ahp@ex.com', '081233330001', 'Jl. H') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .expect("cust");
    let loc_id: Uuid = sqlx::query_scalar(
        "INSERT INTO customer_service_locations (customer_id, branch_id, site_label, installation_address) VALUES ($1, $2, 'HQ', 'Jl. H') RETURNING id",
    )
    .bind(cust_id)
    .bind(branch_id)
    .fetch_one(&pool)
    .await
    .expect("loc");
    let pkg_id: Uuid = sqlx::query_scalar(
        "INSERT INTO service_packages (code, name, download_mbps, upload_mbps, currency, otc_amount, mrc_amount, sla_tier, radius_profile) VALUES ('PKG-AHP-1', 'Dedicated 200M', 200, 200, 'IDR', 0.0000, 500000.0000, 'gold', 'p200') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .expect("pkg");
    let sub_id: Uuid = sqlx::query_scalar(
        "INSERT INTO subscriptions (subscription_code, customer_id, service_location_id, package_id, status, discount_amount, effective_date, billing_model, billing_cycle_type, billing_day) VALUES ('SUB-AHP-1', $1, $2, $3, 'active', 0.0000, '2026-03-01T00:00:00Z', 'prepaid', 'calendar_first', 1) RETURNING id",
    )
    .bind(cust_id)
    .bind(loc_id)
    .bind(pkg_id)
    .fetch_one(&pool)
    .await
    .expect("sub");

    let run_date = chrono::NaiveDate::from_ymd_opt(2026, 3, 1).expect("mar");
    let chunk = BillingRepo::fetch_active_billable_chunk(&pool, None, 10)
        .await
        .expect("chunk");
    let period = resolve_billing_period(
        BillingModel::Prepaid,
        BillingCycleType::CalendarFirst,
        chunk[0].activation_date,
        run_date,
    )
    .expect("r")
    .expect("p");
    let draft = calculate_invoice_draft(&chunk[0], period, run_date, 14).expect("d");
    let run = BillingRepo::create_billing_run(&pool, run_date, "trace-ahp")
        .await
        .expect("run");
    BillingRepo::insert_invoices_batch(&pool, run.id, &[draft], "trace-ahp", false)
        .await
        .expect("ins");
    let inv = &BillingRepo::list_invoices_for_subscription(&pool, sub_id)
        .await
        .expect("list")[0];

    let je = build_invoice_issued_journal(
        inv.id,
        &inv.invoice_number,
        cust_id,
        Some(branch_id),
        inv.issue_date,
        BillingModel::Prepaid,
        inv.total_amount,
        Decimal::ZERO,
        &inv.currency,
    )
    .expect("je");
    AccountingRepo::post_journal_entry(&pool, &je)
        .await
        .expect("post");

    // 1. AR Reconciliation endpoint returns 0.0000 discrepancy
    let rec_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/v1/accounting/reconciliation")
                .header(header::AUTHORIZATION, &bearer)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(rec_resp.status(), StatusCode::OK);
    let rec_json: serde_json::Value =
        serde_json::from_slice(&rec_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("json");
    assert_eq!(rec_json["discrepancy"], "0.0000");

    // 2. AR Aging endpoint with segment & branch filter
    let aging_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!(
                    "/api/v1/accounting/ar-aging?as_of=2026-04-20&segment=corporate&branch_id={branch_id}"
                ))
                .header(header::AUTHORIZATION, &bearer)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(aging_resp.status(), StatusCode::OK);
    let aging_json: serde_json::Value = serde_json::from_slice(
        &aging_resp
            .into_body()
            .collect()
            .await
            .expect("b")
            .to_bytes(),
    )
    .expect("json");
    assert_eq!(aging_json["bucket_31_60_total"], "500000.0000");

    // 3. CSV export
    let csv_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/v1/accounting/export?format=csv")
                .header(header::AUTHORIZATION, &bearer)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(csv_resp.status(), StatusCode::OK);
    let csv_bytes = csv_resp.into_body().collect().await.expect("b").to_bytes();
    let csv_str = String::from_utf8(csv_bytes.to_vec()).expect("utf8");
    assert!(csv_str.contains("account_code,account_name"));
    assert!(csv_str.contains("1120,Piutang Usaha (AR)"));

    // 4. XLSX export
    let xlsx_resp = build_router(state)
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/v1/accounting/export?format=xlsx")
                .header(header::AUTHORIZATION, &bearer)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(xlsx_resp.status(), StatusCode::OK);
    let xlsx_bytes = xlsx_resp.into_body().collect().await.expect("b").to_bytes();
    assert!(xlsx_bytes.starts_with(b"PK"));
}

#[sqlx::test(migrations = "../../crates/db/migrations")]
async fn phase1_frontend_support_endpoints_enforce_rbac_and_return_profile_invoices_journals(
    pool: PgPool,
) {
    let jwt = test_jwt_service();
    let state =
        AppState::with_default_limiter(Some(pool.clone()), None, test_metrics_handle(), Some(jwt));

    let admin_hash =
        hash_password(&SecretString::new("UiAdminPass!2026").expect("pw")).expect("hash");
    AuthRepo::create_user(
        &pool,
        CreateUserInput {
            username: "ui_admin".to_string(),
            email: "ui_admin@telcore.local".to_string(),
            password_hash: admin_hash,
            full_name: "UI Admin".to_string(),
            role_slugs: vec!["super_admin".to_string()],
            branch_ids: vec![],
            all_branches: true,
        },
    )
    .await
    .expect("admin user");

    let auditor_hash =
        hash_password(&SecretString::new("UiAuditPass!2026").expect("pw")).expect("hash");
    AuthRepo::create_user(
        &pool,
        CreateUserInput {
            username: "ui_auditor".to_string(),
            email: "ui_auditor@telcore.local".to_string(),
            password_hash: auditor_hash,
            full_name: "UI Auditor".to_string(),
            role_slugs: vec!["auditor".to_string()],
            branch_ids: vec![],
            all_branches: true,
        },
    )
    .await
    .expect("auditor user");

    let login_token = |identifier: &'static str, password: &'static str| {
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

    let admin_bearer = login_token("ui_admin", "UiAdminPass!2026").await;
    let auditor_bearer = login_token("ui_auditor", "UiAuditPass!2026").await;

    // 1. /api/v1/auth/me returns profile & roles
    let me_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/v1/auth/me")
                .header(header::AUTHORIZATION, &auditor_bearer)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(me_resp.status(), StatusCode::OK);
    let me_json: serde_json::Value =
        serde_json::from_slice(&me_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("json");
    assert_eq!(me_json["username"], "ui_auditor");
    assert!(me_json["roles"]
        .as_array()
        .expect("roles")
        .iter()
        .any(|r| r == "auditor"));

    // 2. Auditor is forbidden from triggering POST /api/v1/billing/runs
    let forbid_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/billing/runs")
                .header(header::AUTHORIZATION, &auditor_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"run_date":"2026-03-01"}"#))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(forbid_resp.status(), StatusCode::FORBIDDEN);

    // 3. Admin can run billing, and Auditor can read invoices and journals
    let run_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/billing/runs")
                .header(header::AUTHORIZATION, &admin_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"run_date":"2026-03-01"}"#))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(run_resp.status(), StatusCode::CREATED);

    let inv_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/v1/invoices?limit=10")
                .header(header::AUTHORIZATION, &auditor_bearer)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(inv_resp.status(), StatusCode::OK);

    let je_resp = build_router(state)
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/v1/accounting/journals")
                .header(header::AUTHORIZATION, &auditor_bearer)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(je_resp.status(), StatusCode::OK);
}

#[sqlx::test(migrations = "../../crates/db/migrations")]
async fn accounting_full_gl_closed_period_depreciation_and_hr_shift_http_e2e(pool: PgPool) {
    let pw_hash =
        telcore_core::hash_password(&SecretString::new("SuperPass123!".to_string()).unwrap())
            .expect("hash");
    let _admin = AuthRepo::create_user(
        &pool,
        telcore_db::platform::auth::CreateUserInput {
            username: "acc_hr_admin_31".into(),
            email: "acc_hr_admin_31@telcore.local".into(),
            password_hash: pw_hash,
            full_name: "Accounting HR Admin".into(),
            role_slugs: vec!["super_admin".into()],
            branch_ids: vec![],
            all_branches: true,
        },
    )
    .await
    .expect("admin");

    let jwt = JwtService::new(
        SecretString::new("super-long-test-jwt-secret-for-issue-31-accounting-hr".to_string())
            .unwrap(),
        900,
    )
    .expect("jwt");
    let state =
        AppState::with_default_limiter(Some(pool.clone()), None, test_metrics_handle(), Some(jwt));

    let login_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/auth/login")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"identifier":"acc_hr_admin_31","password":"SuperPass123!"}"#,
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(login_resp.status(), StatusCode::OK);
    let login_json: serde_json::Value = serde_json::from_slice(
        &login_resp
            .into_body()
            .collect()
            .await
            .expect("b")
            .to_bytes(),
    )
    .expect("login");
    let bearer = format!("Bearer {}", login_json["access_token"].as_str().unwrap());

    // 1. Post initial capital manual journal
    let cap_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/accounting/manual-journals")
                .header(header::AUTHORIZATION, &bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "entry_number": "JRN-HTTP-CAP-31",
                        "entry_date": "2026-12-01",
                        "description": "Modal awal ISP",
                        "idempotency_key": "http-cap-31",
                        "lines": [
                            {"account_code": "1110", "debit": "100000000", "credit": "0", "memo": "Kas"},
                            {"account_code": "3110", "debit": "0", "credit": "100000000", "memo": "Modal"}
                        ]
                    })
                    .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(cap_resp.status(), StatusCode::CREATED);

    // 2. Register Fixed Asset & run monthly depreciation
    let fa_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/accounting/fixed-assets")
                .header(header::AUTHORIZATION, &bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "asset_code": "RTR-CORE-HTTP-01",
                        "name": "Core Router Juniper MX",
                        "asset_category": "core_router",
                        "acquisition_date": "2026-12-02",
                        "acquisition_cost": "24000000",
                        "salvage_value": "0",
                        "useful_life_months": 24
                    })
                    .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(fa_resp.status(), StatusCode::CREATED);

    let dep_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/accounting/fixed-assets/depreciate")
                .header(header::AUTHORIZATION, &bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"period_ym":"2026-12","depreciation_date":"2026-12-31"}"#,
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(dep_resp.status(), StatusCode::OK);
    let dep_json: serde_json::Value =
        serde_json::from_slice(&dep_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("dep");
    assert_eq!(dep_json["assets_depreciated"], 1);

    // 3. Financial statements: balance_sheet_balanced == true
    let fs_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/v1/accounting/financial-statements")
                .header(header::AUTHORIZATION, &bearer)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(fs_resp.status(), StatusCode::OK);
    let fs_json: serde_json::Value =
        serde_json::from_slice(&fs_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("fs");
    assert_eq!(fs_json["balance_sheet_balanced"], true);

    // 4. Close period 2026-12 -> subsequent posting in Dec 2026 returns 409 Conflict
    let close_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/accounting/periods/close")
                .header(header::AUTHORIZATION, &bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"period_ym":"2026-12","start_date":"2026-12-01","end_date":"2026-12-31"}"#,
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(close_resp.status(), StatusCode::OK);

    let rejected_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/accounting/manual-journals")
                .header(header::AUTHORIZATION, &bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "entry_number": "JRN-HTTP-CLOSED-31",
                        "entry_date": "2026-12-20",
                        "description": "Harus ditolak",
                        "idempotency_key": "http-closed-31",
                        "lines": [
                            {"account_code": "5220", "debit": "100000", "credit": "0", "memo": "x"},
                            {"account_code": "1110", "debit": "0", "credit": "100000", "memo": "y"}
                        ]
                    })
                    .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(rejected_resp.status(), StatusCode::CONFLICT);

    // 5. HR employee + 24/7 NOC shift + attendance + payroll recap
    let emp_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/hr/employees")
                .header(header::AUTHORIZATION, &bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "employee_code": "EMP-HTTP-31",
                        "full_name": "Budi Shift NOC",
                        "department": "noc",
                        "role_title": "NOC 24/7",
                        "base_salary": "6000000",
                        "hourly_overtime_rate": "50000",
                        "psb_incentive_rate": "100000"
                    })
                    .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(emp_resp.status(), StatusCode::CREATED);
    let emp_json: serde_json::Value =
        serde_json::from_slice(&emp_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("emp");
    let emp_id = emp_json["id"].as_str().unwrap();

    let shift_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/hr/shifts")
                .header(header::AUTHORIZATION, &bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "employee_id": emp_id,
                        "shift_date": "2026-12-20",
                        "shift_code": "malam",
                        "start_time": "22:00",
                        "end_time": "06:00"
                    })
                    .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(shift_resp.status(), StatusCode::CREATED);
    let shift_json: serde_json::Value = serde_json::from_slice(
        &shift_resp
            .into_body()
            .collect()
            .await
            .expect("b")
            .to_bytes(),
    )
    .expect("shift");
    let shift_id = shift_json["shift_id"].as_str().unwrap();

    let att_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/hr/attendances")
                .header(header::AUTHORIZATION, &bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "employee_id": emp_id,
                        "shift_schedule_id": shift_id,
                        "attendance_date": "2026-12-20",
                        "status": "present",
                        "overtime_hours": "2",
                        "psb_installations_count": 2,
                        "notes": "Shift malam lancar"
                    })
                    .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(att_resp.status(), StatusCode::CREATED);

    let recap_resp = build_router(state)
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/v1/hr/payroll-recap?start_date=2026-12-01&end_date=2026-12-31")
                .header(header::AUTHORIZATION, &bearer)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(recap_resp.status(), StatusCode::OK);
    let recap: serde_json::Value = serde_json::from_slice(
        &recap_resp
            .into_body()
            .collect()
            .await
            .expect("b")
            .to_bytes(),
    )
    .expect("recap");
    assert_eq!(recap[0]["payroll"]["gross_pay"], "6300000.00");
}
