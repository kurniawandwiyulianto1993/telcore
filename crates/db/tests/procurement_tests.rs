use chrono::Utc;
use rust_decimal::Decimal;
use sqlx::PgPool;
use telcore_core::{CpeOwnership, DismantleStatus, InventoryItemKind, PrStatus};
use telcore_db::inventory::procurement::*;
use telcore_db::DbError;
use uuid::Uuid;

use std::str::FromStr;
use telcore_core::{CpeStatus, SubscriptionStatus, WarehouseKind};
use telcore_db::billing::catalog::{CatalogRepo, TransitionSubscriptionInput};
use telcore_db::inventory::{
    create_inventory_item, create_warehouse, list_serialized_device_history,
    list_serialized_devices, list_stock_balances, register_serialized_device,
    transition_serialized_device, CreateInventoryItemInput, CreateWarehouseInput,
    RegisterSerializedDeviceInput, TransitionSerializedDeviceInput,
};

#[sqlx::test(migrations = "./migrations")]
async fn procurement_pr_approval_po_and_goods_receipt_creates_in_warehouse_cpes_and_stock(
    pool: PgPool,
) {
    let wh = create_warehouse(
        &pool,
        CreateWarehouseInput {
            code: "WH-PROC-01".into(),
            name: "Gudang Pusat Pengadaan".into(),
            warehouse_kind: WarehouseKind::Central,
            branch_id: None,
            technician_user_id: None,
        },
    )
    .await
    .expect("wh");

    let ont_item = create_inventory_item(
        &pool,
        CreateInventoryItemInput {
            sku: "ONT-PROC-F670".into(),
            name: "ZTE F670L Dual Band".into(),
            item_kind: InventoryItemKind::Serialized,
            category: "ont".into(),
            uom: None,
            standard_unit_cost: Decimal::from_str("420000.0000").unwrap(),
        },
    )
    .await
    .expect("ont item");

    // 1. Create PR -> Submit -> Approve
    let pr = create_purchase_request(
        &pool,
        CreatePurchaseRequestInput {
            branch_id: None,
            target_warehouse_id: wh.id,
            item_id: ont_item.id,
            requested_qty: Decimal::from_str("3").unwrap(),
            estimated_unit_cost: None,
            notes: Some("Restock ONT Q4".into()),
            requested_by: None,
        },
    )
    .await
    .expect("pr");
    assert_eq!(pr.status, "draft");

    let pr_sub = transition_purchase_request(
        &pool,
        pr.id,
        TransitionPurchaseRequestInput {
            to_status: PrStatus::Submitted,
            actor_id: None,
            rejection_reason: None,
        },
    )
    .await
    .expect("submit");
    assert_eq!(pr_sub.status, "submitted");

    let pr_app = transition_purchase_request(
        &pool,
        pr.id,
        TransitionPurchaseRequestInput {
            to_status: PrStatus::Approved,
            actor_id: None,
            rejection_reason: None,
        },
    )
    .await
    .expect("approve");
    assert_eq!(pr_app.status, "approved");

    // 2. Convert PR to PO
    let po = create_purchase_order_from_pr(
        &pool,
        CreatePurchaseOrderInput {
            purchase_request_id: pr.id,
            vendor_name: "PT Distribusi Fiber Nusantara".into(),
            unit_cost: Some(Decimal::from_str("400000.0000").unwrap()),
            notes: Some("PO Batch 1".into()),
            issued_by: None,
        },
    )
    .await
    .expect("po");
    assert_eq!(po.status, "issued");

    // 3. Partial Goods Receipt (2 of 3 units) with bulk SN/MAC
    let gr1 = record_goods_receipt(
        &pool,
        RecordGoodsReceiptInput {
            purchase_order_id: po.id,
            received_qty: Decimal::from_str("2").unwrap(),
            ownership: Some(CpeOwnership::Loaned),
            serials: vec![
                GoodsReceiptSerialInput {
                    serial_number: "zteg-po-001".into(),
                    mac_address: Some("aa-bb-cc-10-00-01".into()),
                },
                GoodsReceiptSerialInput {
                    serial_number: "zteg-po-002".into(),
                    mac_address: Some("aa:bb:cc:10:00:02".into()),
                },
            ],
            notes: Some("Pengiriman tahap 1".into()),
            received_by: None,
            trace_id: "trace-gr-1".into(),
        },
    )
    .await
    .expect("gr1");
    assert_eq!(gr1.purchase_order_status, "partially_received");
    assert_eq!(
        gr1.created_serial_numbers,
        vec!["ZTEG-PO-001", "ZTEG-PO-002"]
    );
    assert!(gr1.receipt.journal_entry_id.is_some());

    // 4. Duplicate SN in next GR rejected with Conflict
    let dup_gr = record_goods_receipt(
        &pool,
        RecordGoodsReceiptInput {
            purchase_order_id: po.id,
            received_qty: Decimal::from_str("1").unwrap(),
            ownership: None,
            serials: vec![GoodsReceiptSerialInput {
                serial_number: "ZTEG-PO-001".into(),
                mac_address: None,
            }],
            notes: None,
            received_by: None,
            trace_id: "trace-gr-dup".into(),
        },
    )
    .await;
    assert!(matches!(dup_gr, Err(DbError::Conflict(_))));

    // 5. Final Goods Receipt (remaining 1 unit) -> PO becomes `received`
    let gr2 = record_goods_receipt(
        &pool,
        RecordGoodsReceiptInput {
            purchase_order_id: po.id,
            received_qty: Decimal::from_str("1").unwrap(),
            ownership: Some(CpeOwnership::Rented),
            serials: vec![GoodsReceiptSerialInput {
                serial_number: "zteg-po-003".into(),
                mac_address: Some("aabbcc100003".into()),
            }],
            notes: Some("Pengiriman tahap 2".into()),
            received_by: None,
            trace_id: "trace-gr-2".into(),
        },
    )
    .await
    .expect("gr2");
    assert_eq!(gr2.purchase_order_status, "received");

    // Verify all 3 CPEs exist in `in_warehouse` status and warehouse balance == 3
    let devices = list_serialized_devices(&pool, Some("in_warehouse"), None, Some(wh.id))
        .await
        .expect("devices");
    assert_eq!(devices.len(), 3);

    let balances = list_stock_balances(&pool, Some(wh.id))
        .await
        .expect("balances");
    assert_eq!(balances.len(), 1);
    assert_eq!(
        balances[0].quantity_on_hand,
        Decimal::from_str("3.0000").unwrap()
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn terminating_subscription_auto_creates_dismantle_orders_for_company_cpes_and_tracks_return_or_penalty(
    pool: PgPool,
) {
    let bid: Uuid = sqlx::query_scalar(
        "INSERT INTO branches (code, name) VALUES ('BR-DSM', 'Cabang Dismantle') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .expect("branch");
    let cid: Uuid = sqlx::query_scalar(
        "INSERT INTO customers (customer_code, customer_type, full_name, phone, billing_address)
         VALUES ('CUST-DSM-1', 'residential', 'Pelanggan Terminasi', '081299990000', 'Jl. Merdeka 10') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .expect("cust");
    let loc_id: Uuid = sqlx::query_scalar(
        "INSERT INTO customer_service_locations (customer_id, branch_id, site_label, installation_address)
         VALUES ($1, $2, 'Rumah', 'Jl. Merdeka 10') RETURNING id",
    )
    .bind(cid)
    .bind(bid)
    .fetch_one(&pool)
    .await
    .expect("loc");
    let pkg_id: Uuid = sqlx::query_scalar(
        "INSERT INTO service_packages (code, name, download_mbps, upload_mbps, currency, otc_amount, mrc_amount, sla_tier, radius_profile)
         VALUES ('PKG-DSM-50', 'Fiber 50', 50, 50, 'IDR', 0, 300000, 'silver', 'prof-50') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .expect("pkg");
    let sub_id: Uuid = sqlx::query_scalar(
        "INSERT INTO subscriptions (subscription_code, customer_id, service_location_id, package_id, status)
         VALUES ('SUB-DSM-1', $1, $2, $3, 'active') RETURNING id",
    )
    .bind(cid)
    .bind(loc_id)
    .bind(pkg_id)
    .fetch_one(&pool)
    .await
    .expect("sub");

    let wh = create_warehouse(
        &pool,
        CreateWarehouseInput {
            code: "WH-DSM-01".into(),
            name: "Gudang Cabang Dismantle".into(),
            warehouse_kind: WarehouseKind::BranchPop,
            branch_id: Some(bid),
            technician_user_id: None,
        },
    )
    .await
    .expect("wh");

    let ont_item = create_inventory_item(
        &pool,
        CreateInventoryItemInput {
            sku: "ONT-DSM-01".into(),
            name: "ONT Company Owned".into(),
            item_kind: InventoryItemKind::Serialized,
            category: "ont".into(),
            uom: None,
            standard_unit_cost: Decimal::from_str("350000.0000").unwrap(),
        },
    )
    .await
    .expect("ont item");

    // Register & install 3 devices on the same subscription: loaned, rented, purchased
    let mut dev_ids = Vec::new();
    for (sn, own) in [
        ("DSM-LOANED-1", CpeOwnership::Loaned),
        ("DSM-RENTED-2", CpeOwnership::Rented),
        ("DSM-PURCHASED-3", CpeOwnership::Purchased),
    ] {
        let d = register_serialized_device(
            &pool,
            RegisterSerializedDeviceInput {
                item_id: ont_item.id,
                warehouse_id: wh.id,
                serial_number: sn.into(),
                mac_address: None,
                ownership: Some(own),
                unit_cost: None,
                notes: None,
                actor_id: None,
                trace_id: format!("trace-reg-{sn}"),
            },
        )
        .await
        .expect("reg");

        for (to_st, sub_opt) in [
            (CpeStatus::WithTechnician, None),
            (CpeStatus::Installed, Some(sub_id)),
        ] {
            transition_serialized_device(
                &pool,
                d.id,
                TransitionSerializedDeviceInput {
                    to_status: to_st,
                    target_warehouse_id: None,
                    technician_id: None,
                    subscription_id: sub_opt,
                    ownership: None,
                    notes: None,
                    actor_id: None,
                    trace_id: format!("trace-tr-{sn}"),
                },
            )
            .await
            .expect("transition");
        }
        dev_ids.push(d.id);
    }

    // Terminate subscription via CatalogRepo::transition_subscription_in_tx
    let mut tx = pool.begin().await.expect("tx");
    CatalogRepo::transition_subscription_in_tx(
        &mut tx,
        TransitionSubscriptionInput {
            subscription_id: sub_id,
            target_status: SubscriptionStatus::Terminated,
            effective_date: Utc::now(),
            reason: Some("Customer requested churn".into()),
            changed_by: None,
            request_id: "trace-term-dsm".into(),
        },
    )
    .await
    .expect("terminate")
    .expect("exists");
    tx.commit().await.expect("commit");

    // Verify 2 dismantle orders created (loaned & rented), NOT for purchased!
    let orders = list_dismantle_orders(&pool, Some(sub_id), None)
        .await
        .expect("orders");
    assert_eq!(orders.len(), 2);
    let order_loaned = orders
        .iter()
        .find(|o| o.serialized_device_id == dev_ids[0])
        .expect("loaned order");
    let order_rented = orders
        .iter()
        .find(|o| o.serialized_device_id == dev_ids[1])
        .expect("rented order");
    assert!(orders.iter().all(|o| o.serialized_device_id != dev_ids[2]));

    // Flow A: Return loaned ONT to warehouse
    transition_dismantle_order(
        &pool,
        order_loaned.id,
        TransitionDismantleOrderInput {
            to_status: DismantleStatus::Assigned,
            assigned_technician_id: None,
            return_warehouse_id: None,
            replacement_penalty_amount: None,
            notes: Some("Assigned to field tech".into()),
            actor_id: None,
            trace_id: "trace-dsm-assign".into(),
        },
    )
    .await
    .expect("assign");
    transition_dismantle_order(
        &pool,
        order_loaned.id,
        TransitionDismantleOrderInput {
            to_status: DismantleStatus::PulledInTransit,
            assigned_technician_id: None,
            return_warehouse_id: None,
            replacement_penalty_amount: None,
            notes: None,
            actor_id: None,
            trace_id: "trace-dsm-pull".into(),
        },
    )
    .await
    .expect("pull");
    let returned = transition_dismantle_order(
        &pool,
        order_loaned.id,
        TransitionDismantleOrderInput {
            to_status: DismantleStatus::ReturnedToWarehouse,
            assigned_technician_id: None,
            return_warehouse_id: Some(wh.id),
            replacement_penalty_amount: None,
            notes: Some("ONT diterima utuh di gudang".into()),
            actor_id: None,
            trace_id: "trace-dsm-ret".into(),
        },
    )
    .await
    .expect("return");
    assert_eq!(returned.status, "returned_to_warehouse");

    let hist = list_serialized_device_history(&pool, dev_ids[0])
        .await
        .expect("hist");
    assert_eq!(hist.last().unwrap().to_status, "in_warehouse");

    // Flow B: Unreturned rented CPE -> bill replacement penalty (ACC-01 DR 1120 / CR 4210)
    let penalized = transition_dismantle_order(
        &pool,
        order_rented.id,
        TransitionDismantleOrderInput {
            to_status: DismantleStatus::PenaltyBilled,
            assigned_technician_id: None,
            return_warehouse_id: None,
            replacement_penalty_amount: Some(Decimal::from_str("450000.0000").unwrap()),
            notes: Some("Perangkat hilang, diterbitkan denda penggantian".into()),
            actor_id: None,
            trace_id: "trace-dsm-pen".into(),
        },
    )
    .await
    .expect("penalty");
    assert_eq!(penalized.status, "penalty_billed");
    assert!(penalized.penalty_journal_entry_id.is_some());
}
