use chrono::NaiveDate;
use rust_decimal::Decimal;
use sqlx::PgPool;
use telcore_core::WarrantyStatus;
use telcore_db::inventory::advanced::*;
use uuid::Uuid;

#[sqlx::test(migrations = "./migrations")]
async fn three_way_matching_warranty_rma_reorder_alerts_and_stock_opname_e2e(pool: PgPool) {
    let wh_id: Uuid = sqlx::query_scalar(
        "INSERT INTO inventory_warehouses (code, name, warehouse_kind) VALUES ('WH-CTR', 'Gudang Pusat', 'central') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .expect("wh");

    let item_id: Uuid = sqlx::query_scalar(
        r#"
        INSERT INTO inventory_items (sku, name, item_kind, category, uom, standard_unit_cost)
        VALUES ('ONT-ZTE-F670L', 'ONT ZTE F670L Dual Band', 'serialized', 'ont', 'unit', 250000.0000)
        RETURNING id
        "#,
    )
    .fetch_one(&pool)
    .await
    .expect("item");

    // 1. Seed PR -> PO (10 units @ 250k) -> GR (8 units received)
    let pr_id: Uuid = sqlx::query_scalar(
        r#"
        INSERT INTO purchase_requests (pr_number, target_warehouse_id, item_id, requested_qty, estimated_unit_cost, status)
        VALUES ('PR-27-001', $1, $2, 10, 250000, 'converted_to_po')
        RETURNING id
        "#,
    )
    .bind(wh_id)
    .bind(item_id)
    .fetch_one(&pool)
    .await
    .expect("pr");

    let po_id: Uuid = sqlx::query_scalar(
        r#"
        INSERT INTO purchase_orders (po_number, purchase_request_id, vendor_name, target_warehouse_id, item_id, ordered_qty, received_qty, unit_cost, status)
        VALUES ('PO-27-001', $1, 'PT Distributor Fiber', $2, $3, 10, 8, 250000, 'partially_received')
        RETURNING id
        "#,
    )
    .bind(pr_id)
    .bind(wh_id)
    .bind(item_id)
    .fetch_one(&pool)
    .await
    .expect("po");

    sqlx::query(
        r#"
        INSERT INTO goods_receipts (gr_number, purchase_order_id, warehouse_id, item_id, received_qty, unit_cost, total_value, trace_id)
        VALUES ('GR-27-001', $1, $2, $3, 8, 250000, 2000000, 'trace-gr-27')
        "#,
    )
    .bind(po_id)
    .bind(wh_id)
    .bind(item_id)
    .execute(&pool)
    .await
    .expect("gr");

    // Vendor bills for 10 units @ 270k (both qty & price discrepancy vs GR=8 & PO=250k)
    let bill = submit_vendor_bill_and_three_way_match(
        &pool,
        SubmitVendorBillInput {
            bill_number: "VB-27-001".to_string(),
            purchase_order_id: po_id,
            billed_qty: Decimal::new(10, 0),
            billed_unit_cost: Decimal::new(270000, 0),
            price_tolerance_percent: Some(Decimal::ZERO),
            submitted_by: None,
        },
    )
    .await
    .expect("submit vendor bill");
    assert_eq!(bill.match_status, "needs_review");
    assert_eq!(bill.qty_variance, Decimal::new(2, 0));
    assert_eq!(bill.unit_price_variance, Decimal::new(20000, 0));
    assert!(bill.discrepancy_reasons.len() >= 2);

    let reviewed = review_vendor_bill(
        &pool,
        bill.id,
        true,
        None,
        Some("Approved after vendor credit"),
    )
    .await
    .expect("review");
    assert_eq!(reviewed.match_status, "approved_for_payment");

    let history = list_vendor_price_history(&pool, Some(item_id), None)
        .await
        .expect("history");
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].vendor_name, "PT Distributor Fiber");

    // 2. Warranty + RMA lifecycle to ReplacementReceived
    let dev_id: Uuid = sqlx::query_scalar(
        r#"
        INSERT INTO serialized_devices (item_id, serial_number, status, current_warehouse_id)
        VALUES ($1, 'ZTEGC0011223', 'in_warehouse', $2)
        RETURNING id
        "#,
    )
    .bind(item_id)
    .bind(wh_id)
    .fetch_one(&pool)
    .await
    .expect("dev");

    let warranty = register_device_warranty(
        &pool,
        dev_id,
        RegisterWarrantyInput {
            warranty_start_date: NaiveDate::from_ymd_opt(2026, 1, 1).unwrap(),
            warranty_end_date: NaiveDate::from_ymd_opt(2027, 12, 31).unwrap(),
            manufacturer_name: "ZTE".to_string(),
            distributor_name: "PT Distributor Fiber".to_string(),
        },
    )
    .await
    .expect("warranty");
    assert_eq!(warranty.warranty_status, WarrantyStatus::Active);

    let rma = create_rma_ticket(
        &pool,
        CreateRmaTicketInput {
            serialized_device_id: dev_id,
            distributor_name: None,
            fault_description: "PON laser mati".to_string(),
            created_by: None,
        },
    )
    .await
    .expect("rma");
    assert_eq!(rma.warranty_status, "active");

    transition_rma_ticket(
        &pool,
        rma.id,
        TransitionRmaInput {
            to_status: "shipped_to_distributor".to_string(),
            replacement_serial_number: None,
            notes: Some("Dikirim via JNE".to_string()),
        },
    )
    .await
    .expect("shipped");

    let replaced = transition_rma_ticket(
        &pool,
        rma.id,
        TransitionRmaInput {
            to_status: "replacement_received".to_string(),
            replacement_serial_number: Some("ZTEGC9988776".to_string()),
            notes: Some("Unit pengganti diterima".to_string()),
        },
    )
    .await
    .expect("replaced");
    assert!(replaced.replacement_device_id.is_some());
    assert_eq!(
        replaced.replacement_serial_number.as_deref(),
        Some("ZTEGC9988776")
    );

    // 3. Reorder Point Alert + Outbox event
    sqlx::query(
        "INSERT INTO inventory_balances (warehouse_id, item_id, quantity_on_hand) VALUES ($1, $2, 3.0000)",
    )
    .bind(wh_id)
    .bind(item_id)
    .execute(&pool)
    .await
    .expect("balance");

    upsert_reorder_policy(
        &pool,
        UpsertReorderPolicyInput {
            warehouse_id: wh_id,
            item_id,
            min_stock_qty: Decimal::new(10, 0),
            reorder_qty: Decimal::new(25, 0),
            notify_channel: Some("procurement_queue".to_string()),
        },
    )
    .await
    .expect("policy");

    let alerts = evaluate_and_dispatch_reorder_alerts(&pool, "trace-reorder-27")
        .await
        .expect("alerts");
    assert_eq!(alerts.len(), 1);
    assert_eq!(alerts[0].shortage_qty, Decimal::new(7, 0));
    assert_eq!(alerts[0].outbox_subject, REORDER_ALERT_OUTBOX_SUBJECT);

    let outbox_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM outbox_events WHERE subject = $1")
            .bind(REORDER_ALERT_OUTBOX_SUBJECT)
            .fetch_one(&pool)
            .await
            .expect("outbox");
    assert_eq!(outbox_count, 1);

    // 4. Barcode Stock Opname with balanced double-entry adjustment journal (3 -> 2 = -250k)
    let opname = finalize_barcode_stock_opname(
        &pool,
        FinalizeStockOpnameInput {
            warehouse_id: wh_id,
            notes: Some("Opname akhir bulan".to_string()),
            performed_by: None,
            lines: vec![StockOpnameScanLineInput {
                item_id,
                scanned_barcodes: vec!["ZTEGC9988776".to_string(), "ZTEGC0000002".to_string()],
                counted_qty: Decimal::new(2, 0),
            }],
        },
    )
    .await
    .expect("opname");
    assert_eq!(opname.total_variance_value, Decimal::new(-250000, 0));
    assert!(opname.journal_entry_id.is_some());
}
