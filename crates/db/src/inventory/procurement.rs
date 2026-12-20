use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Postgres, Transaction};
use telcore_core::{
    calculate_stock_value, resolve_po_receipt_status, validate_dismantle_transition,
    validate_goods_receipt_serials, validate_pr_transition, CpeOwnership, DismantleStatus,
    InventoryItemKind, PoStatus, PrStatus, COA_ACCOUNTS_RECEIVABLE_PENALTY,
    COA_CPE_REPLACEMENT_PENALTY_REVENUE, COA_INVENTORY, COA_INVENTORY_GRNI,
};
use uuid::Uuid;

use crate::DbError;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PurchaseRequestRecord {
    pub id: Uuid,
    pub pr_number: String,
    pub branch_id: Option<Uuid>,
    pub target_warehouse_id: Uuid,
    pub item_id: Uuid,
    pub requested_qty: Decimal,
    pub estimated_unit_cost: Decimal,
    pub status: String,
    pub requested_by: Option<Uuid>,
    pub approved_by: Option<Uuid>,
    pub approved_at: Option<DateTime<Utc>>,
    pub rejection_reason: Option<String>,
    pub notes: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CreatePurchaseRequestInput {
    pub branch_id: Option<Uuid>,
    pub target_warehouse_id: Uuid,
    pub item_id: Uuid,
    pub requested_qty: Decimal,
    pub estimated_unit_cost: Option<Decimal>,
    pub notes: Option<String>,
    pub requested_by: Option<Uuid>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TransitionPurchaseRequestInput {
    pub to_status: PrStatus,
    pub actor_id: Option<Uuid>,
    pub rejection_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PurchaseOrderRecord {
    pub id: Uuid,
    pub po_number: String,
    pub purchase_request_id: Uuid,
    pub vendor_name: String,
    pub target_warehouse_id: Uuid,
    pub item_id: Uuid,
    pub ordered_qty: Decimal,
    pub received_qty: Decimal,
    pub unit_cost: Decimal,
    pub status: String,
    pub issued_by: Option<Uuid>,
    pub notes: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CreatePurchaseOrderInput {
    pub purchase_request_id: Uuid,
    pub vendor_name: String,
    pub unit_cost: Option<Decimal>,
    pub notes: Option<String>,
    pub issued_by: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GoodsReceiptSerialInput {
    pub serial_number: String,
    pub mac_address: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RecordGoodsReceiptInput {
    pub purchase_order_id: Uuid,
    pub received_qty: Decimal,
    pub ownership: Option<CpeOwnership>,
    pub serials: Vec<GoodsReceiptSerialInput>,
    pub notes: Option<String>,
    pub received_by: Option<Uuid>,
    pub trace_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GoodsReceiptRecord {
    pub id: Uuid,
    pub gr_number: String,
    pub purchase_order_id: Uuid,
    pub warehouse_id: Uuid,
    pub item_id: Uuid,
    pub received_qty: Decimal,
    pub unit_cost: Decimal,
    pub total_value: Decimal,
    pub stock_ledger_id: Option<Uuid>,
    pub journal_entry_id: Option<Uuid>,
    pub received_by: Option<Uuid>,
    pub notes: Option<String>,
    pub trace_id: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GoodsReceiptOutcome {
    pub receipt: GoodsReceiptRecord,
    pub purchase_order_status: String,
    pub created_device_ids: Vec<Uuid>,
    pub created_serial_numbers: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CpeDismantleOrderRecord {
    pub id: Uuid,
    pub work_order_number: String,
    pub subscription_id: Uuid,
    pub serialized_device_id: Uuid,
    pub status: String,
    pub assigned_technician_id: Option<Uuid>,
    pub return_warehouse_id: Option<Uuid>,
    pub replacement_penalty_amount: Option<Decimal>,
    pub penalty_journal_entry_id: Option<Uuid>,
    pub notes: Option<String>,
    pub triggered_by: Option<Uuid>,
    pub trace_id: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TransitionDismantleOrderInput {
    pub to_status: DismantleStatus,
    pub assigned_technician_id: Option<Uuid>,
    pub return_warehouse_id: Option<Uuid>,
    pub replacement_penalty_amount: Option<Decimal>,
    pub notes: Option<String>,
    pub actor_id: Option<Uuid>,
    pub trace_id: String,
}

fn map_pg_err(err: sqlx::Error) -> DbError {
    if let sqlx::Error::Database(db_err) = &err {
        if let Some(code) = db_err.code() {
            if code == "23505" {
                return DbError::Conflict(db_err.message().to_string());
            }
            if code == "23503" || code == "23514" {
                return DbError::Validation(db_err.message().to_string());
            }
        }
    }
    DbError::Sqlx(err)
}

#[allow(clippy::too_many_arguments)]
async fn post_balanced_journal_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    reference_type: &str,
    reference_id: Uuid,
    description: &str,
    debit_account: &str,
    credit_account: &str,
    amount: Decimal,
    idempotency_key: &str,
) -> Result<Option<Uuid>, DbError> {
    if amount <= Decimal::ZERO {
        return Ok(None);
    }
    let entry_number = format!(
        "JE-PROC-{}",
        Uuid::new_v4().simple().to_string()[..10].to_ascii_uppercase()
    );
    let journal_id: Uuid = sqlx::query_scalar!(
        r#"
        INSERT INTO journal_entries (
            entry_number, entry_date, reference_type, reference_id,
            currency, description, total_debit, total_credit, idempotency_key
        )
        VALUES ($1, CURRENT_DATE, $2, $3, 'IDR', $4, $5, $5, $6)
        RETURNING id
        "#,
        entry_number,
        reference_type,
        reference_id,
        description,
        amount,
        idempotency_key,
    )
    .fetch_one(&mut **tx)
    .await
    .map_err(map_pg_err)?;

    sqlx::query!(
        r#"
        INSERT INTO journal_entry_lines (journal_entry_id, account_code, debit, credit, memo)
        VALUES
            ($1, $2, $4, 0, $5),
            ($1, $3, 0, $4, $5)
        "#,
        journal_id,
        debit_account,
        credit_account,
        amount,
        description,
    )
    .execute(&mut **tx)
    .await
    .map_err(map_pg_err)?;

    Ok(Some(journal_id))
}

async fn upsert_balance_delta_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    warehouse_id: Uuid,
    item_id: Uuid,
    delta: Decimal,
) -> Result<Decimal, DbError> {
    let row = sqlx::query!(
        r#"
        INSERT INTO inventory_balances (warehouse_id, item_id, quantity_on_hand)
        VALUES ($1, $2, $3)
        ON CONFLICT (warehouse_id, item_id)
        DO UPDATE SET
            quantity_on_hand = inventory_balances.quantity_on_hand + EXCLUDED.quantity_on_hand,
            updated_at = NOW()
        RETURNING quantity_on_hand
        "#,
        warehouse_id,
        item_id,
        delta,
    )
    .fetch_one(&mut **tx)
    .await
    .map_err(map_pg_err)?;
    Ok(row.quantity_on_hand)
}

pub async fn create_purchase_request(
    pool: &PgPool,
    input: CreatePurchaseRequestInput,
) -> Result<PurchaseRequestRecord, DbError> {
    if input.requested_qty <= Decimal::ZERO {
        return Err(DbError::Validation("requested_qty must be positive".into()));
    }
    let item = sqlx::query!(
        r#"SELECT id, standard_unit_cost FROM inventory_items WHERE id = $1"#,
        input.item_id
    )
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| DbError::Validation("inventory item not found".into()))?;

    let est_cost = input.estimated_unit_cost.unwrap_or(item.standard_unit_cost);
    if est_cost < Decimal::ZERO {
        return Err(DbError::Validation(
            "estimated_unit_cost cannot be negative".into(),
        ));
    }

    let pr_number = format!(
        "PR-{}-{}",
        Utc::now().format("%Y%m%d"),
        Uuid::new_v4().simple().to_string()[..8].to_ascii_uppercase()
    );

    sqlx::query_as!(
        PurchaseRequestRecord,
        r#"
        INSERT INTO purchase_requests (
            pr_number, branch_id, target_warehouse_id, item_id,
            requested_qty, estimated_unit_cost, status, requested_by, notes
        )
        VALUES ($1, $2, $3, $4, $5, $6, 'draft', $7, $8)
        RETURNING
            id, pr_number, branch_id, target_warehouse_id, item_id,
            requested_qty, estimated_unit_cost, status, requested_by,
            approved_by, approved_at, rejection_reason, notes, created_at, updated_at
        "#,
        pr_number,
        input.branch_id,
        input.target_warehouse_id,
        input.item_id,
        input.requested_qty,
        est_cost,
        input.requested_by,
        input.notes,
    )
    .fetch_one(pool)
    .await
    .map_err(map_pg_err)
}

pub async fn list_purchase_requests(
    pool: &PgPool,
    status: Option<&str>,
) -> Result<Vec<PurchaseRequestRecord>, DbError> {
    sqlx::query_as!(
        PurchaseRequestRecord,
        r#"
        SELECT
            id, pr_number, branch_id, target_warehouse_id, item_id,
            requested_qty, estimated_unit_cost, status, requested_by,
            approved_by, approved_at, rejection_reason, notes, created_at, updated_at
        FROM purchase_requests
        WHERE ($1::text IS NULL OR status = $1)
        ORDER BY created_at DESC
        "#,
        status
    )
    .fetch_all(pool)
    .await
    .map_err(DbError::from)
}

pub async fn transition_purchase_request(
    pool: &PgPool,
    pr_id: Uuid,
    input: TransitionPurchaseRequestInput,
) -> Result<PurchaseRequestRecord, DbError> {
    let mut tx = pool.begin().await?;
    let cur = sqlx::query_as!(
        PurchaseRequestRecord,
        r#"
        SELECT
            id, pr_number, branch_id, target_warehouse_id, item_id,
            requested_qty, estimated_unit_cost, status, requested_by,
            approved_by, approved_at, rejection_reason, notes, created_at, updated_at
        FROM purchase_requests
        WHERE id = $1
        FOR UPDATE
        "#,
        pr_id
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| DbError::Validation("purchase request not found".into()))?;

    let from_status =
        PrStatus::parse(&cur.status).map_err(|e| DbError::Validation(e.to_string()))?;
    validate_pr_transition(from_status, input.to_status)
        .map_err(|e| DbError::Validation(e.to_string()))?;

    if input.to_status == PrStatus::ConvertedToPo {
        return Err(DbError::Validation(
            "use create_purchase_order_from_pr to convert an approved PR into a PO".into(),
        ));
    }

    let approved_by = if input.to_status == PrStatus::Approved {
        input.actor_id
    } else {
        cur.approved_by
    };
    let approved_at = if input.to_status == PrStatus::Approved {
        Some(Utc::now())
    } else {
        cur.approved_at
    };
    let rejection_reason = if input.to_status == PrStatus::Rejected {
        input.rejection_reason
    } else {
        cur.rejection_reason
    };

    let updated = sqlx::query_as!(
        PurchaseRequestRecord,
        r#"
        UPDATE purchase_requests
        SET status = $2,
            approved_by = $3,
            approved_at = $4,
            rejection_reason = $5,
            updated_at = NOW()
        WHERE id = $1
        RETURNING
            id, pr_number, branch_id, target_warehouse_id, item_id,
            requested_qty, estimated_unit_cost, status, requested_by,
            approved_by, approved_at, rejection_reason, notes, created_at, updated_at
        "#,
        pr_id,
        input.to_status.as_str(),
        approved_by,
        approved_at,
        rejection_reason,
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(map_pg_err)?;

    tx.commit().await?;
    Ok(updated)
}

pub async fn create_purchase_order_from_pr(
    pool: &PgPool,
    input: CreatePurchaseOrderInput,
) -> Result<PurchaseOrderRecord, DbError> {
    let vendor_name = input.vendor_name.trim();
    if vendor_name.is_empty() {
        return Err(DbError::Validation("vendor_name is required".into()));
    }

    let mut tx = pool.begin().await?;
    let pr = sqlx::query_as!(
        PurchaseRequestRecord,
        r#"
        SELECT
            id, pr_number, branch_id, target_warehouse_id, item_id,
            requested_qty, estimated_unit_cost, status, requested_by,
            approved_by, approved_at, rejection_reason, notes, created_at, updated_at
        FROM purchase_requests
        WHERE id = $1
        FOR UPDATE
        "#,
        input.purchase_request_id
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| DbError::Validation("purchase request not found".into()))?;

    let from_status =
        PrStatus::parse(&pr.status).map_err(|e| DbError::Validation(e.to_string()))?;
    validate_pr_transition(from_status, PrStatus::ConvertedToPo)
        .map_err(|e| DbError::Validation(e.to_string()))?;

    let unit_cost = input.unit_cost.unwrap_or(pr.estimated_unit_cost);
    if unit_cost < Decimal::ZERO {
        return Err(DbError::Validation("unit_cost cannot be negative".into()));
    }

    let po_number = format!(
        "PO-{}-{}",
        Utc::now().format("%Y%m%d"),
        Uuid::new_v4().simple().to_string()[..8].to_ascii_uppercase()
    );

    sqlx::query!(
        r#"UPDATE purchase_requests SET status = 'converted_to_po', updated_at = NOW() WHERE id = $1"#,
        pr.id
    )
    .execute(&mut *tx)
    .await
    .map_err(map_pg_err)?;

    let po = sqlx::query_as!(
        PurchaseOrderRecord,
        r#"
        INSERT INTO purchase_orders (
            po_number, purchase_request_id, vendor_name, target_warehouse_id,
            item_id, ordered_qty, received_qty, unit_cost, status, issued_by, notes
        )
        VALUES ($1, $2, $3, $4, $5, $6, 0, $7, 'issued', $8, $9)
        RETURNING
            id, po_number, purchase_request_id, vendor_name, target_warehouse_id,
            item_id, ordered_qty, received_qty, unit_cost, status, issued_by,
            notes, created_at, updated_at
        "#,
        po_number,
        pr.id,
        vendor_name,
        pr.target_warehouse_id,
        pr.item_id,
        pr.requested_qty,
        unit_cost,
        input.issued_by,
        input.notes,
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(map_pg_err)?;

    tx.commit().await?;
    Ok(po)
}

pub async fn list_purchase_orders(
    pool: &PgPool,
    status: Option<&str>,
) -> Result<Vec<PurchaseOrderRecord>, DbError> {
    sqlx::query_as!(
        PurchaseOrderRecord,
        r#"
        SELECT
            id, po_number, purchase_request_id, vendor_name, target_warehouse_id,
            item_id, ordered_qty, received_qty, unit_cost, status, issued_by,
            notes, created_at, updated_at
        FROM purchase_orders
        WHERE ($1::text IS NULL OR status = $1)
        ORDER BY created_at DESC
        "#,
        status
    )
    .fetch_all(pool)
    .await
    .map_err(DbError::from)
}

pub async fn record_goods_receipt(
    pool: &PgPool,
    input: RecordGoodsReceiptInput,
) -> Result<GoodsReceiptOutcome, DbError> {
    let mut tx = pool.begin().await?;
    let po = sqlx::query_as!(
        PurchaseOrderRecord,
        r#"
        SELECT
            id, po_number, purchase_request_id, vendor_name, target_warehouse_id,
            item_id, ordered_qty, received_qty, unit_cost, status, issued_by,
            notes, created_at, updated_at
        FROM purchase_orders
        WHERE id = $1
        FOR UPDATE
        "#,
        input.purchase_order_id
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| DbError::Validation("purchase order not found".into()))?;

    let po_status = PoStatus::parse(&po.status).map_err(|e| DbError::Validation(e.to_string()))?;
    if !matches!(po_status, PoStatus::Issued | PoStatus::PartiallyReceived) {
        return Err(DbError::Validation(format!(
            "cannot record goods receipt for PO in status '{}'",
            po.status
        )));
    }

    let new_received_qty = po.received_qty + input.received_qty;
    let next_po_status = resolve_po_receipt_status(po.ordered_qty, new_received_qty)
        .map_err(|e| DbError::Validation(e.to_string()))?;

    let item = sqlx::query!(
        r#"SELECT id, sku, item_kind FROM inventory_items WHERE id = $1"#,
        po.item_id
    )
    .fetch_one(&mut *tx)
    .await?;

    let item_kind = match item.item_kind.as_str() {
        "serialized" => InventoryItemKind::Serialized,
        "consumable" => InventoryItemKind::Consumable,
        other => return Err(DbError::Validation(format!("unknown item_kind: {other}"))),
    };

    let raw_serials: Vec<(String, Option<String>)> = input
        .serials
        .iter()
        .map(|s| (s.serial_number.clone(), s.mac_address.clone()))
        .collect();
    let normalized_serials =
        validate_goods_receipt_serials(item_kind, input.received_qty, &raw_serials)
            .map_err(|e| DbError::Validation(e.to_string()))?;

    let total_value = calculate_stock_value(input.received_qty, po.unit_cost)
        .map_err(|e| DbError::Validation(e.to_string()))?;

    let gr_id = Uuid::new_v4();
    let gr_number = format!(
        "GR-{}-{}",
        Utc::now().format("%Y%m%d"),
        gr_id.simple().to_string()[..8].to_ascii_uppercase()
    );

    let journal_id = post_balanced_journal_in_tx(
        &mut tx,
        "inventory_inbound",
        gr_id,
        &format!(
            "Goods Receipt {gr_number} (PO {}) SKU {} qty {}",
            po.po_number, item.sku, input.received_qty
        ),
        COA_INVENTORY,
        COA_INVENTORY_GRNI,
        total_value,
        &format!("proc-gr-{gr_id}"),
    )
    .await?;

    upsert_balance_delta_in_tx(
        &mut tx,
        po.target_warehouse_id,
        po.item_id,
        input.received_qty,
    )
    .await?;

    let stock_ledger_id: Uuid = sqlx::query_scalar!(
        r#"
        INSERT INTO inventory_stock_ledger (
            item_id, movement_kind, to_warehouse_id, quantity, unit_cost,
            total_value, journal_entry_id, notes, actor_id, trace_id
        )
        VALUES ($1, 'inbound', $2, $3, $4, $5, $6, $7, $8, $9)
        RETURNING id
        "#,
        po.item_id,
        po.target_warehouse_id,
        input.received_qty,
        po.unit_cost,
        total_value,
        journal_id,
        input.notes,
        input.received_by,
        input.trace_id,
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(map_pg_err)?;

    let receipt = sqlx::query_as!(
        GoodsReceiptRecord,
        r#"
        INSERT INTO goods_receipts (
            id, gr_number, purchase_order_id, warehouse_id, item_id,
            received_qty, unit_cost, total_value, stock_ledger_id,
            journal_entry_id, received_by, notes, trace_id
        )
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)
        RETURNING
            id, gr_number, purchase_order_id, warehouse_id, item_id,
            received_qty, unit_cost, total_value, stock_ledger_id,
            journal_entry_id, received_by, notes, trace_id, created_at
        "#,
        gr_id,
        gr_number,
        po.id,
        po.target_warehouse_id,
        po.item_id,
        input.received_qty,
        po.unit_cost,
        total_value,
        stock_ledger_id,
        journal_id,
        input.received_by,
        input.notes,
        input.trace_id,
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(map_pg_err)?;

    let ownership = input.ownership.unwrap_or(CpeOwnership::Loaned);
    let mut created_device_ids = Vec::with_capacity(normalized_serials.len());
    let mut created_serial_numbers = Vec::with_capacity(normalized_serials.len());

    for (sn, mac) in normalized_serials {
        let device_id: Uuid = sqlx::query_scalar!(
            r#"
            INSERT INTO serialized_devices (
                item_id, serial_number, mac_address, status, ownership,
                unit_cost, current_warehouse_id, notes
            )
            VALUES ($1, $2, $3, 'in_warehouse', $4, $5, $6, $7)
            RETURNING id
            "#,
            po.item_id,
            sn,
            mac,
            ownership.as_str(),
            po.unit_cost,
            po.target_warehouse_id,
            format!("Received via {gr_number} (PO {})", po.po_number),
        )
        .fetch_one(&mut *tx)
        .await
        .map_err(map_pg_err)?;

        sqlx::query!(
            r#"
            INSERT INTO serialized_device_history (
                device_id, from_status, to_status, to_warehouse_id,
                notes, actor_id, trace_id
            )
            VALUES ($1, NULL, 'in_warehouse', $2, $3, $4, $5)
            "#,
            device_id,
            po.target_warehouse_id,
            format!("Goods Receipt {gr_number} (PO {})", po.po_number),
            input.received_by,
            input.trace_id,
        )
        .execute(&mut *tx)
        .await
        .map_err(map_pg_err)?;

        sqlx::query!(
            r#"
            INSERT INTO goods_receipt_serials (
                goods_receipt_id, serialized_device_id, serial_number, mac_address
            )
            VALUES ($1, $2, $3, $4)
            "#,
            gr_id,
            device_id,
            sn,
            mac,
        )
        .execute(&mut *tx)
        .await
        .map_err(map_pg_err)?;

        created_device_ids.push(device_id);
        created_serial_numbers.push(sn);
    }

    sqlx::query!(
        r#"
        UPDATE purchase_orders
        SET received_qty = $2,
            status = $3,
            updated_at = NOW()
        WHERE id = $1
        "#,
        po.id,
        new_received_qty,
        next_po_status.as_str(),
    )
    .execute(&mut *tx)
    .await
    .map_err(map_pg_err)?;

    tx.commit().await?;

    Ok(GoodsReceiptOutcome {
        receipt,
        purchase_order_status: next_po_status.as_str().to_string(),
        created_device_ids,
        created_serial_numbers,
    })
}

pub async fn list_goods_receipts(
    pool: &PgPool,
    purchase_order_id: Option<Uuid>,
) -> Result<Vec<GoodsReceiptRecord>, DbError> {
    sqlx::query_as!(
        GoodsReceiptRecord,
        r#"
        SELECT
            id, gr_number, purchase_order_id, warehouse_id, item_id,
            received_qty, unit_cost, total_value, stock_ledger_id,
            journal_entry_id, received_by, notes, trace_id, created_at
        FROM goods_receipts
        WHERE ($1::uuid IS NULL OR purchase_order_id = $1)
        ORDER BY created_at DESC
        "#,
        purchase_order_id
    )
    .fetch_all(pool)
    .await
    .map_err(DbError::from)
}

/// Automatically creates CPE Dismantle / Retrieval Work Orders for all company-owned
/// (`loaned` or `rented`) installed CPE devices bound to a terminated subscription.
/// Customer-owned (`purchased`) CPEs are intentionally excluded.
pub(crate) async fn auto_create_dismantle_orders_for_terminated_subscription_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    subscription_id: Uuid,
    triggered_by: Option<Uuid>,
    trace_id: &str,
) -> Result<Vec<CpeDismantleOrderRecord>, DbError> {
    let devices = sqlx::query!(
        r#"
        SELECT id, serial_number, ownership
        FROM serialized_devices
        WHERE subscription_id = $1
          AND status = 'installed'
          AND ownership IN ('loaned', 'rented')
        ORDER BY created_at ASC
        "#,
        subscription_id
    )
    .fetch_all(&mut **tx)
    .await?;

    let mut created = Vec::new();
    for dev in devices {
        let wo_number = format!(
            "WO-DSM-{}-{}",
            Utc::now().format("%Y%m%d"),
            Uuid::new_v4().simple().to_string()[..8].to_ascii_uppercase()
        );
        let note = format!(
            "Auto-created CPE retrieval work order on subscription termination (SN: {}, ownership: {})",
            dev.serial_number, dev.ownership
        );
        let inserted = sqlx::query_as!(
            CpeDismantleOrderRecord,
            r#"
            INSERT INTO cpe_dismantle_orders (
                work_order_number, subscription_id, serialized_device_id,
                status, notes, triggered_by, trace_id
            )
            VALUES ($1, $2, $3, 'pending', $4, $5, $6)
            ON CONFLICT DO NOTHING
            RETURNING
                id, work_order_number, subscription_id, serialized_device_id,
                status, assigned_technician_id, return_warehouse_id,
                replacement_penalty_amount, penalty_journal_entry_id,
                notes, triggered_by, trace_id, created_at, updated_at
            "#,
            wo_number,
            subscription_id,
            dev.id,
            note,
            triggered_by,
            trace_id,
        )
        .fetch_optional(&mut **tx)
        .await
        .map_err(map_pg_err)?;

        if let Some(rec) = inserted {
            created.push(rec);
        }
    }

    Ok(created)
}

pub async fn list_dismantle_orders(
    pool: &PgPool,
    subscription_id: Option<Uuid>,
    status: Option<&str>,
) -> Result<Vec<CpeDismantleOrderRecord>, DbError> {
    sqlx::query_as!(
        CpeDismantleOrderRecord,
        r#"
        SELECT
            id, work_order_number, subscription_id, serialized_device_id,
            status, assigned_technician_id, return_warehouse_id,
            replacement_penalty_amount, penalty_journal_entry_id,
            notes, triggered_by, trace_id, created_at, updated_at
        FROM cpe_dismantle_orders
        WHERE ($1::uuid IS NULL OR subscription_id = $1)
          AND ($2::text IS NULL OR status = $2)
        ORDER BY created_at DESC
        "#,
        subscription_id,
        status
    )
    .fetch_all(pool)
    .await
    .map_err(DbError::from)
}

pub async fn transition_dismantle_order(
    pool: &PgPool,
    order_id: Uuid,
    input: TransitionDismantleOrderInput,
) -> Result<CpeDismantleOrderRecord, DbError> {
    let mut tx = pool.begin().await?;
    let cur = sqlx::query_as!(
        CpeDismantleOrderRecord,
        r#"
        SELECT
            id, work_order_number, subscription_id, serialized_device_id,
            status, assigned_technician_id, return_warehouse_id,
            replacement_penalty_amount, penalty_journal_entry_id,
            notes, triggered_by, trace_id, created_at, updated_at
        FROM cpe_dismantle_orders
        WHERE id = $1
        FOR UPDATE
        "#,
        order_id
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| DbError::Validation("dismantle work order not found".into()))?;

    let from_status =
        DismantleStatus::parse(&cur.status).map_err(|e| DbError::Validation(e.to_string()))?;
    validate_dismantle_transition(
        from_status,
        input.to_status,
        input.return_warehouse_id.is_some(),
        input.replacement_penalty_amount,
    )
    .map_err(|e| DbError::Validation(e.to_string()))?;

    let dev = sqlx::query!(
        r#"
        SELECT id, item_id, serial_number, status, unit_cost, current_warehouse_id, subscription_id
        FROM serialized_devices
        WHERE id = $1
        FOR UPDATE
        "#,
        cur.serialized_device_id
    )
    .fetch_one(&mut *tx)
    .await?;

    let assigned_tech = input.assigned_technician_id.or(cur.assigned_technician_id);
    let return_wh = input.return_warehouse_id.or(cur.return_warehouse_id);
    let mut penalty_amount = cur.replacement_penalty_amount;
    let mut penalty_journal_id = cur.penalty_journal_entry_id;

    match input.to_status {
        DismantleStatus::PulledInTransit => {
            sqlx::query!(
                r#"
                UPDATE serialized_devices
                SET status = 'pulled_returned',
                    subscription_id = NULL,
                    assigned_technician_id = $2,
                    updated_at = NOW()
                WHERE id = $1
                "#,
                dev.id,
                assigned_tech,
            )
            .execute(&mut *tx)
            .await
            .map_err(map_pg_err)?;

            sqlx::query!(
                r#"
                INSERT INTO serialized_device_history (
                    device_id, from_status, to_status, from_subscription_id,
                    technician_id, notes, actor_id, trace_id
                )
                VALUES ($1, $2, 'pulled_returned', $3, $4, $5, $6, $7)
                "#,
                dev.id,
                dev.status,
                dev.subscription_id,
                assigned_tech,
                input
                    .notes
                    .clone()
                    .unwrap_or_else(|| format!("Pulled via {}", cur.work_order_number)),
                input.actor_id,
                input.trace_id,
            )
            .execute(&mut *tx)
            .await
            .map_err(map_pg_err)?;
        }
        DismantleStatus::ReturnedToWarehouse => {
            let wh_id = return_wh
                .ok_or_else(|| DbError::Validation("return_warehouse_id is required".into()))?;

            sqlx::query!(
                r#"
                UPDATE serialized_devices
                SET status = 'in_warehouse',
                    current_warehouse_id = $2,
                    subscription_id = NULL,
                    assigned_technician_id = NULL,
                    updated_at = NOW()
                WHERE id = $1
                "#,
                dev.id,
                wh_id,
            )
            .execute(&mut *tx)
            .await
            .map_err(map_pg_err)?;

            sqlx::query!(
                r#"
                INSERT INTO serialized_device_history (
                    device_id, from_status, to_status, to_warehouse_id,
                    technician_id, notes, actor_id, trace_id
                )
                VALUES ($1, $2, 'in_warehouse', $3, $4, $5, $6, $7)
                "#,
                dev.id,
                dev.status,
                wh_id,
                assigned_tech,
                input.notes.clone().unwrap_or_else(|| format!(
                    "Returned to warehouse via {}",
                    cur.work_order_number
                )),
                input.actor_id,
                input.trace_id,
            )
            .execute(&mut *tx)
            .await
            .map_err(map_pg_err)?;

            upsert_balance_delta_in_tx(&mut tx, wh_id, dev.item_id, Decimal::ONE).await?;

            sqlx::query!(
                r#"
                INSERT INTO inventory_stock_ledger (
                    item_id, movement_kind, to_warehouse_id, quantity, unit_cost,
                    total_value, serialized_device_id, subscription_id, notes, actor_id, trace_id
                )
                VALUES ($1, 'return', $2, 1, $3, $3, $4, $5, $6, $7, $8)
                "#,
                dev.item_id,
                wh_id,
                dev.unit_cost,
                dev.id,
                cur.subscription_id,
                format!("CPE returned via {}", cur.work_order_number),
                input.actor_id,
                input.trace_id,
            )
            .execute(&mut *tx)
            .await
            .map_err(map_pg_err)?;
        }
        DismantleStatus::PenaltyBilled => {
            let amt = input.replacement_penalty_amount.ok_or_else(|| {
                DbError::Validation("replacement_penalty_amount is required".into())
            })?;
            penalty_amount = Some(amt);
            penalty_journal_id = post_balanced_journal_in_tx(
                &mut tx,
                "cpe_replacement_penalty",
                cur.id,
                &format!(
                    "CPE replacement penalty {} for unreturned SN {}",
                    cur.work_order_number, dev.serial_number
                ),
                COA_ACCOUNTS_RECEIVABLE_PENALTY,
                COA_CPE_REPLACEMENT_PENALTY_REVENUE,
                amt,
                &input.trace_id,
            )
            .await?;

            sqlx::query!(
                r#"
                UPDATE serialized_devices
                SET status = 'scrap',
                    subscription_id = NULL,
                    assigned_technician_id = NULL,
                    updated_at = NOW()
                WHERE id = $1
                "#,
                dev.id,
            )
            .execute(&mut *tx)
            .await
            .map_err(map_pg_err)?;

            sqlx::query!(
                r#"
                INSERT INTO serialized_device_history (
                    device_id, from_status, to_status, from_subscription_id,
                    notes, actor_id, trace_id
                )
                VALUES ($1, $2, 'scrap', $3, $4, $5, $6)
                "#,
                dev.id,
                dev.status,
                dev.subscription_id,
                format!(
                    "Unreturned CPE billed replacement penalty IDR {amt} ({})",
                    cur.work_order_number
                ),
                input.actor_id,
                input.trace_id,
            )
            .execute(&mut *tx)
            .await
            .map_err(map_pg_err)?;
        }
        DismantleStatus::Assigned | DismantleStatus::Cancelled | DismantleStatus::Pending => {}
    }

    let updated = sqlx::query_as!(
        CpeDismantleOrderRecord,
        r#"
        UPDATE cpe_dismantle_orders
        SET status = $2,
            assigned_technician_id = $3,
            return_warehouse_id = $4,
            replacement_penalty_amount = $5,
            penalty_journal_entry_id = $6,
            notes = COALESCE($7, notes),
            updated_at = NOW()
        WHERE id = $1
        RETURNING
            id, work_order_number, subscription_id, serialized_device_id,
            status, assigned_technician_id, return_warehouse_id,
            replacement_penalty_amount, penalty_journal_entry_id,
            notes, triggered_by, trace_id, created_at, updated_at
        "#,
        order_id,
        input.to_status.as_str(),
        assigned_tech,
        return_wh,
        penalty_amount,
        penalty_journal_id,
        input.notes,
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(map_pg_err)?;

    tx.commit().await?;
    Ok(updated)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::{CatalogRepo, TransitionSubscriptionInput};
    use crate::inventory::{
        create_inventory_item, create_warehouse, list_serialized_device_history,
        list_serialized_devices, list_stock_balances, register_serialized_device,
        transition_serialized_device, CreateInventoryItemInput, CreateWarehouseInput,
        RegisterSerializedDeviceInput, TransitionSerializedDeviceInput,
    };
    use std::str::FromStr;
    use telcore_core::{CpeStatus, SubscriptionStatus, WarehouseKind};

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
        let bid: Uuid = sqlx::query_scalar!(
            "INSERT INTO branches (code, name) VALUES ('BR-DSM', 'Cabang Dismantle') RETURNING id"
        )
        .fetch_one(&pool)
        .await
        .expect("branch");
        let cid: Uuid = sqlx::query_scalar!(
            "INSERT INTO customers (customer_code, customer_type, full_name, phone, billing_address)
             VALUES ('CUST-DSM-1', 'residential', 'Pelanggan Terminasi', '081299990000', 'Jl. Merdeka 10') RETURNING id"
        )
        .fetch_one(&pool)
        .await
        .expect("cust");
        let loc_id: Uuid = sqlx::query_scalar!(
            "INSERT INTO customer_service_locations (customer_id, branch_id, site_label, installation_address)
             VALUES ($1, $2, 'Rumah', 'Jl. Merdeka 10') RETURNING id",
            cid,
            bid
        )
        .fetch_one(&pool)
        .await
        .expect("loc");
        let pkg_id: Uuid = sqlx::query_scalar!(
            "INSERT INTO service_packages (code, name, download_mbps, upload_mbps, currency, otc_amount, mrc_amount, sla_tier, radius_profile)
             VALUES ('PKG-DSM-50', 'Fiber 50', 50, 50, 'IDR', 0, 300000, 'silver', 'prof-50') RETURNING id"
        )
        .fetch_one(&pool)
        .await
        .expect("pkg");
        let sub_id: Uuid = sqlx::query_scalar!(
            "INSERT INTO subscriptions (subscription_code, customer_id, service_location_id, package_id, status)
             VALUES ('SUB-DSM-1', $1, $2, $3, 'active') RETURNING id",
            cid,
            loc_id,
            pkg_id
        )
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
}
