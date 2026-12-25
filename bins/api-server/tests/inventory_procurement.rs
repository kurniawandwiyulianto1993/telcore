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
use telcore_core::SecretString;
use telcore_db::platform::auth::AuthRepo;
use telcore_db::platform::auth::CreateUserInput;
use telcore_events::JetStreamBus;
use tower::ServiceExt;
use uuid::Uuid;

#[sqlx::test(migrations = "../../crates/db/migrations")]
async fn inventory_cpe_consumables_ledger_and_auditor_rbac(pool: PgPool) {
    use telcore_core::hash_password;

    let jwt = test_jwt_service();
    let state =
        AppState::with_default_limiter(Some(pool.clone()), None, test_metrics_handle(), Some(jwt));
    let wh_hash = hash_password(&SecretString::new("InvWh!2026").expect("pw")).expect("hash");
    let aud_hash = hash_password(&SecretString::new("InvAud!2026").expect("pw")).expect("hash");

    let tech_user = AuthRepo::create_user(
        &pool,
        CreateUserInput {
            username: "inv_wh_admin".to_string(),
            email: "inv_wh@telcore.local".to_string(),
            password_hash: wh_hash,
            full_name: "Warehouse Admin".to_string(),
            role_slugs: vec!["warehouse_procurement".to_string()],
            branch_ids: vec![],
            all_branches: true,
        },
    )
    .await
    .expect("wh user");
    let _aud_user = AuthRepo::create_user(
        &pool,
        CreateUserInput {
            username: "inv_auditor".to_string(),
            email: "inv_aud@telcore.local".to_string(),
            password_hash: aud_hash,
            full_name: "Inventory Auditor".to_string(),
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

    let wh_bearer = login("inv_wh_admin", "InvWh!2026").await;
    let aud_bearer = login("inv_auditor", "InvAud!2026").await;

    // Auditor can read warehouses (200) but CANNOT create warehouse (403)
    let aud_get = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/v1/inventory/warehouses")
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
                .uri("/api/v1/inventory/warehouses")
                .header(header::AUTHORIZATION, &aud_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"code":"WH-BLK","name":"Blocked","warehouse_kind":"central"}"#,
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(aud_post.status(), StatusCode::FORBIDDEN);

    // Warehouse admin creates central warehouse & technician van stock
    let wh_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/inventory/warehouses")
                .header(header::AUTHORIZATION, &wh_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"code":"WH-HQ-HTTP","name":"Gudang Pusat","warehouse_kind":"central"}"#,
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(wh_resp.status(), StatusCode::CREATED);
    let wh_json: serde_json::Value =
        serde_json::from_slice(&wh_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("json");
    let wh_id = wh_json["id"].as_str().expect("wh_id");

    let van_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/inventory/warehouses")
                .header(header::AUTHORIZATION, &wh_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"code":"VAN-HTTP-1","name":"Van Teknisi 1","warehouse_kind":"van_stock","technician_user_id":"{}"}}"#,
                    tech_user.id
                )))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(van_resp.status(), StatusCode::CREATED);
    let van_json: serde_json::Value =
        serde_json::from_slice(&van_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("json");
    let van_id = van_json["id"].as_str().expect("van_id");

    // Create consumable item & receive -> transfer -> consume
    let cable_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/inventory/items")
                .header(header::AUTHORIZATION, &wh_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"sku":"DC-HTTP-1C","name":"Dropcore 1 Core","item_kind":"consumable","category":"dropcore_cable","uom":"meter","standard_unit_cost":"2500.0000"}"#,
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(cable_resp.status(), StatusCode::CREATED);
    let cable_json: serde_json::Value = serde_json::from_slice(
        &cable_resp
            .into_body()
            .collect()
            .await
            .expect("b")
            .to_bytes(),
    )
    .expect("json");
    let cable_id = cable_json["id"].as_str().expect("cable_id");

    let recv_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/inventory/stock/receive")
                .header(header::AUTHORIZATION, &wh_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"warehouse_id":"{wh_id}","item_id":"{cable_id}","quantity":"300.0000"}}"#
                )))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(recv_resp.status(), StatusCode::CREATED);
    let recv_json: serde_json::Value =
        serde_json::from_slice(&recv_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("json");
    assert!(recv_json["journal_entry_id"].as_str().is_some());

    let xfer_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/inventory/stock/transfer")
                .header(header::AUTHORIZATION, &wh_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"from_warehouse_id":"{wh_id}","to_warehouse_id":"{van_id}","item_id":"{cable_id}","quantity":"100.0000"}}"#
                )))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(xfer_resp.status(), StatusCode::CREATED);

    let cons_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/inventory/stock/consume")
                .header(header::AUTHORIZATION, &wh_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"warehouse_id":"{van_id}","item_id":"{cable_id}","quantity":"40.0000"}}"#
                )))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(cons_resp.status(), StatusCode::CREATED);
    let cons_json: serde_json::Value =
        serde_json::from_slice(&cons_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("json");
    assert!(cons_json["journal_entry_id"].as_str().is_some());

    // Create serialized ONT item, register device, test duplicate SN conflict (409), transition & check history
    let ont_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/inventory/items")
                .header(header::AUTHORIZATION, &wh_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"sku":"ONT-HTTP-ZTE","name":"ZTE F609","item_kind":"serialized","category":"ont","standard_unit_cost":"350000.0000"}"#,
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(ont_resp.status(), StatusCode::CREATED);
    let ont_json: serde_json::Value =
        serde_json::from_slice(&ont_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("json");
    let ont_id = ont_json["id"].as_str().expect("ont_id");

    let dev_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/inventory/devices")
                .header(header::AUTHORIZATION, &wh_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"item_id":"{ont_id}","warehouse_id":"{wh_id}","serial_number":"zteg-http-001","mac_address":"aa-bb-cc-11-22-33","ownership":"loaned"}}"#
                )))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(dev_resp.status(), StatusCode::CREATED);
    let dev_json: serde_json::Value =
        serde_json::from_slice(&dev_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("json");
    assert_eq!(dev_json["serial_number"], "ZTEG-HTTP-001");
    assert_eq!(dev_json["mac_address"], "AA:BB:CC:11:22:33");
    let dev_id = dev_json["id"].as_str().expect("dev_id");

    let dup_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/inventory/devices")
                .header(header::AUTHORIZATION, &wh_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"item_id":"{ont_id}","warehouse_id":"{wh_id}","serial_number":"ZTEG-HTTP-001"}}"#
                )))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(dup_resp.status(), StatusCode::CONFLICT);

    let res_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/inventory/devices/{dev_id}/transition"))
                .header(header::AUTHORIZATION, &wh_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"to_status":"reserved"}"#))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(res_resp.status(), StatusCode::OK);

    let hist_resp = build_router(state)
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/api/v1/inventory/devices/{dev_id}/history"))
                .header(header::AUTHORIZATION, &aud_bearer)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(hist_resp.status(), StatusCode::OK);
    let hist_json: Vec<serde_json::Value> =
        serde_json::from_slice(&hist_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("json");
    assert_eq!(hist_json.len(), 2);
    assert_eq!(hist_json[0]["to_status"], "in_warehouse");
    assert_eq!(hist_json[1]["to_status"], "reserved");
}

#[sqlx::test(migrations = "../../crates/db/migrations")]
async fn procurement_pr_po_gr_dismantle_and_auditor_rbac(pool: PgPool) {
    use telcore_core::hash_password;

    let jwt = test_jwt_service();
    let state =
        AppState::with_default_limiter(Some(pool.clone()), None, test_metrics_handle(), Some(jwt));
    let wh_hash = hash_password(&SecretString::new("ProcWh!2026").expect("pw")).expect("hash");
    let aud_hash = hash_password(&SecretString::new("ProcAud!2026").expect("pw")).expect("hash");

    AuthRepo::create_user(
        &pool,
        CreateUserInput {
            username: "proc_wh".to_string(),
            email: "proc_wh@telcore.local".to_string(),
            password_hash: wh_hash,
            full_name: "Procurement Admin".to_string(),
            role_slugs: vec!["warehouse_procurement".to_string()],
            branch_ids: vec![],
            all_branches: true,
        },
    )
    .await
    .expect("wh user");
    AuthRepo::create_user(
        &pool,
        CreateUserInput {
            username: "proc_aud".to_string(),
            email: "proc_aud@telcore.local".to_string(),
            password_hash: aud_hash,
            full_name: "Procurement Auditor".to_string(),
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

    let wh_bearer = login("proc_wh", "ProcWh!2026").await;
    let aud_bearer = login("proc_aud", "ProcAud!2026").await;

    // Auditor can read PRs (200) and dismantle orders (200), but CANNOT create PR (403)
    let aud_get = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/v1/procurement/purchase-requests")
                .header(header::AUTHORIZATION, &aud_bearer)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(aud_get.status(), StatusCode::OK);

    let aud_dsm_get = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/v1/inventory/dismantle-orders")
                .header(header::AUTHORIZATION, &aud_bearer)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(aud_dsm_get.status(), StatusCode::OK);

    // Setup warehouse & serialized ONT item
    let wh_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/inventory/warehouses")
                .header(header::AUTHORIZATION, &wh_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"code":"WH-PR-HTTP","name":"Gudang PR","warehouse_kind":"central"}"#,
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(wh_resp.status(), StatusCode::CREATED);
    let wh_json: serde_json::Value =
        serde_json::from_slice(&wh_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("json");
    let wh_id = wh_json["id"].as_str().expect("wh_id");

    let item_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/inventory/items")
                .header(header::AUTHORIZATION, &wh_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"sku":"ONT-PR-HTTP","name":"ONT HTTP","item_kind":"serialized","category":"ont","standard_unit_cost":"380000.0000"}"#,
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(item_resp.status(), StatusCode::CREATED);
    let item_json: serde_json::Value =
        serde_json::from_slice(&item_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("json");
    let item_id = item_json["id"].as_str().expect("item_id");

    let aud_post = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/procurement/purchase-requests")
                .header(header::AUTHORIZATION, &aud_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"target_warehouse_id":"{wh_id}","item_id":"{item_id}","requested_qty":"2"}}"#
                )))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(aud_post.status(), StatusCode::FORBIDDEN);

    // PR -> Submit -> Approve -> PO -> Goods Receipt with bulk SN/MAC
    let pr_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/procurement/purchase-requests")
                .header(header::AUTHORIZATION, &wh_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"target_warehouse_id":"{wh_id}","item_id":"{item_id}","requested_qty":"2"}}"#
                )))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(pr_resp.status(), StatusCode::CREATED);
    let pr_json: serde_json::Value =
        serde_json::from_slice(&pr_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("json");
    let pr_id = pr_json["id"].as_str().expect("pr_id");

    for st in ["submitted", "approved"] {
        let tr = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!(
                        "/api/v1/procurement/purchase-requests/{pr_id}/transition"
                    ))
                    .header(header::AUTHORIZATION, &wh_bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(format!(r#"{{"to_status":"{st}"}}"#)))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(tr.status(), StatusCode::OK);
    }

    let po_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/procurement/purchase-orders")
                .header(header::AUTHORIZATION, &wh_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"purchase_request_id":"{pr_id}","vendor_name":"PT Vendor Fiber"}}"#
                )))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(po_resp.status(), StatusCode::CREATED);
    let po_json: serde_json::Value =
        serde_json::from_slice(&po_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("json");
    let po_id = po_json["id"].as_str().expect("po_id");

    let gr_resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/procurement/goods-receipts")
                .header(header::AUTHORIZATION, &wh_bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"purchase_order_id":"{po_id}","received_qty":"2","ownership":"loaned","serials":[{{"serial_number":"http-sn-01","mac_address":"aa-bb-cc-99-00-01"}},{{"serial_number":"http-sn-02","mac_address":"aa-bb-cc-99-00-02"}}]}}"#
                )))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(gr_resp.status(), StatusCode::CREATED);
    let gr_json: serde_json::Value =
        serde_json::from_slice(&gr_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("json");
    assert_eq!(gr_json["purchase_order_status"], "received");
    assert_eq!(gr_json["created_serial_numbers"][0], "HTTP-SN-01");
    assert_eq!(gr_json["created_serial_numbers"][1], "HTTP-SN-02");

    // Verify devices are queryable as in_warehouse
    let dev_resp = build_router(state)
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!(
                    "/api/v1/inventory/devices?status=in_warehouse&warehouse_id={wh_id}"
                ))
                .header(header::AUTHORIZATION, &aud_bearer)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(dev_resp.status(), StatusCode::OK);
    let devs: Vec<serde_json::Value> =
        serde_json::from_slice(&dev_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("json");
    assert_eq!(devs.len(), 2);
}

struct InventoryAdvFixture {
    app: axum::Router,
    wh_token: String,
    aud_token: String,
    wh_id: Uuid,
    item_id: Uuid,
    po_id: Uuid,
}

async fn setup_inventory_adv_fixture(pool: &PgPool) -> InventoryAdvFixture {
    let pool = pool.clone();
    use telcore_core::hash_password;

    let jwt = test_jwt_service();
    let state =
        AppState::with_default_limiter(Some(pool.clone()), None, test_metrics_handle(), Some(jwt));
    let app = build_router(state.clone());

    let wh_hash = hash_password(&SecretString::new("Secret123!").expect("pw")).expect("hash");
    let aud_hash = hash_password(&SecretString::new("Secret123!").expect("pw")).expect("hash");

    AuthRepo::create_user(
        &pool,
        CreateUserInput {
            username: "wh_adv_user".to_string(),
            email: "wh_adv@telcore.local".to_string(),
            password_hash: wh_hash,
            full_name: "Warehouse Procurement Adv".to_string(),
            all_branches: true,
            role_slugs: vec!["warehouse_procurement".to_string()],
            branch_ids: vec![],
        },
    )
    .await
    .expect("wh user");
    AuthRepo::create_user(
        &pool,
        CreateUserInput {
            username: "aud_adv_user".to_string(),
            email: "aud_adv@telcore.local".to_string(),
            password_hash: aud_hash,
            full_name: "Auditor Adv".to_string(),
            all_branches: true,
            role_slugs: vec!["auditor".to_string()],
            branch_ids: vec![],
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
            let body: serde_json::Value =
                serde_json::from_slice(&resp.into_body().collect().await.expect("b").to_bytes())
                    .expect("json");
            body["access_token"].as_str().expect("token").to_string()
        }
    };

    let wh_token = login("wh_adv_user", "Secret123!").await;
    let aud_token = login("aud_adv_user", "Secret123!").await;

    // Seed warehouse, item, PR -> PO -> GR via HTTP
    let wh_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/inventory/warehouses")
                .header("authorization", format!("Bearer {wh_token}"))
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "code": "WH-ADV-01",
                        "name": "Gudang Pusat Adv",
                        "warehouse_kind": "central"
                    })
                    .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(wh_resp.status(), StatusCode::CREATED);
    let wh_json: serde_json::Value =
        serde_json::from_slice(&wh_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("json");
    let wh_id = Uuid::parse_str(wh_json["id"].as_str().expect("id")).expect("uuid");

    let item_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/inventory/items")
                .header("authorization", format!("Bearer {wh_token}"))
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "sku": "ONT-ADV-ZTE",
                        "name": "ONT ZTE F670L",
                        "item_kind": "serialized",
                        "category": "ont",
                        "uom": "unit",
                        "standard_unit_cost": "350000"
                    })
                    .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(item_resp.status(), StatusCode::CREATED);
    let item_json: serde_json::Value =
        serde_json::from_slice(&item_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("json");
    let item_id = Uuid::parse_str(item_json["id"].as_str().expect("id")).expect("uuid");

    // Create PR -> approve -> PO -> GR (2 units)
    let pr_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/procurement/purchase-requests")
                .header("authorization", format!("Bearer {wh_token}"))
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "target_warehouse_id": wh_id,
                        "item_id": item_id,
                        "requested_qty": "2",
                        "estimated_unit_cost": "350000"
                    })
                    .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(pr_resp.status(), StatusCode::CREATED);
    let pr_json: serde_json::Value =
        serde_json::from_slice(&pr_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("json");
    let pr_id = Uuid::parse_str(pr_json["id"].as_str().expect("id")).expect("uuid");

    for st in ["submitted", "approved"] {
        let app_pr = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!(
                        "/api/v1/procurement/purchase-requests/{pr_id}/transition"
                    ))
                    .header("authorization", format!("Bearer {wh_token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({ "to_status": st }).to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(app_pr.status(), StatusCode::OK);
    }

    let po_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/procurement/purchase-orders")
                .header("authorization", format!("Bearer {wh_token}"))
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "purchase_request_id": pr_id,
                        "vendor_name": "PT Distribusi Fiber",
                        "unit_cost": "350000"
                    })
                    .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(po_resp.status(), StatusCode::CREATED);
    let po_json: serde_json::Value =
        serde_json::from_slice(&po_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("json");
    let po_id = Uuid::parse_str(po_json["id"].as_str().expect("id")).expect("uuid");

    let gr_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/procurement/goods-receipts")
                .header("authorization", format!("Bearer {wh_token}"))
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "purchase_order_id": po_id,
                        "received_qty": "2",
                        "serials": [
                            { "serial_number": "ZTE-HTTP-001", "mac_address": "AA:BB:CC:11:22:01" },
                            { "serial_number": "ZTE-HTTP-002", "mac_address": "AA:BB:CC:11:22:02" }
                        ]
                    })
                    .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(gr_resp.status(), StatusCode::CREATED);

    InventoryAdvFixture {
        app,
        wh_token,
        aud_token,
        wh_id,
        item_id,
        po_id,
    }
}

#[sqlx::test(migrations = "../../crates/db/migrations")]
async fn inventory_vendor_bill_rbac_forbids_auditor(pool: PgPool) {
    let fx = setup_inventory_adv_fixture(&pool).await;
    let app = fx.app;
    let aud_token = fx.aud_token;
    let po_id = fx.po_id;
    // 1. RBAC: auditor forbidden on POST vendor-bills
    let aud_forbid = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/procurement/vendor-bills")
                .header("authorization", format!("Bearer {aud_token}"))
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "bill_number": "BILL-AUD-01",
                        "purchase_order_id": po_id,
                        "billed_qty": "2",
                        "billed_unit_cost": "350000"
                    })
                    .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(aud_forbid.status(), StatusCode::FORBIDDEN);
}

#[sqlx::test(migrations = "../../crates/db/migrations")]
async fn inventory_3way_matching_flags_mismatch_and_approves_after_review(pool: PgPool) {
    let fx = setup_inventory_adv_fixture(&pool).await;
    let app = fx.app;
    let wh_token = fx.wh_token;
    let aud_token = fx.aud_token;
    let item_id = fx.item_id;
    let po_id = fx.po_id;
    // 2. 3-Way Matching: price mismatch -> needs_review, then review -> approved
    let bill_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/procurement/vendor-bills")
                .header("authorization", format!("Bearer {wh_token}"))
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "bill_number": "BILL-ADV-001",
                        "purchase_order_id": po_id,
                        "billed_qty": "2",
                        "billed_unit_cost": "390000",
                        "price_tolerance_percent": "2"
                    })
                    .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(bill_resp.status(), StatusCode::CREATED);
    let bill_json: serde_json::Value =
        serde_json::from_slice(&bill_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("json");
    assert_eq!(bill_json["match_status"], "needs_review");
    let bill_id = Uuid::parse_str(bill_json["id"].as_str().expect("id")).expect("uuid");

    let rev_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/procurement/vendor-bills/{bill_id}/review"))
                .header("authorization", format!("Bearer {wh_token}"))
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "approve": true,
                        "review_notes": "Disetujui Finance karena kurs"
                    })
                    .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(rev_resp.status(), StatusCode::OK);
    let rev_json: serde_json::Value =
        serde_json::from_slice(&rev_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("json");
    assert_eq!(rev_json["match_status"], "approved_for_payment");

    // Auditor CAN read vendor price history
    let hist_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!(
                    "/api/v1/procurement/vendor-price-history?item_id={item_id}"
                ))
                .header("authorization", format!("Bearer {aud_token}"))
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(hist_resp.status(), StatusCode::OK);
    let hist_json: serde_json::Value =
        serde_json::from_slice(&hist_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("json");
    assert_eq!(hist_json.as_array().expect("arr").len(), 1);
}

#[sqlx::test(migrations = "../../crates/db/migrations")]
async fn inventory_warranty_and_rma_lifecycle_http(pool: PgPool) {
    let fx = setup_inventory_adv_fixture(&pool).await;
    let app = fx.app;
    let wh_token = fx.wh_token;
    // 3. Warranty + RMA lifecycle
    let device_id: Uuid = sqlx::query_scalar!(
        "SELECT id FROM serialized_devices WHERE serial_number = 'ZTE-HTTP-001'"
    )
    .fetch_one(&pool)
    .await
    .expect("dev");

    let war_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/inventory/devices/{device_id}/warranty"))
                .header("authorization", format!("Bearer {wh_token}"))
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "warranty_start_date": "2026-01-01",
                        "warranty_end_date": "2028-12-31",
                        "manufacturer_name": "ZTE",
                        "distributor_name": "PT Distribusi Fiber"
                    })
                    .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(war_resp.status(), StatusCode::OK);

    let rma_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/inventory/rma")
                .header("authorization", format!("Bearer {wh_token}"))
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "serialized_device_id": device_id,
                        "fault_description": "PON LOS permanen"
                    })
                    .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(rma_resp.status(), StatusCode::CREATED);
    let rma_json: serde_json::Value =
        serde_json::from_slice(&rma_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("json");
    let rma_id = Uuid::parse_str(rma_json["id"].as_str().expect("id")).expect("uuid");

    for (st, rep_sn) in [
        ("shipped_to_distributor", None),
        ("replacement_received", Some("ZTE-HTTP-REPL-001")),
    ] {
        let tr = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/inventory/rma/{rma_id}/transition"))
                    .header("authorization", format!("Bearer {wh_token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "to_status": st,
                            "replacement_serial_number": rep_sn
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(tr.status(), StatusCode::OK);
    }
}

#[sqlx::test(migrations = "../../crates/db/migrations")]
async fn inventory_reorder_policy_alerts_and_outbox_dispatch_http(pool: PgPool) {
    let fx = setup_inventory_adv_fixture(&pool).await;
    let app = fx.app;
    let wh_token = fx.wh_token;
    let aud_token = fx.aud_token;
    let wh_id = fx.wh_id;
    let item_id = fx.item_id;
    // 4. Reorder Policy + Alert Evaluation + NATS JetStream Outbox Dispatch
    let pol_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/inventory/reorder-policies")
                .header("authorization", format!("Bearer {wh_token}"))
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "warehouse_id": wh_id,
                        "item_id": item_id,
                        "min_stock_qty": "5",
                        "reorder_qty": "20"
                    })
                    .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(pol_resp.status(), StatusCode::OK);

    let eval_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/inventory/reorder-alerts/evaluate")
                .header("authorization", format!("Bearer {wh_token}"))
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(eval_resp.status(), StatusCode::OK);
    let eval_json: serde_json::Value =
        serde_json::from_slice(&eval_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("json");
    assert_eq!(eval_json.as_array().expect("arr").len(), 1);

    let alerts_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/inventory/reorder-alerts?status=open")
                .header("authorization", format!("Bearer {aud_token}"))
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(alerts_resp.status(), StatusCode::OK);

    // Dispatch outbox to real NATS JetStream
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

#[sqlx::test(migrations = "../../crates/db/migrations")]
async fn inventory_barcode_stock_opname_creates_adjustment_journal(pool: PgPool) {
    let fx = setup_inventory_adv_fixture(&pool).await;
    let app = fx.app;
    let wh_token = fx.wh_token;
    let wh_id = fx.wh_id;
    let item_id = fx.item_id;
    // 5. Barcode Stock Opname with shortage -> balanced adjustment journal
    let op_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/inventory/stock-opname")
                .header("authorization", format!("Bearer {wh_token}"))
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "warehouse_id": wh_id,
                        "notes": "Opname bulanan gudang pusat",
                        "lines": [
                            {
                                "item_id": item_id,
                                "scanned_barcodes": ["ZTE-HTTP-002"],
                                "counted_qty": "1"
                            }
                        ]
                    })
                    .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(op_resp.status(), StatusCode::CREATED);
    let op_json: serde_json::Value =
        serde_json::from_slice(&op_resp.into_body().collect().await.expect("b").to_bytes())
            .expect("json");
    assert!(op_json["journal_entry_id"].is_string());
}
