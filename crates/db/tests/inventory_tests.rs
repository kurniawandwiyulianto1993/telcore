use rust_decimal::Decimal;
use sqlx::PgPool;
use std::str::FromStr;
use telcore_core::{CpeOwnership, CpeStatus, InventoryItemKind, WarehouseKind};
use telcore_db::inventory::*;
use telcore_db::test_fixtures::{seed_active_subscription_bundle, seed_warehouse};
use telcore_db::DbError;
use uuid::Uuid;

fn dec(s: &str) -> Decimal {
    Decimal::from_str(s).expect("valid decimal")
}

async fn seed_subscription(pool: &PgPool, suffix: &str) -> (Uuid, Uuid) {
    let bundle = seed_active_subscription_bundle(pool, &format!("INV-{suffix}")).await;
    (bundle.branch_id, bundle.subscription_id)
}

#[sqlx::test(migrations = "./migrations")]
async fn serialized_cpe_lifecycle_1_to_n_history_anti_duplicate_and_scrap_journal(pool: PgPool) {
    let (branch_id, sub_id) = seed_subscription(&pool, "CPE1").await;

    let wh_central = seed_warehouse(
        &pool,
        branch_id,
        "WH-PUSAT",
        "Gudang Pusat",
        WarehouseKind::Central,
    )
    .await;

    let wh_van = create_warehouse(
        &pool,
        CreateWarehouseInput {
            code: "VAN-TECH-01".into(),
            name: "Van Stock Teknisi 1".into(),
            warehouse_kind: WarehouseKind::VanStock,
            branch_id: Some(branch_id),
            technician_user_id: None,
        },
    )
    .await
    .expect("wh van");

    let ont_item = create_inventory_item(
        &pool,
        CreateInventoryItemInput {
            sku: "ONT-HG8245H5".into(),
            name: "Huawei ONT HG8245H5".into(),
            item_kind: InventoryItemKind::Serialized,
            category: "ONT".into(),
            uom: Some("unit".into()),
            standard_unit_cost: dec("350000"),
        },
    )
    .await
    .expect("ont item");

    // Register 2 CPE devices (1:N to same subscription)
    let d1 = register_serialized_device(
        &pool,
        RegisterSerializedDeviceInput {
            item_id: ont_item.id,
            warehouse_id: wh_central.id,
            serial_number: "hw-sn-0001".into(),
            mac_address: Some("aa-bb-cc-00-00-01".into()),
            ownership: Some(CpeOwnership::Loaned),
            unit_cost: None,
            notes: Some("Batch PO #1".into()),
            actor_id: None,
            trace_id: "tr-cpe-1".into(),
        },
    )
    .await
    .expect("reg d1");
    assert_eq!(d1.serial_number, "HW-SN-0001");
    assert_eq!(d1.mac_address.as_deref(), Some("AA:BB:CC:00:00:01"));

    // Duplicate SN rejected!
    let dup = register_serialized_device(
        &pool,
        RegisterSerializedDeviceInput {
            item_id: ont_item.id,
            warehouse_id: wh_central.id,
            serial_number: "HW-SN-0001".into(),
            mac_address: Some("aa-bb-cc-00-00-99".into()),
            ownership: Some(CpeOwnership::Loaned),
            unit_cost: None,
            notes: None,
            actor_id: None,
            trace_id: "tr-cpe-dup".into(),
        },
    )
    .await;
    assert!(matches!(dup, Err(DbError::Conflict(_))));

    let d2 = register_serialized_device(
        &pool,
        RegisterSerializedDeviceInput {
            item_id: ont_item.id,
            warehouse_id: wh_central.id,
            serial_number: "HW-SN-0002".into(),
            mac_address: Some("aa:bb:cc:00:00:02".into()),
            ownership: Some(CpeOwnership::Purchased),
            unit_cost: Some(dec("400000")),
            notes: None,
            actor_id: None,
            trace_id: "tr-cpe-2".into(),
        },
    )
    .await
    .expect("reg d2");

    // Full lifecycle for d1: InWarehouse -> Reserved -> WithTechnician -> Installed -> PulledReturned -> Rma -> Scrap
    let _ = transition_serialized_device(
        &pool,
        d1.id,
        TransitionSerializedDeviceInput {
            to_status: CpeStatus::Reserved,
            target_warehouse_id: None,
            technician_id: None,
            subscription_id: Some(sub_id),
            ownership: None,
            notes: Some("Reserved for WO".into()),
            actor_id: None,
            trace_id: "tr-1".into(),
        },
    )
    .await
    .unwrap();

    let _ = transition_serialized_device(
        &pool,
        d1.id,
        TransitionSerializedDeviceInput {
            to_status: CpeStatus::WithTechnician,
            target_warehouse_id: Some(wh_van.id),
            technician_id: None,
            subscription_id: Some(sub_id),
            ownership: None,
            notes: Some("Issued to Van Stock".into()),
            actor_id: None,
            trace_id: "tr-2".into(),
        },
    )
    .await
    .unwrap();

    let _ = transition_serialized_device(
        &pool,
        d1.id,
        TransitionSerializedDeviceInput {
            to_status: CpeStatus::Installed,
            target_warehouse_id: None,
            technician_id: None,
            subscription_id: Some(sub_id),
            ownership: None,
            notes: Some("Installed at customer".into()),
            actor_id: None,
            trace_id: "tr-3".into(),
        },
    )
    .await
    .unwrap();

    // Also install d2 on the SAME subscription (verifies 1:N service-to-CPE)
    let _ = transition_serialized_device(
        &pool,
        d2.id,
        TransitionSerializedDeviceInput {
            to_status: CpeStatus::WithTechnician,
            target_warehouse_id: Some(wh_van.id),
            technician_id: None,
            subscription_id: Some(sub_id),
            ownership: None,
            notes: None,
            actor_id: None,
            trace_id: "tr-d2-1".into(),
        },
    )
    .await
    .unwrap();
    let _ = transition_serialized_device(
        &pool,
        d2.id,
        TransitionSerializedDeviceInput {
            to_status: CpeStatus::Installed,
            target_warehouse_id: None,
            technician_id: None,
            subscription_id: Some(sub_id),
            ownership: None,
            notes: None,
            actor_id: None,
            trace_id: "tr-d2-2".into(),
        },
    )
    .await
    .unwrap();

    let bound = list_serialized_devices(&pool, Some("installed"), Some(sub_id), None)
        .await
        .unwrap();
    assert_eq!(bound.len(), 2);

    // Pull, RMA, and Scrap d1 (posts ACC-01 scrap journal)
    for (st, tr) in [
        (CpeStatus::PulledReturned, "tr-4"),
        (CpeStatus::Rma, "tr-5"),
        (CpeStatus::Scrap, "tr-6"),
    ] {
        let _ = transition_serialized_device(
            &pool,
            d1.id,
            TransitionSerializedDeviceInput {
                to_status: st,
                target_warehouse_id: None,
                technician_id: None,
                subscription_id: None,
                ownership: None,
                notes: None,
                actor_id: None,
                trace_id: tr.into(),
            },
        )
        .await
        .unwrap();
    }

    // 100% of moves recorded in immutable history (initial + 6 transitions = 7 rows)
    let history = list_serialized_device_history(&pool, d1.id).await.unwrap();
    assert_eq!(history.len(), 7);
    assert_eq!(history[0].to_status, "in_warehouse");
    assert_eq!(history[6].to_status, "scrap");

    // Append-only trigger rejects DELETE on history
    let del_err = sqlx::query!(
        "DELETE FROM serialized_device_history WHERE device_id = $1",
        d1.id
    )
    .execute(&pool)
    .await;
    assert!(del_err.is_err());

    // Verify scrap journal posted in ACC-01
    let scrap_journals: i64 = sqlx::query_scalar!(
        r#"SELECT COUNT(*)::bigint AS "count!" FROM journal_entries WHERE reference_type = 'inventory_scrap' AND reference_id = $1"#,
        d1.id
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(scrap_journals, 1);
}

#[sqlx::test(migrations = "./migrations")]
async fn consumables_multi_warehouse_transfer_consumption_and_acc01_journals(pool: PgPool) {
    let (branch_id, sub_id) = seed_subscription(&pool, "CONS1").await;

    let wh_central = create_warehouse(
        &pool,
        CreateWarehouseInput {
            code: "WH-C-01".into(),
            name: "Central Warehouse".into(),
            warehouse_kind: WarehouseKind::Central,
            branch_id: Some(branch_id),
            technician_user_id: None,
        },
    )
    .await
    .unwrap();

    let wh_van = create_warehouse(
        &pool,
        CreateWarehouseInput {
            code: "VAN-T-01".into(),
            name: "Tech Van 1".into(),
            warehouse_kind: WarehouseKind::VanStock,
            branch_id: Some(branch_id),
            technician_user_id: None,
        },
    )
    .await
    .unwrap();

    let dropcore = create_inventory_item(
        &pool,
        CreateInventoryItemInput {
            sku: "CBL-DROPCORE-1C".into(),
            name: "Dropcore Fiber 1-Core".into(),
            item_kind: InventoryItemKind::Consumable,
            category: "Cable".into(),
            uom: Some("meter".into()),
            standard_unit_cost: dec("2000"),
        },
    )
    .await
    .unwrap();

    // 1. Receive 1000m into Central -> Dr 1130 / Cr 2140 = 2,000,000
    let in_rec = receive_consumable_stock(
        &pool,
        ReceiveStockInput {
            warehouse_id: wh_central.id,
            item_id: dropcore.id,
            quantity: dec("1000"),
            unit_cost: None,
            notes: Some("1 drum dropcore".into()),
            actor_id: None,
            trace_id: "tr-in-1".into(),
        },
    )
    .await
    .unwrap();
    assert_eq!(in_rec.total_value, dec("2000000.0000"));
    assert!(in_rec.journal_entry_id.is_some());

    // 2. Transfer 200m to Van Stock
    let _ = transfer_consumable_stock(
        &pool,
        TransferStockInput {
            from_warehouse_id: wh_central.id,
            to_warehouse_id: wh_van.id,
            item_id: dropcore.id,
            quantity: dec("200"),
            notes: Some("Restock van".into()),
            actor_id: None,
            trace_id: "tr-xf-1".into(),
        },
    )
    .await
    .unwrap();

    // 3. Consume 75m from Van Stock for installation -> Dr 5110 / Cr 1130 = 150,000
    let cons_rec = consume_consumable_stock(
        &pool,
        ConsumeStockInput {
            warehouse_id: wh_van.id,
            item_id: dropcore.id,
            quantity: dec("75"),
            subscription_id: Some(sub_id),
            notes: Some("Tarikan dropcore 75m".into()),
            actor_id: None,
            trace_id: "tr-cons-1".into(),
        },
    )
    .await
    .unwrap();
    assert_eq!(cons_rec.total_value, dec("150000.0000"));
    let je_id = cons_rec.journal_entry_id.expect("ACC-01 journal linked");

    let je_debit: Decimal = sqlx::query_scalar!(
        "SELECT total_debit FROM journal_entries WHERE id = $1",
        je_id
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(je_debit, dec("150000.0000"));

    // Verify balances: Central = 800m, Van = 125m
    let balances = list_stock_balances(&pool, None).await.unwrap();
    let central_bal = balances
        .iter()
        .find(|b| b.warehouse_id == wh_central.id)
        .unwrap();
    let van_bal = balances
        .iter()
        .find(|b| b.warehouse_id == wh_van.id)
        .unwrap();
    assert_eq!(central_bal.quantity_on_hand, dec("800.0000"));
    assert_eq!(van_bal.quantity_on_hand, dec("125.0000"));
}
