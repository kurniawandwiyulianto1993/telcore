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
use telcore_core::JwtService;
use telcore_core::SecretString;
use telcore_db::platform::auth::AuthRepo;
use telcore_db::platform::auth::CreateUserInput;
use tower::ServiceExt;
use uuid::Uuid;

#[sqlx::test(migrations = "../../crates/db/migrations")]
async fn ticketing_itsm_sla_comments_attachments_and_auditor_rbac(pool: PgPool) {
    let jwt = test_jwt_service();
    let state =
        AppState::with_default_limiter(Some(pool.clone()), None, test_metrics_handle(), Some(jwt));
    let noc_hash = hash_password(&SecretString::new("TktNoc!2026").expect("pw")).expect("hash");
    let aud_hash = hash_password(&SecretString::new("TktAud!2026").expect("pw")).expect("hash");

    AuthRepo::create_user(
        &pool,
        CreateUserInput {
            username: "tkt_noc".to_string(),
            email: "tkt_noc@telcore.local".to_string(),
            password_hash: noc_hash,
            full_name: "NOC Engineer".to_string(),
            role_slugs: vec!["noc_engineer".to_string()],
            branch_ids: vec![],
            all_branches: true,
        },
    )
    .await
    .expect("noc user");
    AuthRepo::create_user(
        &pool,
        CreateUserInput {
            username: "tkt_aud".to_string(),
            email: "tkt_aud@telcore.local".to_string(),
            password_hash: aud_hash,
            full_name: "Ticketing Auditor".to_string(),
            role_slugs: vec!["auditor".to_string()],
            branch_ids: vec![],
            all_branches: true,
        },
    )
    .await
    .expect("aud user");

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

    let noc_bearer = login("tkt_noc", "TktNoc!2026").await;
    let aud_bearer = login("tkt_aud", "TktAud!2026").await;

    // Auditor can read tickets (200) but CANNOT create ticket (403)
    let aud_get = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/v1/ticketing/tickets")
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
                .uri("/api/v1/ticketing/tickets")
                .header(header::AUTHORIZATION, &aud_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"ticket_type":"incident","category":"fiber_cut","subject":"Blocked","description":"Blocked","impact":"high","urgency":"high"}"#,
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(aud_post.status(), StatusCode::FORBIDDEN);

    // NOC creates P1 Incident (high x high)
    let create_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/ticketing/tickets")
                .header(header::AUTHORIZATION, &noc_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"ticket_type":"incident","category":"fiber_cut","subject":"Kabel putus ODP-09","description":"Redaman LOS","impact":"high","urgency":"high"}"#,
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(create_resp.status(), StatusCode::CREATED);
    let tkt_json: serde_json::Value = serde_json::from_slice(
        &create_resp
            .into_body()
            .collect()
            .await
            .expect("b")
            .to_bytes(),
    )
    .expect("json");
    assert_eq!(tkt_json["priority"], "p1");
    let tkt_id = tkt_json["id"].as_str().expect("tkt_id");

    // Add internal note -> customer_notified == false
    let int_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/ticketing/tickets/{tkt_id}/comments"))
                .header(header::AUTHORIZATION, &noc_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"visibility":"internal","body":"Internal NOC note"}"#,
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(int_resp.status(), StatusCode::CREATED);
    let int_json: serde_json::Value =
        serde_json::from_slice(&int_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("json");
    assert_eq!(int_json["customer_notified"], false);

    // Add public comment -> customer_notified == true
    let pub_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/ticketing/tickets/{tkt_id}/comments"))
                .header(header::AUTHORIZATION, &noc_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"visibility":"public","body":"Teknisi sedang menuju lokasi"}"#,
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(pub_resp.status(), StatusCode::CREATED);
    let pub_json: serde_json::Value =
        serde_json::from_slice(&pub_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("json");
    assert_eq!(pub_json["customer_notified"], true);

    // Check SLA evaluation endpoint
    let sla_resp = build_router(state)
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/api/v1/ticketing/tickets/{tkt_id}/sla"))
                .header(header::AUTHORIZATION, &aud_bearer)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(sla_resp.status(), StatusCode::OK);
}

#[sqlx::test(migrations = "../../crates/db/migrations")]
async fn field_service_work_order_visibility_isolation_and_auditor_rbac(pool: PgPool) {
    let jwt = test_jwt_service();
    let state =
        AppState::with_default_limiter(Some(pool.clone()), None, test_metrics_handle(), Some(jwt));

    let noc_hash = hash_password(&SecretString::new("FsNoc!2026").expect("pw")).expect("hash");
    let tech_a_hash = hash_password(&SecretString::new("FsTechA!2026").expect("pw")).expect("hash");
    let tech_b_hash = hash_password(&SecretString::new("FsTechB!2026").expect("pw")).expect("hash");
    let aud_hash = hash_password(&SecretString::new("FsAud!2026").expect("pw")).expect("hash");

    AuthRepo::create_user(
        &pool,
        CreateUserInput {
            username: "fs_noc".to_string(),
            email: "fs_noc@telcore.local".to_string(),
            password_hash: noc_hash,
            full_name: "FS NOC".to_string(),
            role_slugs: vec!["noc_engineer".to_string()],
            branch_ids: vec![],
            all_branches: true,
        },
    )
    .await
    .expect("noc");
    let tech_a = AuthRepo::create_user(
        &pool,
        CreateUserInput {
            username: "fs_tech_a".to_string(),
            email: "fs_tech_a@telcore.local".to_string(),
            password_hash: tech_a_hash,
            full_name: "Tech A".to_string(),
            role_slugs: vec!["field_technician".to_string()],
            branch_ids: vec![],
            all_branches: true,
        },
    )
    .await
    .expect("tech_a");
    let _tech_b = AuthRepo::create_user(
        &pool,
        CreateUserInput {
            username: "fs_tech_b".to_string(),
            email: "fs_tech_b@telcore.local".to_string(),
            password_hash: tech_b_hash,
            full_name: "Tech B".to_string(),
            role_slugs: vec!["field_technician".to_string()],
            branch_ids: vec![],
            all_branches: true,
        },
    )
    .await
    .expect("tech_b");
    AuthRepo::create_user(
        &pool,
        CreateUserInput {
            username: "fs_aud".to_string(),
            email: "fs_aud@telcore.local".to_string(),
            password_hash: aud_hash,
            full_name: "FS Auditor".to_string(),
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

    let noc_bearer = login("fs_noc", "FsNoc!2026").await;
    let tech_a_bearer = login("fs_tech_a", "FsTechA!2026").await;
    let tech_b_bearer = login("fs_tech_b", "FsTechB!2026").await;
    let aud_bearer = login("fs_aud", "FsAud!2026").await;

    let bid: Uuid = sqlx::query_scalar!(
        "INSERT INTO branches (code, name) VALUES ('FS-HTTP', 'Medan FS') RETURNING id"
    )
    .fetch_one(&pool)
    .await
    .expect("branch");
    let cid: Uuid = sqlx::query_scalar!(
        "INSERT INTO customers (customer_code, customer_type, full_name, phone, billing_address)
         VALUES ('CUST-FS-HTTP', 'residential', 'Pelanggan HTTP', '0812111222', 'Medan') RETURNING id"
    )
    .fetch_one(&pool)
    .await
    .expect("cust");
    let loc_id: Uuid = sqlx::query_scalar!(
        "INSERT INTO customer_service_locations (customer_id, branch_id, site_label, installation_address)
         VALUES ($1, $2, 'Home', 'Medan') RETURNING id",
        cid,
        bid
    )
    .fetch_one(&pool)
    .await
    .expect("loc");
    let pkg_id: Uuid = sqlx::query_scalar!(
        "INSERT INTO service_packages (code, name, download_mbps, upload_mbps, currency, otc_amount, mrc_amount, sla_tier, radius_profile)
         VALUES ('PKG-FS-HTTP', 'Fiber 50', 50, 50, 'IDR', 100000, 300000, 'silver', 'prof-50') RETURNING id"
    )
    .fetch_one(&pool)
    .await
    .expect("pkg");
    let sub_id: Uuid = sqlx::query_scalar!(
        "INSERT INTO subscriptions (subscription_code, customer_id, service_location_id, package_id, status)
         VALUES ('SUB-FS-HTTP', $1, $2, $3, 'pending_install') RETURNING id",
        cid,
        loc_id,
        pkg_id
    )
    .fetch_one(&pool)
    .await
    .expect("sub");

    // Auditor CANNOT create WO (403)
    let aud_post = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/field-service/work-orders")
                .header(header::AUTHORIZATION, &aud_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"wo_kind":"psb_installation","subscription_id":"{sub_id}","assigned_technician_id":"{}","scheduled_at":"2026-12-20T09:00:00Z"}}"#,
                    tech_a.id
                )))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(aud_post.status(), StatusCode::FORBIDDEN);

    // NOC assigns WO to Tech A
    let wo_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/field-service/work-orders")
                .header(header::AUTHORIZATION, &noc_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"wo_kind":"psb_installation","branch_id":"{bid}","subscription_id":"{sub_id}","assigned_technician_id":"{}","scheduled_at":"2026-12-20T09:00:00Z"}}"#,
                    tech_a.id
                )))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(wo_resp.status(), StatusCode::CREATED);
    let wo_json: serde_json::Value =
        serde_json::from_slice(&wo_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("json");
    let wo_id = wo_json["id"].as_str().expect("wo_id");

    // Tech A sees 1 WO; Tech B sees 0 WOs (strict visibility isolation!)
    let list_a = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/v1/field-service/work-orders")
                .header(header::AUTHORIZATION, &tech_a_bearer)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(list_a.status(), StatusCode::OK);
    let rows_a: Vec<serde_json::Value> =
        serde_json::from_slice(&list_a.into_body().collect().await.expect("b").to_bytes())
            .expect("json");
    assert_eq!(rows_a.len(), 1);

    let list_b = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/v1/field-service/work-orders")
                .header(header::AUTHORIZATION, &tech_b_bearer)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(list_b.status(), StatusCode::OK);
    let rows_b: Vec<serde_json::Value> =
        serde_json::from_slice(&list_b.into_body().collect().await.expect("b").to_bytes())
            .expect("json");
    assert_eq!(rows_b.len(), 0);

    // Tech A accepts & GPS check-in
    let acc = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/field-service/work-orders/{wo_id}/accept"))
                .header(header::AUTHORIZATION, &tech_a_bearer)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(acc.status(), StatusCode::OK);

    let ci = build_router(state)
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/field-service/work-orders/{wo_id}/checkin"))
                .header(header::AUTHORIZATION, &tech_a_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"latitude":3.5952,"longitude":98.6722}"#))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(ci.status(), StatusCode::OK);
}

#[sqlx::test(migrations = "../../crates/db/migrations")]
async fn ops_carrier_autodispatch_kb_offline_sync_and_csat_http_e2e(pool: PgPool) {
    let pw_hash =
        telcore_core::hash_password(&SecretString::new("SuperPass123!".to_string()).unwrap())
            .expect("hash");
    let admin = AuthRepo::create_user(
        &pool,
        telcore_db::platform::auth::CreateUserInput {
            username: "ops_admin_30".into(),
            email: "ops_admin_30@telcore.local".into(),
            password_hash: pw_hash,
            full_name: "Ops Admin 30".into(),
            role_slugs: vec!["super_admin".into()],
            branch_ids: vec![],
            all_branches: true,
        },
    )
    .await
    .expect("admin");

    let jwt = JwtService::new(
        SecretString::new("super-long-test-jwt-secret-for-issue-30-ops-advanced".to_string())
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
                    r#"{"identifier":"ops_admin_30","password":"SuperPass123!"}"#,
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
        "INSERT INTO branches (code, name, is_active) VALUES ('OPS-HTTP', 'Ops HTTP', true) RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .expect("branch");
    let cust_id: Uuid = sqlx::query_scalar(
        "INSERT INTO customers (customer_code, customer_type, full_name, phone, billing_address)
         VALUES ('CUST-OPS-HTTP', 'corporate', 'PT Carrier HTTP', '081200031', 'Jakarta') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .expect("cust");
    let loc_id: Uuid = sqlx::query_scalar(
        "INSERT INTO customer_service_locations (customer_id, branch_id, site_label, installation_address)
         VALUES ($1, $2, 'DC1', 'Jakarta') RETURNING id",
    )
    .bind(cust_id)
    .bind(branch_id)
    .fetch_one(&pool)
    .await
    .expect("loc");
    let pkg_id: Uuid = sqlx::query_scalar(
        "INSERT INTO service_packages (code, name, download_mbps, upload_mbps, otc_amount, mrc_amount, sla_tier, radius_profile)
         VALUES ('PKG-OPS-HTTP', 'Metro-E 1G', 1000, 1000, 0, 12000000, 'platinum', 'prof-me-1g') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .expect("pkg");
    let sub_id: Uuid = sqlx::query_scalar(
        "INSERT INTO subscriptions (subscription_code, customer_id, service_location_id, package_id, status)
         VALUES ('SUB-OPS-HTTP', $1, $2, $3, 'active') RETURNING id",
    )
    .bind(cust_id)
    .bind(loc_id)
    .bind(pkg_id)
    .fetch_one(&pool)
    .await
    .expect("sub");

    // 1. Carrier service (ASN/BGP/VLAN/Cross-Connect)
    let car_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/ops/carrier-services")
                .header(header::AUTHORIZATION, &bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "subscription_id": sub_id,
                        "service_type": "metro_e",
                        "asn": 65100,
                        "bgp_peer_ip": "103.50.60.1",
                        "vlan_id": 1500,
                        "bandwidth_mbps": 1000,
                        "circuit_id": "CIR-HTTP-30",
                        "dc_facility": "IDC Duren Tiga"
                    })
                    .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(car_resp.status(), StatusCode::CREATED);

    // 2. Technician profile & Auto-Dispatch
    let prof_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/ops/technicians/profile")
                .header(header::AUTHORIZATION, &bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "user_id": admin.id,
                        "latitude": 3.5952,
                        "longitude": 98.6722,
                        "skills": ["splicing", "bgp"],
                        "is_available": true
                    })
                    .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(prof_resp.status(), StatusCode::OK);

    let disp_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/v1/ops/auto-dispatch?lat=3.596&lon=98.673&skill=splicing")
                .header(header::AUTHORIZATION, &bearer)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(disp_resp.status(), StatusCode::OK);
    let recs: serde_json::Value =
        serde_json::from_slice(&disp_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("recs");
    assert_eq!(recs.as_array().unwrap().len(), 1);

    // 3. KB article & suggestion
    let kb_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/ops/kb/articles")
                .header(header::AUTHORIZATION, &bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "slug": "metro-e-vlan-check",
                        "title": "Runbook Cek VLAN Metro-E",
                        "category": "incident",
                        "body_markdown": "Cek tag QinQ pada port uplink.",
                        "tags": ["vlan", "metro-e"]
                    })
                    .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(kb_resp.status(), StatusCode::CREATED);

    let sug_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/v1/ops/kb/suggest?category=incident&q=vlan")
                .header(header::AUTHORIZATION, &bearer)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(sug_resp.status(), StatusCode::OK);

    // 4. Offline WO + photo sync deduplication
    let wo_id: Uuid = sqlx::query_scalar(
        "INSERT INTO field_work_orders (wo_number, wo_kind, subscription_id, branch_id, assigned_technician_id, scheduled_at, status)
         VALUES ('WO-HTTP-30', 'incident_repair', $1, $2, $3, NOW(), 'checked_in') RETURNING id",
    )
    .bind(sub_id)
    .bind(branch_id)
    .bind(admin.id)
    .fetch_one(&pool)
    .await
    .expect("wo");

    let sync_body = serde_json::json!({
        "items": [{
            "client_sync_id": "pwa-sync-http-30",
            "work_order_id": wo_id,
            "notes": "Foto instalasi offline",
            "photos": [{"filename": "before.jpg", "base64Data": "abc"}]
        }]
    })
    .to_string();

    let sync1 = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/ops/offline-sync")
                .header(header::AUTHORIZATION, &bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(sync_body.clone()))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(sync1.status(), StatusCode::OK);
    let s1: serde_json::Value =
        serde_json::from_slice(&sync1.into_body().collect().await.expect("b").to_bytes())
            .expect("s1");
    assert_eq!(s1["synced"][0]["deduplicated"], false);

    let sync2 = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/ops/offline-sync")
                .header(header::AUTHORIZATION, &bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(sync_body))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(sync2.status(), StatusCode::OK);
    let s2: serde_json::Value =
        serde_json::from_slice(&sync2.into_body().collect().await.expect("b").to_bytes())
            .expect("s2");
    assert_eq!(s2["synced"][0]["deduplicated"], true);

    // 5. CSAT/NPS survey & per-technician operational analytics
    let ticket_id: Uuid = sqlx::query_scalar(
        "INSERT INTO tickets (ticket_number, ticket_type, category, subject, description, impact, urgency, priority, response_target_minutes, resolution_target_minutes, customer_id, subscription_id, branch_id, status)
         VALUES ('TKT-HTTP-30', 'incident', 'connectivity', 'VLAN Down', 'Packet loss', 'high', 'high', 'p1', 15, 120, $1, $2, $3, 'resolved') RETURNING id",
    )
    .bind(cust_id)
    .bind(sub_id)
    .bind(branch_id)
    .fetch_one(&pool)
    .await
    .expect("ticket");

    let csat_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/ops/csat-nps")
                .header(header::AUTHORIZATION, &bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "ticket_id": ticket_id,
                        "technician_id": admin.id,
                        "customer_id": cust_id,
                        "channel": "whatsapp",
                        "csat_score": 5,
                        "nps_score": 10,
                        "feedback": "Mantap"
                    })
                    .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(csat_resp.status(), StatusCode::CREATED);

    let ana_resp = build_router(state)
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!(
                    "/api/v1/ops/csat-nps/analytics?technician_id={}",
                    admin.id
                ))
                .header(header::AUTHORIZATION, &bearer)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(ana_resp.status(), StatusCode::OK);
    let ana: serde_json::Value =
        serde_json::from_slice(&ana_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("ana");
    assert_eq!(ana["total_responses"], 1);
    assert_eq!(ana["nps_score"], "100");
}
