use chrono::Utc;
use rust_decimal::Decimal;
use sqlx::PgPool;
use telcore_core::WorkOrderKind;
#[allow(unused_imports)]
use telcore_db::field_service::work_orders::*;
use uuid::Uuid;

use std::str::FromStr;
use telcore_core::{CpeOwnership, InventoryItemKind, WarehouseKind};
use telcore_db::inventory::{
    create_inventory_item, create_warehouse, list_serialized_device_history, list_stock_balances,
    receive_consumable_stock, register_serialized_device, CreateInventoryItemInput,
    CreateWarehouseInput, ReceiveStockInput, RegisterSerializedDeviceInput,
};
use telcore_db::platform::auth::{AuthRepo, CreateUserInput};

async fn seed_topology_and_subscription(
    pool: &PgPool,
    suffix: &str,
    sub_status: &str,
) -> (Uuid, Uuid, Uuid, Uuid) {
    let bid: Uuid = sqlx::query_scalar(
        "INSERT INTO branches (code, name) VALUES ($1, 'Cabang FS') RETURNING id",
    )
    .bind(format!("BR-FS-{suffix}"))
    .fetch_one(pool)
    .await
    .expect("branch");
    let pop_id: Uuid = sqlx::query_scalar(
        "INSERT INTO network_pops (branch_id, code, name) VALUES ($1, $2, 'POP FS') RETURNING id",
    )
    .bind(bid)
    .bind(format!("POP-FS-{suffix}"))
    .fetch_one(pool)
    .await
    .expect("pop");
    let odc_id: Uuid = sqlx::query_scalar("INSERT INTO odc_cabinets (pop_id, code, name, splitter_ratio) VALUES ($1, $2, 'ODC FS', '1:4') RETURNING id").bind(pop_id).bind(format!("ODC-FS-{suffix}"))
    .fetch_one(pool)
    .await
    .expect("odc");
    let odp_id: Uuid = sqlx::query_scalar(
        "INSERT INTO odp_boxes (odc_id, code, name, splitter_ratio, port_capacity, latitude, longitude)
         VALUES ($1, $2, 'ODP FS', '1:8', 8, 3.5952, 98.6722) RETURNING id",
    )
    .bind(odc_id)
    .bind(format!("ODP-FS-{suffix}"))
    .fetch_one(pool)
    .await
    .expect("odp");

    let cid: Uuid = sqlx::query_scalar(
        "INSERT INTO customers (customer_code, customer_type, full_name, phone, billing_address)
         VALUES ($1, 'residential', 'Pelanggan PSB', '0812777888', 'Medan') RETURNING id",
    )
    .bind(format!("CUST-FS-{suffix}"))
    .fetch_one(pool)
    .await
    .expect("cust");
    let loc_id: Uuid = sqlx::query_scalar(
        "INSERT INTO customer_service_locations (customer_id, branch_id, site_label, installation_address)
         VALUES ($1, $2, 'Rumah', 'Medan') RETURNING id",
    )
    .bind(cid)
    .bind(bid)
    .fetch_one(pool)
    .await
    .expect("loc");
    let pkg_id: Uuid = sqlx::query_scalar(
        "INSERT INTO service_packages (code, name, download_mbps, upload_mbps, currency, otc_amount, mrc_amount, sla_tier, radius_profile)
         VALUES ($1, 'Fiber 100', 100, 100, 'IDR', 150000, 350000, 'gold', 'prof-100m') RETURNING id",
    )
    .bind(format!("PKG-FS-{suffix}"))
    .fetch_one(pool)
    .await
    .expect("pkg");
    let sub_id: Uuid = sqlx::query_scalar(
        "INSERT INTO subscriptions (subscription_code, customer_id, service_location_id, package_id, status)
         VALUES ($1, $2, $3, $4, $5) RETURNING id",
    )
    .bind(format!("SUB-FS-{suffix}"))
    .bind(cid)
    .bind(loc_id)
    .bind(pkg_id)
    .bind(sub_status)
    .fetch_one(pool)
    .await
    .expect("sub");

    let tech = AuthRepo::create_user(
        pool,
        CreateUserInput {
            username: format!("tech_fs_{suffix}"),
            email: format!("tech_fs_{suffix}@telcore.local"),
            password_hash: "hash".into(),
            full_name: "Teknisi Lapangan".into(),
            role_slugs: vec!["field_technician".into()],
            branch_ids: vec![],
            all_branches: true,
        },
    )
    .await
    .expect("tech");

    (bid, odp_id, sub_id, tech.id)
}

#[sqlx::test(migrations = "./migrations")]
async fn psb_order_to_activate_acid_transaction_and_rollback_on_odp_conflict(pool: PgPool) {
    let (bid, odp_id, sub_id, tech_id) =
        seed_topology_and_subscription(&pool, "PSB1", "pending_install").await;

    let van = create_warehouse(
        &pool,
        CreateWarehouseInput {
            code: "VAN-FS-01".into(),
            name: "Van Teknisi PSB".into(),
            warehouse_kind: WarehouseKind::VanStock,
            branch_id: Some(bid),
            technician_user_id: Some(tech_id),
        },
    )
    .await
    .expect("van");

    let cable = create_inventory_item(
        &pool,
        CreateInventoryItemInput {
            sku: "DC-FS-1C".into(),
            name: "Dropcore 1 Core".into(),
            item_kind: InventoryItemKind::Consumable,
            category: "dropcore_cable".into(),
            uom: Some("meter".into()),
            standard_unit_cost: Decimal::from_str("2000.0000").unwrap(),
        },
    )
    .await
    .expect("cable");
    receive_consumable_stock(
        &pool,
        ReceiveStockInput {
            warehouse_id: van.id,
            item_id: cable.id,
            quantity: Decimal::from_str("200.0000").unwrap(),
            unit_cost: None,
            notes: None,
            actor_id: None,
            trace_id: "trace-van-recv".into(),
        },
    )
    .await
    .expect("recv");

    let ont_item = create_inventory_item(
        &pool,
        CreateInventoryItemInput {
            sku: "ONT-FS-01".into(),
            name: "ZTE F609".into(),
            item_kind: InventoryItemKind::Serialized,
            category: "ont".into(),
            uom: None,
            standard_unit_cost: Decimal::from_str("350000.0000").unwrap(),
        },
    )
    .await
    .expect("ont");
    register_serialized_device(
        &pool,
        RegisterSerializedDeviceInput {
            item_id: ont_item.id,
            warehouse_id: van.id,
            serial_number: "ZTEG-PSB-001".into(),
            mac_address: Some("aa:bb:cc:22:00:01".into()),
            ownership: Some(CpeOwnership::Loaned),
            unit_cost: None,
            notes: None,
            actor_id: None,
            trace_id: "trace-reg-psb".into(),
        },
    )
    .await
    .expect("reg ont");

    let wo = create_work_order(
        &pool,
        CreateWorkOrderInput {
            wo_kind: WorkOrderKind::PsbInstallation,
            branch_id: Some(bid),
            ticket_id: None,
            subscription_id: sub_id,
            assigned_technician_id: tech_id,
            team_id: None,
            scheduled_at: Utc::now(),
            notes: Some("PSB Baru".into()),
            created_by: None,
        },
    )
    .await
    .expect("wo");

    accept_work_order(&pool, wo.id, Some(tech_id))
        .await
        .expect("accept");
    checkin_work_order(
        &pool,
        wo.id,
        CheckinWorkOrderInput {
            latitude: 3.5952,
            longitude: 98.6722,
        },
    )
    .await
    .expect("checkin");

    // Attempt with invalid ODP port 99 (exceeds capacity 8) -> MUST ROLL BACK ENTIRE TX!
    let failed = complete_psb_work_order(
        &pool,
        wo.id,
        CompletePsbWorkOrderInput {
            cpe_serial_number: "ZTEG-PSB-001".into(),
            odp_id,
            odp_port_number: 99,
            optical_rx_dbm: Decimal::from_str("-18.20").unwrap(),
            materials: vec![MaterialUsageInput {
                warehouse_id: van.id,
                item_id: cable.id,
                quantity: Decimal::from_str("50.0000").unwrap(),
            }],
            installation_photo_keys: vec!["wo/psb1/ont.jpg".into()],
            baa_signer_name: "Budi".into(),
            baa_signature_data: "data:image/png;base64,AAA".into(),
            notes: None,
            actor_id: Some(tech_id),
            trace_id: "trace-psb-fail".into(),
        },
    )
    .await;
    assert!(failed.is_err());

    // Verify rollback left van stock intact at 200m!
    let bal_after_fail = list_stock_balances(&pool, Some(van.id)).await.expect("bal");
    let cable_bal = bal_after_fail
        .iter()
        .find(|b| b.item_id == cable.id)
        .expect("cable bal");
    assert_eq!(
        cable_bal.quantity_on_hand,
        Decimal::from_str("200.0000").unwrap()
    );

    // Now complete with valid ODP port 1 -> full ACID Order-to-Activate succeeds!
    let outcome = complete_psb_work_order(
        &pool,
        wo.id,
        CompletePsbWorkOrderInput {
            cpe_serial_number: "zteg-psb-001".into(),
            odp_id,
            odp_port_number: 1,
            optical_rx_dbm: Decimal::from_str("-18.20").unwrap(),
            materials: vec![MaterialUsageInput {
                warehouse_id: van.id,
                item_id: cable.id,
                quantity: Decimal::from_str("50.0000").unwrap(),
            }],
            installation_photo_keys: vec!["wo/psb1/ont.jpg".into()],
            baa_signer_name: "Budi".into(),
            baa_signature_data: "data:image/png;base64,AAA".into(),
            notes: Some("Instalasi sukses".into()),
            actor_id: Some(tech_id),
            trace_id: "trace-psb-ok".into(),
        },
    )
    .await
    .expect("psb ok");

    assert_eq!(outcome.work_order.status, "completed");
    assert_eq!(outcome.subscription_status, "active");
    assert_eq!(outcome.installed_serial_number, "ZTEG-PSB-001");
    assert_eq!(
        outcome.first_invoice_total,
        Decimal::from_str("500000.0000").unwrap()
    );

    // Verify van dropcore deducted to 150m
    let bal_after_ok = list_stock_balances(&pool, Some(van.id)).await.expect("bal");
    let cable_bal_ok = bal_after_ok
        .iter()
        .find(|b| b.item_id == cable.id)
        .expect("cable bal");
    assert_eq!(
        cable_bal_ok.quantity_on_hand,
        Decimal::from_str("150.0000").unwrap()
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn incident_ont_replacement_updates_binding_and_marks_old_ont_pulled_then_rma(pool: PgPool) {
    let (bid, odp_id, sub_id, tech_id) =
        seed_topology_and_subscription(&pool, "INC1", "pending_install").await;

    let van = create_warehouse(
        &pool,
        CreateWarehouseInput {
            code: "VAN-FS-02".into(),
            name: "Van Teknisi Gangguan".into(),
            warehouse_kind: WarehouseKind::VanStock,
            branch_id: Some(bid),
            technician_user_id: Some(tech_id),
        },
    )
    .await
    .expect("van");

    let ont_item = create_inventory_item(
        &pool,
        CreateInventoryItemInput {
            sku: "ONT-FS-02".into(),
            name: "ZTE F670L".into(),
            item_kind: InventoryItemKind::Serialized,
            category: "ont".into(),
            uom: None,
            standard_unit_cost: Decimal::from_str("400000.0000").unwrap(),
        },
    )
    .await
    .expect("ont");

    for sn in ["ZTEG-OLD-001", "ZTEG-NEW-002"] {
        register_serialized_device(
            &pool,
            RegisterSerializedDeviceInput {
                item_id: ont_item.id,
                warehouse_id: van.id,
                serial_number: sn.into(),
                mac_address: None,
                ownership: Some(CpeOwnership::Loaned),
                unit_cost: None,
                notes: None,
                actor_id: None,
                trace_id: format!("trace-reg-{sn}"),
            },
        )
        .await
        .expect("reg");
    }

    // First install ZTEG-OLD-001 via PSB WO
    let psb_wo = create_work_order(
        &pool,
        CreateWorkOrderInput {
            wo_kind: WorkOrderKind::PsbInstallation,
            branch_id: Some(bid),
            ticket_id: None,
            subscription_id: sub_id,
            assigned_technician_id: tech_id,
            team_id: None,
            scheduled_at: Utc::now(),
            notes: None,
            created_by: None,
        },
    )
    .await
    .expect("psb");
    accept_work_order(&pool, psb_wo.id, Some(tech_id))
        .await
        .expect("acc");
    checkin_work_order(
        &pool,
        psb_wo.id,
        CheckinWorkOrderInput {
            latitude: 3.5952,
            longitude: 98.6722,
        },
    )
    .await
    .expect("ci");
    complete_psb_work_order(
        &pool,
        psb_wo.id,
        CompletePsbWorkOrderInput {
            cpe_serial_number: "ZTEG-OLD-001".into(),
            odp_id,
            odp_port_number: 2,
            optical_rx_dbm: Decimal::from_str("-19.00").unwrap(),
            materials: vec![],
            installation_photo_keys: vec![],
            baa_signer_name: "Andi".into(),
            baa_signature_data: "sig".into(),
            notes: None,
            actor_id: Some(tech_id),
            trace_id: "trace-psb-old".into(),
        },
    )
    .await
    .expect("psb done");

    // Now create Incident Repair WO and replace faulty ONT
    let inc_wo = create_work_order(
        &pool,
        CreateWorkOrderInput {
            wo_kind: WorkOrderKind::IncidentRepair,
            branch_id: Some(bid),
            ticket_id: None,
            subscription_id: sub_id,
            assigned_technician_id: tech_id,
            team_id: None,
            scheduled_at: Utc::now(),
            notes: Some("ONT mati total kena petir".into()),
            created_by: None,
        },
    )
    .await
    .expect("inc wo");
    accept_work_order(&pool, inc_wo.id, Some(tech_id))
        .await
        .expect("acc");
    checkin_work_order(
        &pool,
        inc_wo.id,
        CheckinWorkOrderInput {
            latitude: 3.5952,
            longitude: 98.6722,
        },
    )
    .await
    .expect("ci");

    let repl = complete_incident_ont_replacement(
        &pool,
        inc_wo.id,
        CompleteIncidentReplacementInput {
            old_cpe_serial_number: "ZTEG-OLD-001".into(),
            new_cpe_serial_number: "ZTEG-NEW-002".into(),
            optical_rx_dbm: Decimal::from_str("-17.40").unwrap(),
            materials: vec![],
            installation_photo_keys: vec!["wo/inc1/new-ont.jpg".into()],
            notes: Some("ONT diganti baru, koneksi normal".into()),
            actor_id: Some(tech_id),
            trace_id: "trace-inc-repl".into(),
        },
    )
    .await
    .expect("replace");

    assert_eq!(repl.old_device_status, "rma");
    assert_eq!(repl.new_device_status, "installed");
    assert_eq!(repl.work_order.status, "completed");

    // Verify immutable history of old ONT contains pulled_returned -> rma
    let old_hist = list_serialized_device_history(&pool, repl.old_device_id)
        .await
        .expect("hist");
    let statuses: Vec<&str> = old_hist.iter().map(|h| h.to_status.as_str()).collect();
    assert!(statuses.contains(&"pulled_returned"));
    assert_eq!(statuses.last().copied(), Some("rma"));
}
