mod common;
use api_server::build_router;
use api_server::outbox_dispatcher;
use api_server::AppState;
use api_server::TokenResponse;
use axum::body::Body;
use axum::http::header;
use chrono::Utc;
use common::{test_jwt_service, test_metrics_handle};
use http::Request;
use http::StatusCode;
use http_body_util::BodyExt;
use sqlx::PgPool;
use telcore_core::JwtService;
use telcore_core::SecretString;
use telcore_db::oss::radius::RadiusPools;
use telcore_db::platform::auth::AuthRepo;
use telcore_db::platform::auth::CreateUserInput;
use telcore_events::JetStreamBus;
use tower::ServiceExt;
use uuid::Uuid;

#[sqlx::test(migrations = "../../crates/db/migrations")]
async fn oss_topology_and_ipam_http_api_conflict_and_rbac(pool: PgPool) {
    use telcore_core::hash_password;

    let jwt = test_jwt_service();
    let state =
        AppState::with_default_limiter(Some(pool.clone()), None, test_metrics_handle(), Some(jwt));

    let noc_hash = hash_password(&SecretString::new("NocPass!2026").expect("pw")).expect("hash");
    AuthRepo::create_user(
        &pool,
        CreateUserInput {
            username: "noc_http".to_string(),
            email: "noc_http@telcore.local".to_string(),
            password_hash: noc_hash,
            full_name: "NOC Engineer".to_string(),
            role_slugs: vec!["noc_engineer".to_string()],
            branch_ids: vec![],
            all_branches: true,
        },
    )
    .await
    .expect("noc user");

    let aud_hash = hash_password(&SecretString::new("AudPass!2026").expect("pw")).expect("hash");
    AuthRepo::create_user(
        &pool,
        CreateUserInput {
            username: "aud_net_http".to_string(),
            email: "aud_net_http@telcore.local".to_string(),
            password_hash: aud_hash,
            full_name: "Auditor Net".to_string(),
            role_slugs: vec!["auditor".to_string()],
            branch_ids: vec![],
            all_branches: true,
        },
    )
    .await
    .expect("auditor user");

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

    let noc_bearer = login("noc_http", "NocPass!2026").await;
    let aud_bearer = login("aud_net_http", "AudPass!2026").await;

    // Seed branch + 2 subscriptions
    let branch_id: Uuid = sqlx::query_scalar!(
        r#"INSERT INTO branches (code, name) VALUES ('NET-JKT', 'Jakarta Network') RETURNING id"#
    )
    .fetch_one(&pool)
    .await
    .expect("branch");

    let pkg_id: Uuid = sqlx::query_scalar!(
        r#"INSERT INTO service_packages (code, name, download_mbps, upload_mbps, currency, otc_amount, mrc_amount, sla_tier, radius_profile)
           VALUES ('NET-PKG', 'Fiber 50', 50, 50, 'IDR', 100000, 250000, 'gold', '50m') RETURNING id"#
    )
    .fetch_one(&pool)
    .await
    .expect("pkg");

    let mut subs = Vec::new();
    for i in 1..=2 {
        let cid: Uuid = sqlx::query_scalar!(
            r#"INSERT INTO customers (customer_code, customer_type, full_name, phone, billing_address)
               VALUES ($1, 'residential', $2, $3, 'Jakarta') RETURNING id"#,
            format!("NET-C{i}"),
            format!("Cust {i}"),
            format!("081111111{i}")
        )
        .fetch_one(&pool)
        .await
        .expect("cust");
        let lid: Uuid = sqlx::query_scalar!(
            r#"INSERT INTO customer_service_locations (customer_id, branch_id, site_label, installation_address)
               VALUES ($1, $2, 'Home', 'Jakarta') RETURNING id"#,
            cid,
            branch_id
        )
        .fetch_one(&pool)
        .await
        .expect("loc");
        let sid: Uuid = sqlx::query_scalar!(
            r#"INSERT INTO subscriptions (subscription_code, customer_id, service_location_id, package_id, status)
               VALUES ($1, $2, $3, $4, 'active') RETURNING id"#,
            format!("NET-S{i}"),
            cid,
            lid,
            pkg_id
        )
        .fetch_one(&pool)
        .await
        .expect("sub");
        subs.push(sid);
    }

    // 1. NOC creates POP -> OLT -> ODC -> ODP
    let pop_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/network/pops")
                .header(header::AUTHORIZATION, &noc_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"branch_id":"{branch_id}","code":"POP-JKT-01","name":"POP Cyber","latitude":"-6.240000","longitude":"106.820000"}}"#
                )))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(pop_resp.status(), StatusCode::CREATED);
    let pop: serde_json::Value =
        serde_json::from_slice(&pop_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("pop json");
    let pop_id = pop["id"].as_str().expect("pop id");

    let odc_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/network/odcs")
                .header(header::AUTHORIZATION, &noc_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"pop_id":"{pop_id}","code":"ODC-01","name":"ODC Cyber","splitter_ratio":"1:4","port_capacity":4}}"#
                )))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(odc_resp.status(), StatusCode::CREATED);
    let odc: serde_json::Value =
        serde_json::from_slice(&odc_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("odc json");
    let odc_id = odc["id"].as_str().expect("odc id");

    let odp_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/network/odps")
                .header(header::AUTHORIZATION, &noc_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"odc_id":"{odc_id}","code":"ODP-01","name":"ODP Melati","splitter_ratio":"1:8","port_capacity":8}}"#
                )))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(odp_resp.status(), StatusCode::CREATED);
    let odp: serde_json::Value =
        serde_json::from_slice(&odp_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("odp json");
    let odp_id = odp["id"].as_str().expect("odp id");

    // Assign ODP port 1 to sub1 -> 201, duplicate port 1 to sub2 -> 409 Conflict
    let assign1 = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/network/odp-assignments")
                .header(header::AUTHORIZATION, &noc_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"subscription_id":"{}","odp_id":"{odp_id}","port_number":1}}"#,
                    subs[0]
                )))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(assign1.status(), StatusCode::CREATED);

    let assign2 = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/network/odp-assignments")
                .header(header::AUTHORIZATION, &noc_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"subscription_id":"{}","odp_id":"{odp_id}","port_number":1}}"#,
                    subs[1]
                )))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(assign2.status(), StatusCode::CONFLICT);

    // 2. IPAM prefix & overlapping static IPv4 -> 409 Conflict
    let pfx_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/ipam/prefixes")
                .header(header::AUTHORIZATION, &noc_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"branch_id":"{branch_id}","pop_id":"{pop_id}","name":"Static Pool","prefix":"103.10.20.0/24","purpose":"static_ipv4","pool_name":"POOL-JKT","gateway":"103.10.20.1"}}"#
                )))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(pfx_resp.status(), StatusCode::CREATED);
    let pfx: serde_json::Value =
        serde_json::from_slice(&pfx_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("pfx json");
    let pfx_id = pfx["id"].as_str().expect("pfx id");

    let alloc1 = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/ipam/allocations")
                .header(header::AUTHORIZATION, &noc_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"prefix_id":"{pfx_id}","subscription_id":"{}","allocated_cidr":"103.10.20.55/32","allocation_kind":"static_ipv4"}}"#,
                    subs[0]
                )))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(alloc1.status(), StatusCode::CREATED);

    let alloc2 = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/ipam/allocations")
                .header(header::AUTHORIZATION, &noc_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"prefix_id":"{pfx_id}","subscription_id":"{}","allocated_cidr":"103.10.20.55/32","allocation_kind":"static_ipv4"}}"#,
                    subs[1]
                )))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(alloc2.status(), StatusCode::CONFLICT);

    // 3. Auditor is strictly read-only: GET 200, POST 403
    let aud_get = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/v1/ipam/prefixes")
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
                .uri("/api/v1/network/pops")
                .header(header::AUTHORIZATION, &aud_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"branch_id":"{branch_id}","code":"POP-DENIED","name":"Denied"}}"#
                )))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(aud_post.status(), StatusCode::FORBIDDEN);
}

#[sqlx::test(migrations = "../../crates/db/migrations")]
async fn freeradius_http_sync_radacct_sessions_and_auditor_rbac(pool: PgPool) {
    use sqlx::postgres::PgPoolOptions;
    use telcore_core::hash_password;
    use telcore_db::oss::radius::{
        record_radacct_session, run_radius_migrations, verify_pppoe_auth_against_radius_db,
        RecordRadacctInput,
    };

    let base_url = std::env::var("DATABASE_URL")
        .unwrap_or_else(|_| "postgres://telcore:telcore@127.0.0.1:5432/telcore".to_string());
    let (prefix, _) = base_url.rsplit_once('/').expect("DATABASE_URL");
    let admin_pool = PgPoolOptions::new()
        .max_connections(2)
        .connect(&format!("{prefix}/postgres"))
        .await
        .expect("admin");
    let radius_db = format!("api_rad_{}", Uuid::new_v4().simple());
    sqlx::query(&format!("CREATE DATABASE {radius_db}"))
        .execute(&admin_pool)
        .await
        .expect("create radius db");
    let radius_pool = PgPoolOptions::new()
        .max_connections(5)
        .connect(&format!("{prefix}/{radius_db}"))
        .await
        .expect("connect radius db");
    run_radius_migrations(&radius_pool)
        .await
        .expect("radius migrations");

    let jwt = test_jwt_service();
    let state =
        AppState::with_default_limiter(Some(pool.clone()), None, test_metrics_handle(), Some(jwt))
            .with_radius_db(RadiusPools::from_single_pool(radius_pool.clone()));

    let noc_hash = hash_password(&SecretString::new("RadNoc!2026").expect("pw")).expect("hash");
    AuthRepo::create_user(
        &pool,
        CreateUserInput {
            username: "rad_noc".to_string(),
            email: "rad_noc@telcore.local".to_string(),
            password_hash: noc_hash,
            full_name: "RADIUS NOC".to_string(),
            role_slugs: vec!["noc_engineer".to_string()],
            branch_ids: vec![],
            all_branches: true,
        },
    )
    .await
    .expect("noc");

    let aud_hash = hash_password(&SecretString::new("RadAud!2026").expect("pw")).expect("hash");
    AuthRepo::create_user(
        &pool,
        CreateUserInput {
            username: "rad_auditor".to_string(),
            email: "rad_auditor@telcore.local".to_string(),
            password_hash: aud_hash,
            full_name: "RADIUS Auditor".to_string(),
            role_slugs: vec!["auditor".to_string()],
            branch_ids: vec![],
            all_branches: true,
        },
    )
    .await
    .expect("auditor");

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

    let noc_bearer = login("rad_noc", "RadNoc!2026").await;
    let aud_bearer = login("rad_auditor", "RadAud!2026").await;

    let branch_id: Uuid = sqlx::query_scalar!(
        "INSERT INTO branches (code, name) VALUES ('RAD-JKT', 'Jakarta') RETURNING id"
    )
    .fetch_one(&pool)
    .await
    .expect("branch");
    let pkg_id: Uuid = sqlx::query_scalar!(
        "INSERT INTO service_packages (code, name, download_mbps, upload_mbps, currency, otc_amount, mrc_amount, sla_tier, radius_profile)
         VALUES ('RAD-100', 'Fiber 100', 100, 50, 'IDR', 100000, 350000, 'gold', 'prof-100m') RETURNING id"
    )
    .fetch_one(&pool)
    .await
    .expect("pkg");
    let cust_id: Uuid = sqlx::query_scalar!(
        "INSERT INTO customers (customer_code, customer_type, full_name, phone, billing_address)
         VALUES ('RAD-C1', 'residential', 'AAA HTTP', '08129999000', 'Jakarta') RETURNING id"
    )
    .fetch_one(&pool)
    .await
    .expect("cust");
    let loc_id: Uuid = sqlx::query_scalar!(
        "INSERT INTO customer_service_locations (customer_id, branch_id, site_label, installation_address)
         VALUES ($1, $2, 'Home', 'Jakarta') RETURNING id",
        cust_id,
        branch_id
    )
    .fetch_one(&pool)
    .await
    .expect("loc");
    let sub_id: Uuid = sqlx::query_scalar!(
        "INSERT INTO subscriptions (subscription_code, customer_id, service_location_id, package_id, status)
         VALUES ('RAD-S1', $1, $2, $3, 'active') RETURNING id",
        cust_id,
        loc_id,
        pkg_id
    )
    .fetch_one(&pool)
    .await
    .expect("sub");

    // 1. NOC registers & syncs PPPoE account to isolated FreeRADIUS DB
    let create_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/radius/accounts")
                .header(header::AUTHORIZATION, &noc_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"subscription_id":"{sub_id}","username":"http.pppoe@telcore.id","access_method":"pppoe","password_plaintext":"HttpPpp0e!"}}"#
                )))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(create_resp.status(), StatusCode::CREATED);

    // Verify FreeRADIUS DB directly
    let auth =
        verify_pppoe_auth_against_radius_db(&radius_pool, "http.pppoe@telcore.id", "HttpPpp0e!")
            .await
            .expect("auth");
    assert!(auth.accepted);

    // Record active session in isolated radacct and read via HTTP API
    record_radacct_session(
        &radius_pool,
        RecordRadacctInput {
            acctsessionid: "http-sess-1".into(),
            acctuniqueid: "http-uniq-1".into(),
            username: "http.pppoe@telcore.id".into(),
            nasipaddress: "10.1.0.1".into(),
            nasportid: Some("vlan200".into()),
            acctsessiontime: 900,
            acctinputoctets: 1_000_000,
            acctoutputoctets: 4_000_000,
            framedipaddress: Some("100.64.0.10".into()),
            framedipv6prefix: None,
            callingstationid: None,
            is_stopped: false,
        },
    )
    .await
    .expect("radacct");

    // 2. Auditor can read sessions & usage (200 OK) but cannot mutate (403 Forbidden)
    let sess_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/v1/radius/sessions?username=http.pppoe@telcore.id")
                .header(header::AUTHORIZATION, &aud_bearer)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(sess_resp.status(), StatusCode::OK);
    let sessions: Vec<serde_json::Value> =
        serde_json::from_slice(&sess_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("sessions json");
    assert_eq!(sessions.len(), 1);

    let usage_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/v1/radius/usage/http.pppoe@telcore.id")
                .header(header::AUTHORIZATION, &aud_bearer)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(usage_resp.status(), StatusCode::OK);
    let usage: serde_json::Value = serde_json::from_slice(
        &usage_resp
            .into_body()
            .collect()
            .await
            .expect("b")
            .to_bytes(),
    )
    .expect("usage json");
    assert_eq!(usage["total_bytes"], 5_000_000);

    let aud_post = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/radius/accounts")
                .header(header::AUTHORIZATION, &aud_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"subscription_id":"{sub_id}","username":"denied","access_method":"pppoe"}}"#
                )))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(aud_post.status(), StatusCode::FORBIDDEN);

    radius_pool.close().await;
    let _ = sqlx::query(&format!("DROP DATABASE IF EXISTS {radius_db} WITH (FORCE)"))
        .execute(&admin_pool)
        .await;
    admin_pool.close().await;
}

#[sqlx::test(migrations = "../../crates/db/migrations")]
async fn provisioning_queue_http_manual_retry_and_auditor_rbac(pool: PgPool) {
    use telcore_core::hash_password;
    use telcore_db::oss::provisioning::{
        claim_due_provisioning_jobs, mark_provisioning_job_failure,
    };

    let jwt = test_jwt_service();
    let state =
        AppState::with_default_limiter(Some(pool.clone()), None, test_metrics_handle(), Some(jwt));

    let noc_hash = hash_password(&SecretString::new("ProvNoc!2026").expect("pw")).expect("hash");
    AuthRepo::create_user(
        &pool,
        CreateUserInput {
            username: "prov_noc".to_string(),
            email: "prov_noc@telcore.local".to_string(),
            password_hash: noc_hash,
            full_name: "Provisioning NOC".to_string(),
            role_slugs: vec!["noc_engineer".to_string()],
            branch_ids: vec![],
            all_branches: true,
        },
    )
    .await
    .expect("noc");

    let aud_hash = hash_password(&SecretString::new("ProvAud!2026").expect("pw")).expect("hash");
    AuthRepo::create_user(
        &pool,
        CreateUserInput {
            username: "prov_aud".to_string(),
            email: "prov_aud@telcore.local".to_string(),
            password_hash: aud_hash,
            full_name: "Provisioning Auditor".to_string(),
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

    let noc_bearer = login("prov_noc", "ProvNoc!2026").await;
    let aud_bearer = login("prov_aud", "ProvAud!2026").await;

    let bid: Uuid = sqlx::query_scalar!(
        "INSERT INTO branches (code, name) VALUES ('PRV-JKT', 'Jakarta') RETURNING id"
    )
    .fetch_one(&pool)
    .await
    .expect("branch");
    let pid: Uuid = sqlx::query_scalar!(
        "INSERT INTO service_packages (code, name, download_mbps, upload_mbps, currency, otc_amount, mrc_amount, sla_tier, radius_profile)
         VALUES ('PRV-100', 'F100', 100, 100, 'IDR', 0, 350000, 'gold', 'prof-100m') RETURNING id"
    )
    .fetch_one(&pool)
    .await
    .expect("pkg");
    let cid: Uuid = sqlx::query_scalar!(
        "INSERT INTO customers (customer_code, customer_type, full_name, phone, billing_address)
         VALUES ('PRV-C1', 'residential', 'Prov HTTP', '0812333444', 'Jakarta') RETURNING id"
    )
    .fetch_one(&pool)
    .await
    .expect("cust");
    let lid: Uuid = sqlx::query_scalar!(
        "INSERT INTO customer_service_locations (customer_id, branch_id, site_label, installation_address)
         VALUES ($1, $2, 'Home', 'Jakarta') RETURNING id",
        cid,
        bid
    )
    .fetch_one(&pool)
    .await
    .expect("loc");
    let sub_id: Uuid = sqlx::query_scalar!(
        "INSERT INTO subscriptions (subscription_code, customer_id, service_location_id, package_id, status)
         VALUES ('PRV-S1', $1, $2, $3, 'active') RETURNING id",
        cid,
        lid,
        pid
    )
    .fetch_one(&pool)
    .await
    .expect("sub");

    // 1. NOC enqueues a provisioning job
    let enq_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/network/provisioning-jobs")
                .header(header::AUTHORIZATION, &noc_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"idempotency_key":"http-prov-001","trace_id":"trace-http-001","subscription_id":"{sub_id}","event_type":"service.suspended","username":"prov@telcore.id","nas_ip":"10.250.0.10","strategy":"coa","payload":{{}},"max_attempts":1}}"#
                )))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(enq_resp.status(), StatusCode::CREATED);
    let job: serde_json::Value =
        serde_json::from_slice(&enq_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("job json");
    let job_id = Uuid::parse_str(job["id"].as_str().expect("id")).expect("uuid");

    // Simulate worker failure -> failed status with NAS response log
    let _ = claim_due_provisioning_jobs(&pool, Utc::now(), 5)
        .await
        .expect("claim");
    let _ = mark_provisioning_job_failure(
        &pool,
        job_id,
        Some("CoA-NAK"),
        Some("Session not found"),
        "NAS returned CoA-NAK",
        5,
        60,
    )
    .await
    .expect("fail");

    // 2. Auditor can view queue (200 OK) but cannot trigger manual retry (403 Forbidden)
    let aud_list = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/v1/network/provisioning-jobs")
                .header(header::AUTHORIZATION, &aud_bearer)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(aud_list.status(), StatusCode::OK);

    let aud_retry = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/network/provisioning-jobs/{job_id}/retry"))
                .header(header::AUTHORIZATION, &aud_bearer)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(aud_retry.status(), StatusCode::FORBIDDEN);

    // 3. NOC triggers manual retry -> 200 OK, status reset to queued
    let noc_retry = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/network/provisioning-jobs/{job_id}/retry"))
                .header(header::AUTHORIZATION, &noc_bearer)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(noc_retry.status(), StatusCode::OK);
    let retried: serde_json::Value =
        serde_json::from_slice(&noc_retry.into_body().collect().await.expect("b").to_bytes())
            .expect("retried json");
    assert_eq!(retried["status"], "queued");
}

#[sqlx::test(migrations = "../../crates/db/migrations")]
async fn olt_autoprovisioning_from_wo_and_one_click_diagnostics_http(pool: PgPool) {
    let bid_a = Uuid::new_v4();
    let bid_b = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO branches (id, code, name, is_active) VALUES ($1, 'OLA1', 'Cabang A', true), ($2, 'OLB1', 'Cabang B', true)",
    )
    .bind(bid_a)
    .bind(bid_b)
    .execute(&pool)
    .await
    .expect("branches");

    let pop_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO network_pops (id, branch_id, code, name) VALUES ($1, $2, 'POP-HW1', 'POP Huawei')",
    )
    .bind(pop_id)
    .bind(bid_a)
    .execute(&pool)
    .await
    .expect("pop");

    let olt_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO network_devices (id, pop_id, code, name, role, vendor, management_ip) VALUES ($1, $2, 'OLT-HW-01', 'Huawei MA5800', 'olt', 'Huawei', '10.88.1.10'::inet)",
    )
    .bind(olt_id)
    .bind(pop_id)
    .execute(&pool)
    .await
    .expect("olt");

    let cust_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO customers (id, customer_code, customer_type, full_name, nik, phone, email, billing_address) VALUES ($1, 'CUST-DIAG-1', 'residential', 'Rina Optical', '3201010101010099', '081200001111', 'rina@example.id', 'Jl. Sudirman 88')",
    )
    .bind(cust_id)
    .execute(&pool)
    .await
    .expect("cust");

    let loc_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO customer_service_locations (id, customer_id, branch_id, site_label, installation_address) VALUES ($1, $2, $3, 'Rumah', 'Jl. Sudirman 88')",
    )
    .bind(loc_id)
    .bind(cust_id)
    .bind(bid_a)
    .execute(&pool)
    .await
    .expect("loc");

    let pkg_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO service_packages (id, code, name, download_mbps, upload_mbps, currency, otc_amount, mrc_amount, sla_tier, radius_profile) VALUES ($1, 'PKG-200', 'Fiber 200Mbps', 200, 100, 'IDR', 200000.0000, 500000.0000, 'gold', 'prof-200m')",
    )
    .bind(pkg_id)
    .execute(&pool)
    .await
    .expect("pkg");

    let sub_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO subscriptions (id, subscription_code, customer_id, service_location_id, package_id, status, billing_cycle_type, billing_model) VALUES ($1, 'SUB-DIAG-1', $2, $3, $4, 'active', 'calendar_first', 'prepaid')",
    )
    .bind(sub_id)
    .bind(cust_id)
    .bind(loc_id)
    .bind(pkg_id)
    .execute(&pool)
    .await
    .expect("sub");

    sqlx::query(
        "INSERT INTO subscription_radius_accounts (subscription_id, username, access_method, sync_status) VALUES ($1, 'rina.pppoe@telcore.id', 'pppoe', 'synced')",
    )
    .bind(sub_id)
    .execute(&pool)
    .await
    .expect("radius acc");

    let pw_hash =
        telcore_core::hash_password(&SecretString::new("OltPass#2026".to_string()).unwrap())
            .expect("hash");

    let noc = AuthRepo::create_user(
        &pool,
        telcore_db::platform::auth::CreateUserInput {
            username: "noc_olt_http".into(),
            email: "noc_olt@telcore.local".into(),
            password_hash: pw_hash.clone(),
            full_name: "NOC OLT".into(),
            role_slugs: vec!["noc_engineer".into()],
            branch_ids: vec![],
            all_branches: true,
        },
    )
    .await
    .expect("noc");

    let cs = AuthRepo::create_user(
        &pool,
        telcore_db::platform::auth::CreateUserInput {
            username: "cs_diag_http".into(),
            email: "cs_diag@telcore.local".into(),
            password_hash: pw_hash.clone(),
            full_name: "CS Diag".into(),
            role_slugs: vec!["sales_cs".into()],
            branch_ids: vec![bid_a],
            all_branches: false,
        },
    )
    .await
    .expect("cs");

    let auditor_b = AuthRepo::create_user(
        &pool,
        telcore_db::platform::auth::CreateUserInput {
            username: "aud_olt_b".into(),
            email: "aud_olt_b@telcore.local".into(),
            password_hash: pw_hash,
            full_name: "Auditor B".into(),
            role_slugs: vec!["auditor".into()],
            branch_ids: vec![bid_b],
            all_branches: false,
        },
    )
    .await
    .expect("auditor");

    let jwt = JwtService::new(
        SecretString::new("super-long-test-jwt-secret-for-issue-24-olt-diag".to_string()).unwrap(),
        900,
    )
    .expect("jwt");
    let state =
        AppState::with_default_limiter(Some(pool.clone()), None, test_metrics_handle(), Some(jwt));

    async fn login_bearer(state: &AppState, username: &str) -> String {
        let resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/auth/login")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "identifier": username,
                            "password": "OltPass#2026"
                        })
                        .to_string(),
                    ))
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

    let noc_bearer = login_bearer(&state, &noc.username).await;
    let cs_bearer = login_bearer(&state, &cs.username).await;
    let aud_b_bearer = login_bearer(&state, &auditor_b.username).await;

    // 1. Auditor cannot run OLT auto-provisioning (403)
    let aud_prov = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/olt/unconfigured-onts/discover")
                .header(header::AUTHORIZATION, &aud_b_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "olt_device_id": olt_id,
                        "raw_olt_output": "F/S/P: 0/2/4  ONT-SN: HWTC11223344  Model: HG8245H5"
                    })
                    .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(aud_prov.status(), StatusCode::FORBIDDEN);

    // 2. NOC discovers unconfigured Huawei ONT
    let disc_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/olt/unconfigured-onts/discover")
                .header(header::AUTHORIZATION, &noc_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "olt_device_id": olt_id,
                        "raw_olt_output": "F/S/P: 0/2/4  ONT-SN: HWTC11223344  Model: HG8245H5"
                    })
                    .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(disc_resp.status(), StatusCode::OK);

    // 3. NOC executes multi-vendor OLT auto-provisioning with initial optical reading
    let prov_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/olt/auto-provision")
                .header(header::AUTHORIZATION, &noc_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "olt_device_id": olt_id,
                        "subscription_id": sub_id,
                        "pon_slot": 2,
                        "pon_port": 4,
                        "onu_id": 7,
                        "onu_serial": "HWTC11223344",
                        "vlan_id": 310,
                        "tcont_id": 1,
                        "gem_port_id": 1,
                        "line_profile": "LP-200M",
                        "service_profile": "SP-FTTH-GOLD",
                        "description": "Rina Optical",
                        "initial_optical_raw": "status=online rx_dbm=-20.15 tx_dbm=2.30 temp_c=40.2 volt_v=3.30"
                    })
                    .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(prov_resp.status(), StatusCode::CREATED);
    let prov_json: serde_json::Value =
        serde_json::from_slice(&prov_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("json");
    assert_eq!(prov_json["vendor"], "huawei");
    assert_eq!(prov_json["status"], "succeeded");

    // 4. Record traffic sample
    let traf_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!(
                    "/api/v1/subscriptions/{sub_id}/diagnostics/traffic"
                ))
                .header(header::AUTHORIZATION, &noc_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({ "rx_mbps": "85.50", "tx_mbps": "24.10" }).to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(traf_resp.status(), StatusCode::CREATED);

    // 5. CS in branch A opens One-Click Service Diagnostics panel -> 200 OK with optical + PPPoE + traffic
    let cs_diag = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/api/v1/subscriptions/{sub_id}/diagnostics"))
                .header(header::AUTHORIZATION, &cs_bearer)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(cs_diag.status(), StatusCode::OK);
    let diag_json: serde_json::Value =
        serde_json::from_slice(&cs_diag.into_body().collect().await.expect("b").to_bytes())
            .expect("diag");
    assert_eq!(diag_json["customer_name"], "Rina Optical");
    assert_eq!(diag_json["optical"]["health"], "optimal");
    assert_eq!(diag_json["optical"]["rx_power_dbm"], "-20.15");
    assert_eq!(
        diag_json["pppoe_session"]["username"],
        "rina.pppoe@telcore.id"
    );
    assert_eq!(
        diag_json["traffic_samples"].as_array().expect("arr").len(),
        1
    );
    assert_eq!(
        diag_json["recent_provisioning_logs"]
            .as_array()
            .expect("logs")
            .len(),
        1
    );

    // 6. Auditor scoped only to branch B gets 403 on branch A subscription diagnostics
    let aud_b_diag = build_router(state)
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/api/v1/subscriptions/{sub_id}/diagnostics"))
                .header(header::AUTHORIZATION, &aud_b_bearer)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(aud_b_diag.status(), StatusCode::FORBIDDEN);
}

#[sqlx::test(migrations = "../../crates/db/migrations")]
async fn monitoring_alert_bridge_impact_and_parent_child_nats_cascade_http(pool: PgPool) {
    let bid = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO branches (id, code, name, is_active) VALUES ($1, 'MONH', 'Cabang Mon HTTP', true)",
    )
    .bind(bid)
    .execute(&pool)
    .await
    .expect("branch");

    let pop_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO network_pops (id, branch_id, code, name) VALUES ($1, $2, 'POP-MONH', 'POP MonH')",
    )
    .bind(pop_id)
    .bind(bid)
    .execute(&pool)
    .await
    .expect("pop");

    let olt_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO network_devices (id, pop_id, code, name, role, vendor, management_ip) VALUES ($1, $2, 'OLT-MONH-01', 'Huawei MonH', 'olt', 'Huawei', '10.66.1.1'::inet)",
    )
    .bind(olt_id)
    .bind(pop_id)
    .execute(&pool)
    .await
    .expect("olt");

    let pon_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO olt_pon_ports (id, olt_device_id, slot_number, port_number, label) VALUES ($1, $2, 2, 5, 'GPON 2/5')",
    )
    .bind(pon_id)
    .bind(olt_id)
    .execute(&pool)
    .await
    .expect("pon");

    let odc_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO odc_cabinets (id, pop_id, olt_pon_port_id, code, name) VALUES ($1, $2, $3, 'ODC-MONH-1', 'ODC MonH')",
    )
    .bind(odc_id)
    .bind(pop_id)
    .bind(pon_id)
    .execute(&pool)
    .await
    .expect("odc");

    let odp_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO odp_boxes (id, odc_id, code, name, port_capacity) VALUES ($1, $2, 'ODP-MONH-1', 'ODP MonH', 8)",
    )
    .bind(odp_id)
    .bind(odc_id)
    .execute(&pool)
    .await
    .expect("odp");

    let pkg_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO service_packages (id, code, name, download_mbps, upload_mbps, currency, otc_amount, mrc_amount, sla_tier, radius_profile) VALUES ($1, 'PKG-MH', 'Fiber 100M', 100, 50, 'IDR', 100000, 300000, 'silver', 'prof-100')",
    )
    .bind(pkg_id)
    .execute(&pool)
    .await
    .expect("pkg");

    let mut child_ids = Vec::new();
    for idx in 1..=2i32 {
        let cid = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO customers (id, customer_code, customer_type, full_name, phone, billing_address) VALUES ($1, $2, 'residential', $3, '0812345000', 'Jl. Mon')",
        )
        .bind(cid)
        .bind(format!("CUST-MH-{idx}"))
        .bind(format!("User Mon {idx}"))
        .execute(&pool)
        .await
        .expect("cust");

        let lid = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO customer_service_locations (id, customer_id, branch_id, site_label, installation_address) VALUES ($1, $2, $3, 'Rumah', 'Jl. Mon')",
        )
        .bind(lid)
        .bind(cid)
        .bind(bid)
        .execute(&pool)
        .await
        .expect("loc");

        let sid = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO subscriptions (id, subscription_code, customer_id, service_location_id, package_id, status, billing_cycle_type, billing_model) VALUES ($1, $2, $3, $4, $5, 'active', 'calendar_first', 'prepaid')",
        )
        .bind(sid)
        .bind(format!("SUB-MH-{idx}"))
        .bind(cid)
        .bind(lid)
        .bind(pkg_id)
        .execute(&pool)
        .await
        .expect("sub");

        sqlx::query(
            "INSERT INTO subscription_odp_assignments (subscription_id, odp_id, port_number, onu_serial, status) VALUES ($1, $2, $3, $4, 'active')",
        )
        .bind(sid)
        .bind(odp_id)
        .bind(idx)
        .bind(format!("HWTCMH000{idx}"))
        .execute(&pool)
        .await
        .expect("odp assign");

        let child_tid: Uuid = sqlx::query_scalar(
            "INSERT INTO tickets (ticket_number, ticket_type, category, subject, description, status, impact, urgency, priority, branch_id, customer_id, subscription_id, calendar_mode, response_target_minutes, resolution_target_minutes) VALUES ($1, 'incident', 'no_internet', 'Mati Total', 'Modem LOS', 'new', 'medium', 'high', 'p2', $2, $3, $4, '24x7', 30, 480) RETURNING id",
        )
        .bind(format!("INC-MH-C{idx}"))
        .bind(bid)
        .bind(cid)
        .bind(sid)
        .fetch_one(&pool)
        .await
        .expect("child ticket");
        child_ids.push(child_tid);
    }

    let pw_hash =
        telcore_core::hash_password(&SecretString::new("MonPass#2026".to_string()).unwrap())
            .expect("hash");
    let noc = AuthRepo::create_user(
        &pool,
        telcore_db::platform::auth::CreateUserInput {
            username: "noc_mon_http".into(),
            email: "noc_mon@telcore.local".into(),
            password_hash: pw_hash.clone(),
            full_name: "NOC Mon".into(),
            role_slugs: vec!["noc_engineer".into()],
            branch_ids: vec![],
            all_branches: true,
        },
    )
    .await
    .expect("noc");

    let aud = AuthRepo::create_user(
        &pool,
        telcore_db::platform::auth::CreateUserInput {
            username: "aud_mon_http".into(),
            email: "aud_mon@telcore.local".into(),
            password_hash: pw_hash,
            full_name: "Auditor Mon".into(),
            role_slugs: vec!["auditor".into()],
            branch_ids: vec![],
            all_branches: true,
        },
    )
    .await
    .expect("aud");

    let jwt = JwtService::new(
        SecretString::new("super-long-test-jwt-secret-for-issue-25-monitoring".to_string())
            .unwrap(),
        900,
    )
    .expect("jwt");
    let state =
        AppState::with_default_limiter(Some(pool.clone()), None, test_metrics_handle(), Some(jwt));

    async fn login_mon(state: &AppState, username: &str) -> String {
        let resp = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/auth/login")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "identifier": username,
                            "password": "MonPass#2026"
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        let tok: TokenResponse =
            serde_json::from_slice(&resp.into_body().collect().await.expect("b").to_bytes())
                .expect("tok");
        format!("Bearer {}", tok.access_token)
    }

    let noc_bearer = login_mon(&state, &noc.username).await;
    let aud_bearer = login_mon(&state, &aud.username).await;

    // 1. Zabbix PON port alert webhook creates Parent Incident + 2 impacted customers
    let zbx_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/webhooks/monitoring/zabbix")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "event_id": "ZBX-HTTP-200",
                        "status": "PROBLEM",
                        "severity": "disaster",
                        "trigger_name": "OLT-MONH-01 GPON 2/5 LOS",
                        "olt_code": "OLT-MONH-01",
                        "pon_interface": "2/5",
                        "message": "PON port 2/5 optical signal lost"
                    })
                    .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(zbx_resp.status(), StatusCode::ACCEPTED);
    let zbx_json: serde_json::Value =
        serde_json::from_slice(&zbx_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("json");
    assert_eq!(zbx_json["impact"]["affected_count"], 2);
    let parent_id = zbx_json["alert"]["incident_ticket_id"]
        .as_str()
        .expect("parent id")
        .to_string();

    // 2. Prometheus Alertmanager webhook for ODP outage
    let prom_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/webhooks/monitoring/prometheus")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "version": "4",
                        "alerts": [{
                            "status": "firing",
                            "fingerprint": "prom-odp-mh-1",
                            "labels": {
                                "alertname": "OdpDown",
                                "severity": "critical",
                                "odp_code": "ODP-MONH-1"
                            },
                            "annotations": {
                                "summary": "ODP-MONH-1 Down"
                            }
                        }]
                    })
                    .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(prom_resp.status(), StatusCode::ACCEPTED);

    // 3. Auditor can read alerts (200) but cannot close parent incident (403)
    let aud_list = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/v1/monitoring/alerts")
                .header(header::AUTHORIZATION, &aud_bearer)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(aud_list.status(), StatusCode::OK);

    let aud_close = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!(
                    "/api/v1/ticketing/tickets/{parent_id}/close-parent"
                ))
                .header(header::AUTHORIZATION, &aud_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({ "resolution_note": "Blocked" }).to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(aud_close.status(), StatusCode::FORBIDDEN);

    // 4. NOC links child tickets and closes Parent Incident -> cascades children + dispatches to real NATS JetStream
    let link_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/ticketing/tickets/{parent_id}/children"))
                .header(header::AUTHORIZATION, &noc_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({ "child_ticket_ids": child_ids }).to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(link_resp.status(), StatusCode::OK);

    let close_resp = build_router(state)
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!(
                    "/api/v1/ticketing/tickets/{parent_id}/close-parent"
                ))
                .header(header::AUTHORIZATION, &noc_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "resolution_note": "Kabel distribusi PON 2/5 telah diperbaiki"
                    })
                    .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(close_resp.status(), StatusCode::OK);
    let close_json: serde_json::Value = serde_json::from_slice(
        &close_resp
            .into_body()
            .collect()
            .await
            .expect("b")
            .to_bytes(),
    )
    .expect("json");
    assert_eq!(close_json["notifications_queued"], 2);

    // 5. Dispatch outbox to real NATS JetStream and confirm publication
    let nats_url =
        std::env::var("NATS_URL").unwrap_or_else(|_| "nats://127.0.0.1:4222".to_string());
    let bus = JetStreamBus::connect(&nats_url).await.expect("nats");
    bus.ensure_stream("TELCORE_PLATFORM", vec!["telcore.platform.>".to_string()])
        .await
        .expect("stream");
    let dispatcher = outbox_dispatcher::OutboxDispatcher::new(
        pool.clone(),
        telcore_core::OutboxRetryPolicy::default(),
    );
    let report = dispatcher
        .dispatch_once(&bus, Utc::now(), 50)
        .await
        .expect("dispatch");
    assert!(report.published >= 1);
}
