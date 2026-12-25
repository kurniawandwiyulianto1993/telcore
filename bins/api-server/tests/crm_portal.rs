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
use sqlx::PgPool;
use telcore_core::hash_password;
use telcore_core::BranchCode;
use telcore_core::JwtService;
use telcore_core::SecretString;
use telcore_core::TRACE_ID_HEADER;
use telcore_db::platform::auth::AuthRepo;
use telcore_db::platform::auth::CreateUserInput;
use telcore_db::platform::branches::BranchRepo;
use telcore_db::platform::branches::CreateBranchInput;
use tower::ServiceExt;
use uuid::Uuid;

#[sqlx::test(migrations = "../../crates/db/migrations")]
async fn crm_customers_crud_multiservice_and_npwp_audit_trail(pool: PgPool) {
    let b1 = BranchRepo::create(
        &pool,
        CreateBranchInput {
            code: BranchCode::parse("MDN-C1").expect("code"),
            name: "Cabang Medan CRM".to_string(),
            region: None,
            address: None,
        },
    )
    .await
    .expect("b1");

    let b2 = BranchRepo::create(
        &pool,
        CreateBranchInput {
            code: BranchCode::parse("DEL-C2").expect("code"),
            name: "Cabang Deli Serdang CRM".to_string(),
            region: None,
            address: None,
        },
    )
    .await
    .expect("b2");

    let pw_hash = hash_password(&SecretString::new("SalesPass#2026").expect("pw")).expect("hash");
    let _sales = AuthRepo::create_user(
        &pool,
        CreateUserInput {
            username: "sales.lead".to_string(),
            email: "sales.lead@telcore.id".to_string(),
            password_hash: pw_hash,
            full_name: "Sales Lead".to_string(),
            role_slugs: vec!["super_admin".to_string()],
            branch_ids: vec![],
            all_branches: true,
        },
    )
    .await
    .expect("sales user");

    let state = AppState::with_default_limiter(
        Some(pool),
        None,
        test_metrics_handle(),
        Some(test_jwt_service()),
    );

    let login_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/auth/login")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"identifier":"sales.lead","password":"SalesPass#2026"}"#,
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    let tokens: TokenResponse = serde_json::from_slice(
        &login_resp
            .into_body()
            .collect()
            .await
            .expect("b")
            .to_bytes(),
    )
    .expect("tokens");
    let bearer = format!("Bearer {}", tokens.access_token);

    // 1. Invalid residential customer (missing NIK) -> 400 Bad Request
    let invalid_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/customers")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, &bearer)
                .body(Body::from(
                    r#"{"customer_code":"CUST-RES-001","customer_type":"residential","full_name":"Rina","phone":"081200001111","billing_address":"Jl. Merdeka 1"}"#,
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(invalid_resp.status(), StatusCode::BAD_REQUEST);

    // 2. Create Corporate customer with NPWP & separate tech/finance contacts -> 201 Created
    let create_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/customers")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, &bearer)
                .body(Body::from(
                    r#"{"customer_code":"CUST-CORP-100","customer_type":"corporate","full_name":"Hendra Wijaya","company_name":"PT Medan Prima Net","npwp":"01.234.567.8-901.000","phone":"081299998888","email":"billing@mprima.id","billing_address":"Jl. Asia No. 12, Medan","technical_contact":{"name":"Dedi NOC","email":"dedi@mprima.id","phone":"081300001111"},"finance_contact":{"name":"Lina Fin","email":"lina@mprima.id","phone":"081300002222"}}"#,
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(create_resp.status(), StatusCode::CREATED);
    let created: serde_json::Value = serde_json::from_slice(
        &create_resp
            .into_body()
            .collect()
            .await
            .expect("b")
            .to_bytes(),
    )
    .expect("created json");
    let cust_id = created["id"].as_str().expect("id").to_string();

    // 3. Attach 2 service locations across 2 different branches
    for (bid, label, addr) in [
        (b1.id, "Kantor Pusat", "Jl. Asia No. 12"),
        (b2.id, "Pabrik Tanjung Morawa", "Jl. Lintas Sumatera KM 18"),
    ] {
        let loc_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/customers/{cust_id}/service-locations"))
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::AUTHORIZATION, &bearer)
                    .body(Body::from(
                        serde_json::json!({
                            "branch_id": bid,
                            "site_label": label,
                            "installation_address": addr,
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(loc_resp.status(), StatusCode::CREATED);
    }

    // 4. Update NPWP with explicit trace_id -> must be recorded in audit_logs with before & after
    let trace_id = "trace-npwp-update-001";
    let patch_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("PATCH")
                .uri(format!("/api/v1/customers/{cust_id}"))
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, &bearer)
                .header(TRACE_ID_HEADER, trace_id)
                .body(Body::from(r#"{"npwp":"09.876.543.2-109.000"}"#))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(patch_resp.status(), StatusCode::OK);

    // Verify audit_logs captured NPWP before & after with matching request_id
    let audit_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/audit-logs?request_id={trace_id}"))
                .header(header::AUTHORIZATION, &bearer)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(audit_resp.status(), StatusCode::OK);
    let audits: Vec<serde_json::Value> = serde_json::from_slice(
        &audit_resp
            .into_body()
            .collect()
            .await
            .expect("b")
            .to_bytes(),
    )
    .expect("audits");
    assert_eq!(audits.len(), 1);
    assert_eq!(audits[0]["action"], "customer.updated");
    assert_eq!(audits[0]["before_payload"]["npwp"], "012345678901000");
    assert_eq!(audits[0]["after_payload"]["npwp"], "098765432109000");

    // 5. Search by new NPWP and branch b2
    let search_resp = build_router(state)
        .oneshot(
            Request::builder()
                .uri(format!(
                    "/api/v1/customers?q=098765432109000&branch_id={}",
                    b2.id
                ))
                .header(header::AUTHORIZATION, &bearer)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(search_resp.status(), StatusCode::OK);
    let found: Vec<serde_json::Value> = serde_json::from_slice(
        &search_resp
            .into_body()
            .collect()
            .await
            .expect("b")
            .to_bytes(),
    )
    .expect("found");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0]["id"], cust_id);
}

#[sqlx::test(migrations = "../../crates/db/migrations")]
async fn crm_lead_pipeline_odp_coverage_baa_and_auditor_rbac(pool: PgPool) {
    use telcore_core::hash_password;

    let jwt = test_jwt_service();
    let state =
        AppState::with_default_limiter(Some(pool.clone()), None, test_metrics_handle(), Some(jwt));

    let cs_hash = hash_password(&SecretString::new("CrmCs!2026").expect("pw")).expect("hash");
    AuthRepo::create_user(
        &pool,
        CreateUserInput {
            username: "crm_cs".to_string(),
            email: "crm_cs@telcore.local".to_string(),
            password_hash: cs_hash,
            full_name: "CRM Sales".to_string(),
            role_slugs: vec!["sales_cs".to_string()],
            branch_ids: vec![],
            all_branches: true,
        },
    )
    .await
    .expect("cs");

    let aud_hash = hash_password(&SecretString::new("CrmAud!2026").expect("pw")).expect("hash");
    AuthRepo::create_user(
        &pool,
        CreateUserInput {
            username: "crm_aud".to_string(),
            email: "crm_aud@telcore.local".to_string(),
            password_hash: aud_hash,
            full_name: "CRM Auditor".to_string(),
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

    let cs_bearer = login("crm_cs", "CrmCs!2026").await;
    let aud_bearer = login("crm_aud", "CrmAud!2026").await;

    let bid: Uuid = sqlx::query_scalar!(
        "INSERT INTO branches (code, name) VALUES ('CRM-HTTP', 'Medan HTTP') RETURNING id"
    )
    .fetch_one(&pool)
    .await
    .expect("branch");
    let pkg_id: Uuid = sqlx::query_scalar!(
        "INSERT INTO service_packages (code, name, download_mbps, upload_mbps, currency, otc_amount, mrc_amount, sla_tier, radius_profile)
         VALUES ('CRM-HTTP-50', 'Fiber 50', 50, 50, 'IDR', 0, 300000, 'silver', 'prof-50m') RETURNING id"
    )
    .fetch_one(&pool)
    .await
    .expect("pkg");

    // Auditor can check ODP coverage (200) but CANNOT create leads (403)
    let aud_cov = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/v1/crm/coverage/odp?lat=3.5952&lon=98.6722&max_radius_meters=500")
                .header(header::AUTHORIZATION, &aud_bearer)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(aud_cov.status(), StatusCode::OK);

    let aud_create = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/crm/leads")
                .header(header::AUTHORIZATION, &aud_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"full_name":"Blocked","phone":"0812000","installation_address":"Medan","branch_id":"{bid}","channel":"web"}}"#
                )))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(aud_create.status(), StatusCode::FORBIDDEN);

    // Sales CS creates lead -> transitions to qualified -> converts to pending_install subscription
    let create_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/crm/leads")
                .header(header::AUTHORIZATION, &cs_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"full_name":"Budi Prospek","phone":"0812345000","installation_address":"Jl. Merdeka 1, Medan","branch_id":"{bid}","desired_package_id":"{pkg_id}","channel":"whatsapp"}}"#
                )))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(create_resp.status(), StatusCode::CREATED);
    let created: serde_json::Value = serde_json::from_slice(
        &create_resp
            .into_body()
            .collect()
            .await
            .expect("b")
            .to_bytes(),
    )
    .expect("json");
    let lead_id = created["id"].as_str().expect("lead id");

    let qual_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/crm/leads/{lead_id}/transition"))
                .header(header::AUTHORIZATION, &cs_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"to_status":"qualified"}"#))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(qual_resp.status(), StatusCode::OK);

    let conv_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/crm/leads/{lead_id}/convert"))
                .header(header::AUTHORIZATION, &cs_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"lock_in_months":12}"#))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(conv_resp.status(), StatusCode::CREATED);
    let conv_json: serde_json::Value =
        serde_json::from_slice(&conv_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("json");
    assert_eq!(conv_json["subscription_status"], "pending_install");
    let sub_id = conv_json["subscription_id"].as_str().expect("sub id");

    // Generate BAA PDF
    let baa_resp = build_router(state)
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/crm/baa")
                .header(header::AUTHORIZATION, &cs_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::ACCEPT, "application/pdf")
                .body(Body::from(format!(
                    r#"{{"subscription_id":"{sub_id}","activation_date":"2026-12-20","technician_name":"Teknisi 1","customer_signer_name":"Budi Prospek","lock_in_months":12}}"#
                )))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(baa_resp.status(), StatusCode::CREATED);
    let pdf_bytes = baa_resp.into_body().collect().await.expect("b").to_bytes();
    assert!(pdf_bytes.starts_with(
        b"%PDF-1.4
"
    ));
}

#[sqlx::test(migrations = "../../crates/db/migrations")]
async fn customer_portal_self_service_and_anti_idor_security_http(pool: PgPool) {
    let jwt = JwtService::new(
        SecretString::new("portal-test-secret-0123456789abcdef-long-key".to_string()).unwrap(),
        900,
    )
    .expect("jwt");
    let state =
        AppState::with_default_limiter(Some(pool.clone()), None, test_metrics_handle(), Some(jwt));
    let app = build_router(state);

    let branch_id: Uuid = sqlx::query_scalar(
        "INSERT INTO branches (code, name) VALUES ('MDN', 'Medan') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .expect("branch");

    let pkg_50: Uuid = sqlx::query_scalar(
        r#"
        INSERT INTO service_packages (code, name, download_mbps, upload_mbps, otc_amount, mrc_amount, sla_tier, radius_profile)
        VALUES ('PORTAL-50', 'Home 50 Mbps', 50, 25, 100000, 280000, 'silver', 'home-50')
        RETURNING id
        "#,
    )
    .fetch_one(&pool)
    .await
    .expect("pkg50");

    let pkg_100: Uuid = sqlx::query_scalar(
        r#"
        INSERT INTO service_packages (code, name, download_mbps, upload_mbps, otc_amount, mrc_amount, sla_tier, radius_profile)
        VALUES ('PORTAL-100', 'Home 100 Mbps', 100, 50, 100000, 450000, 'gold', 'home-100')
        RETURNING id
        "#,
    )
    .fetch_one(&pool)
    .await
    .expect("pkg100");

    let pw_hash =
        telcore_core::hash_password(&SecretString::new("PortalPass!123".to_string()).unwrap())
            .expect("hash");

    // Seed Customer Alice (portal user) and Customer Bob (victim of IDOR attempts)
    async fn seed_portal_customer(
        pool: &PgPool,
        tag: &str,
        pw_hash: &str,
        branch_id: Uuid,
        pkg_id: Uuid,
    ) -> (String, Uuid, Uuid, Uuid, Uuid) {
        let username = format!("cust_{tag}");
        let user_id: Uuid = sqlx::query_scalar(
            r#"
            INSERT INTO users (username, email, password_hash, full_name, is_active, all_branches)
            VALUES ($1, $2, $3, $4, TRUE, FALSE)
            RETURNING id
            "#,
        )
        .bind(&username)
        .bind(format!("{username}@example.com"))
        .bind(pw_hash)
        .bind(format!("Pelanggan {tag}"))
        .fetch_one(pool)
        .await
        .expect("user");

        let customer_id: Uuid = sqlx::query_scalar(
            r#"
            INSERT INTO customers (customer_code, customer_type, full_name, phone, email, billing_address)
            VALUES ($1, 'residential', $2, $3, $4, 'Jl. Gatot Subroto No. 10')
            RETURNING id
            "#,
        )
        .bind(format!("CUST-P-{tag}"))
        .bind(format!("Pelanggan {tag}"))
        .bind(format!("0813000{tag}"))
        .bind(format!("{username}@example.com"))
        .fetch_one(pool)
        .await
        .expect("customer");

        telcore_db::crm::customer_portal::bind_user_to_customer_portal(pool, user_id, customer_id)
            .await
            .expect("bind");

        let loc_id: Uuid = sqlx::query_scalar(
            "INSERT INTO customer_service_locations (customer_id, branch_id, site_label, installation_address) VALUES ($1, $2, 'Rumah', 'Jl. Gatot Subroto No. 10') RETURNING id",
        )
        .bind(customer_id)
        .bind(branch_id)
        .fetch_one(pool)
        .await
        .expect("loc");

        let sub_id: Uuid = sqlx::query_scalar(
            "INSERT INTO subscriptions (subscription_code, customer_id, service_location_id, package_id, status) VALUES ($1, $2, $3, $4, 'active') RETURNING id",
        )
        .bind(format!("SUB-P-{tag}"))
        .bind(customer_id)
        .bind(loc_id)
        .bind(pkg_id)
        .fetch_one(pool)
        .await
        .expect("sub");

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
                '2026-12-01', '2026-12-10', 280000.0000, 0.0000, 310800.0000,
                'issued', FALSE, 31, 31
            )
            RETURNING id
            "#,
        )
        .bind(format!("INV-P-202612-{tag}"))
        .bind(sub_id)
        .bind(customer_id)
        .bind(format!("idem-p-{tag}"))
        .fetch_one(pool)
        .await
        .expect("inv");

        sqlx::query(
            "INSERT INTO invoice_items (invoice_id, item_kind, description, quantity, unit_amount, line_amount) VALUES ($1, 'package_mrc', 'Home 50 Mbps', 1, 280000.0000, 280000.0000)",
        )
        .bind(inv_id)
        .execute(pool)
        .await
        .expect("item");

        let tkt_id: Uuid = sqlx::query_scalar(
            r#"
            INSERT INTO tickets (
                ticket_number, ticket_type, category, subject, description,
                status, impact, urgency, priority, branch_id, customer_id,
                subscription_id, calendar_mode, response_target_minutes, resolution_target_minutes
            )
            VALUES ($1, 'incident', 'connectivity_down', $2, 'Modem LOS', 'new', 'medium', 'high', 'p2', $3, $4, $5, '24x7', 30, 240)
            RETURNING id
            "#,
        )
        .bind(format!("TKT-P-{tag}"))
        .bind(format!("Gangguan {tag}"))
        .bind(branch_id)
        .bind(customer_id)
        .bind(sub_id)
        .fetch_one(pool)
        .await
        .expect("tkt");

        sqlx::query("INSERT INTO ticket_comments (ticket_id, visibility, body) VALUES ($1, 'internal', 'RAHASIA NOC')")
            .bind(tkt_id)
            .execute(pool)
            .await
            .expect("internal note");

        (username, customer_id, sub_id, inv_id, tkt_id)
    }

    let (alice_user, _alice_cust, alice_sub, alice_inv, alice_tkt) =
        seed_portal_customer(&pool, "alice", &pw_hash, branch_id, pkg_50).await;
    let (_bob_user, _bob_cust, bob_sub, bob_inv, bob_tkt) =
        seed_portal_customer(&pool, "bob", &pw_hash, branch_id, pkg_50).await;

    // Login as Alice
    let login_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/auth/login")
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::json!({ "identifier": alice_user, "password": "PortalPass!123" })
                        .to_string(),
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
    .expect("json");
    let alice_token = login_json["access_token"].as_str().expect("token");

    // 1. Alice accesses her own overview, PDF, VA/QRIS payment, ticket (internal note hidden), and upgrade
    let ov_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/portal/overview")
                .header("authorization", format!("Bearer {alice_token}"))
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(ov_resp.status(), StatusCode::OK);
    let ov_json: serde_json::Value =
        serde_json::from_slice(&ov_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("json");
    assert_eq!(ov_json["subscriptions"].as_array().unwrap().len(), 1);
    assert_eq!(ov_json["subscriptions"][0]["connection_state"], "online");

    let pdf_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/portal/invoices/{alice_inv}/pdf"))
                .header("authorization", format!("Bearer {alice_token}"))
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(pdf_resp.status(), StatusCode::OK);
    assert_eq!(
        pdf_resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok()),
        Some("application/pdf")
    );
    let pdf_bytes = pdf_resp.into_body().collect().await.expect("b").to_bytes();
    assert!(pdf_bytes.starts_with(b"%PDF-"));

    let pay_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/portal/invoices/{alice_inv}/pay"))
                .header("authorization", format!("Bearer {alice_token}"))
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::json!({ "channel": "qris" }).to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(pay_resp.status(), StatusCode::CREATED);

    let tkt_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/portal/tickets/{alice_tkt}"))
                .header("authorization", format!("Bearer {alice_token}"))
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(tkt_resp.status(), StatusCode::OK);
    let tkt_json: serde_json::Value =
        serde_json::from_slice(&tkt_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("json");
    assert_eq!(tkt_json["comments"].as_array().unwrap().len(), 0);

    let upg_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/portal/subscriptions/{alice_sub}/upgrade"))
                .header("authorization", format!("Bearer {alice_token}"))
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::json!({ "target_package_id": pkg_100, "effective_mode": "next_cycle" })
                        .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(upg_resp.status(), StatusCode::CREATED);

    // 2. ANTI-IDOR SECURITY: Alice MUST receive 403 Forbidden on ALL of Bob's resources
    for (method, uri, body_opt) in [
        (
            "GET",
            format!("/api/v1/portal/invoices/{bob_inv}/pdf"),
            None,
        ),
        (
            "POST",
            format!("/api/v1/portal/invoices/{bob_inv}/pay"),
            Some(serde_json::json!({ "channel": "va_bca" }).to_string()),
        ),
        ("GET", format!("/api/v1/portal/tickets/{bob_tkt}"), None),
        (
            "POST",
            format!("/api/v1/portal/tickets/{bob_tkt}/comments"),
            Some(serde_json::json!({ "body": "IDOR attempt" }).to_string()),
        ),
        (
            "POST",
            "/api/v1/portal/tickets".to_string(),
            Some(
                serde_json::json!({
                    "category": "slow_speed",
                    "subject": "IDOR",
                    "description": "Cross account",
                    "subscription_id": bob_sub
                })
                .to_string(),
            ),
        ),
        (
            "GET",
            format!("/api/v1/portal/subscriptions/{bob_sub}/upgrade-options"),
            None,
        ),
        (
            "POST",
            format!("/api/v1/portal/subscriptions/{bob_sub}/upgrade"),
            Some(serde_json::json!({ "target_package_id": pkg_100 }).to_string()),
        ),
    ] {
        let mut builder = Request::builder()
            .method(method)
            .uri(&uri)
            .header("authorization", format!("Bearer {alice_token}"));
        let req = if let Some(b) = body_opt {
            builder = builder.header("content-type", "application/json");
            builder.body(Body::from(b)).expect("req")
        } else {
            builder.body(Body::empty()).expect("req")
        };
        let resp = app.clone().oneshot(req).await.expect("resp");
        assert_eq!(
            resp.status(),
            StatusCode::FORBIDDEN,
            "anti-IDOR failed for {method} {uri}"
        );
    }

    // 3. RBAC ISOLATION: Customer portal token MUST receive 403 on internal staff endpoints
    for staff_uri in [
        "/api/v1/customers",
        "/api/v1/invoices",
        "/api/v1/ticketing/tickets",
    ] {
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(staff_uri)
                    .header("authorization", format!("Bearer {alice_token}"))
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(
            resp.status(),
            StatusCode::FORBIDDEN,
            "customer_portal token leaked into staff route {staff_uri}"
        );
    }
}

#[sqlx::test(migrations = "../../crates/db/migrations")]
async fn b2b_crm_quotation_promo_expiry_and_bank_reconciliation_http_e2e(pool: PgPool) {
    let pw_hash =
        telcore_core::hash_password(&SecretString::new("SuperPass123!".to_string()).unwrap())
            .expect("hash");
    let _admin = AuthRepo::create_user(
        &pool,
        telcore_db::platform::auth::CreateUserInput {
            username: "b2b_admin".into(),
            email: "b2b_admin@telcore.local".into(),
            password_hash: pw_hash,
            full_name: "B2B Admin".into(),
            role_slugs: vec!["super_admin".into()],
            branch_ids: vec![],
            all_branches: true,
        },
    )
    .await
    .expect("admin");

    let jwt = JwtService::new(
        SecretString::new("super-long-test-jwt-secret-for-issue-29-b2b-billing".to_string())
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
                    r#"{"identifier":"b2b_admin","password":"SuperPass123!"}"#,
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

    let branch_id: Uuid = sqlx::query_scalar(
        "INSERT INTO branches (code, name, is_active) VALUES ('B2B-HTTP', 'B2B HTTP', true) RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .expect("branch");
    let cust_id: Uuid = sqlx::query_scalar(
        "INSERT INTO customers (customer_code, customer_type, full_name, phone, billing_address)
         VALUES ('CUST-HTTP-29', 'corporate', 'PT Global Net', '081299929', 'Jakarta') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .expect("cust");
    let loc_id: Uuid = sqlx::query_scalar(
        "INSERT INTO customer_service_locations (customer_id, branch_id, site_label, installation_address)
         VALUES ($1, $2, 'HQ', 'Jakarta') RETURNING id",
    )
    .bind(cust_id)
    .bind(branch_id)
    .fetch_one(&pool)
    .await
    .expect("loc");
    let pkg_id: Uuid = sqlx::query_scalar(
        "INSERT INTO service_packages (code, name, download_mbps, upload_mbps, otc_amount, mrc_amount, sla_tier, radius_profile)
         VALUES ('PKG-HTTP-29', 'Fiber 100', 100, 100, 0, 1000000, 'gold', 'prof-100') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .expect("pkg");
    let sub_id: Uuid = sqlx::query_scalar(
        "INSERT INTO subscriptions (subscription_code, customer_id, service_location_id, package_id, status)
         VALUES ('SUB-HTTP-29', $1, $2, $3, 'active') RETURNING id",
    )
    .bind(cust_id)
    .bind(loc_id)
    .bind(pkg_id)
    .fetch_one(&pool)
    .await
    .expect("sub");

    // 1. Quotation -> PDF -> 1-click contract conversion
    let q_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/b2b/quotations")
                .header(header::AUTHORIZATION, &bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "quote_number": "QT-HTTP-29",
                        "customer_id": cust_id,
                        "currency": "USD",
                        "valid_until": "2026-12-31",
                        "items": [
                            {"description": "Dedicated 100M", "quantity": 1, "unit_price": "1000", "discount_percent": "10"}
                        ]
                    })
                    .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(q_resp.status(), StatusCode::CREATED);
    let q_json: serde_json::Value =
        serde_json::from_slice(&q_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("q");
    let q_id = q_json["id"].as_str().unwrap();

    let pdf_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/api/v1/b2b/quotations/{q_id}/pdf"))
                .header(header::AUTHORIZATION, &bearer)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(pdf_resp.status(), StatusCode::OK);
    let pdf_bytes = pdf_resp.into_body().collect().await.expect("b").to_bytes();
    assert!(pdf_bytes.starts_with(b"%PDF-1.4"));

    let conv_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/b2b/quotations/{q_id}/convert"))
                .header(header::AUTHORIZATION, &bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"contract_number":"CTR-HTTP-29","start_date":"2026-12-01","end_date":"2027-11-30"}"#,
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(conv_resp.status(), StatusCode::CREATED);

    // 2. Promo 50% 3 months -> month 4 auto-expires
    let promo_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/b2b/promos")
                .header(header::AUTHORIZATION, &bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"code":"HALF3M","name":"50% 3 Bulan","discount_percent":"50","duration_months":3,"min_amount":"0"}"#,
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(promo_resp.status(), StatusCode::CREATED);

    let assign_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/b2b/subscriptions/{sub_id}/promos"))
                .header(header::AUTHORIZATION, &bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"promo_code":"HALF3M"}"#))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(assign_resp.status(), StatusCode::CREATED);
    let assign_json: serde_json::Value = serde_json::from_slice(
        &assign_resp
            .into_body()
            .collect()
            .await
            .expect("b")
            .to_bytes(),
    )
    .expect("assign");
    let sp_id = assign_json["subscription_promo_id"].as_str().unwrap();

    for expected_expired in [false, false, false, true] {
        let cyc_resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!(
                        "/api/v1/b2b/subscription-promos/{sp_id}/apply-cycle"
                    ))
                    .header(header::AUTHORIZATION, &bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"base_amount":"400000"}"#))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(cyc_resp.status(), StatusCode::OK);
        let cyc_json: serde_json::Value =
            serde_json::from_slice(&cyc_resp.into_body().collect().await.expect("b").to_bytes())
                .expect("cyc");
        assert_eq!(cyc_json["application"]["expired"], expected_expired);
    }

    // 3. Bank statement CSV import matches open invoice & Finance confirms
    let inv_id: Uuid = sqlx::query_scalar(
        "INSERT INTO invoices (invoice_number, subscription_id, customer_id, idempotency_key,
         billing_model, billing_cycle_type, period_start, period_end, issue_date, due_date, currency,
         subtotal_amount, discount_amount, total_amount, billable_days, cycle_days, status)
         VALUES ('INV-HTTP-29-001', $1, $2, 'idem-http-29', 'postpaid', 'calendar_first',
         '2026-12-01', '2026-12-31', '2026-12-01', '2026-12-15', 'IDR', 1000000, 0, 1110000, 31, 31, 'issued')
         RETURNING id",
    )
    .bind(sub_id)
    .bind(cust_id)
    .fetch_one(&pool)
    .await
    .expect("inv");

    let imp_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/b2b/bank-statements/import")
                .header(header::AUTHORIZATION, &bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "bank_name": "Mandiri",
                        "format": "csv",
                        "filename": "mandiri_dec.csv",
                        "raw_content": "date,amount,type,reference,description
2026-12-12,1110000,CR,INV-HTTP-29-001,Transfer PT Global Net
"
                    })
                    .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(imp_resp.status(), StatusCode::CREATED);
    let imp_json: serde_json::Value =
        serde_json::from_slice(&imp_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("imp");
    assert_eq!(imp_json["matched_lines"], 1);
    assert_eq!(
        imp_json["lines"][0]["suggested_invoice_id"],
        inv_id.to_string()
    );
    let line_id = imp_json["lines"][0]["id"].as_str().unwrap();

    let confirm_resp = build_router(state)
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!(
                    "/api/v1/b2b/bank-statements/lines/{line_id}/confirm"
                ))
                .header(header::AUTHORIZATION, &bearer)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(confirm_resp.status(), StatusCode::OK);
    let confirm_json: serde_json::Value = serde_json::from_slice(
        &confirm_resp
            .into_body()
            .collect()
            .await
            .expect("b")
            .to_bytes(),
    )
    .expect("confirm");
    assert_eq!(confirm_json["status"], "confirmed");
}
