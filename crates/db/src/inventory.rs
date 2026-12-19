use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Postgres, Transaction};
use telcore_core::{
    calculate_stock_value, normalize_mac_address, normalize_serial_number, validate_cpe_transition,
    CpeOwnership, CpeStatus, InventoryItemKind, WarehouseKind, COA_INSTALLATION_COGS,
    COA_INVENTORY, COA_INVENTORY_GRNI, COA_INVENTORY_SCRAP_EXPENSE,
};
use uuid::Uuid;

use crate::DbError;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WarehouseRecord {
    pub id: Uuid,
    pub code: String,
    pub name: String,
    pub warehouse_kind: String,
    pub branch_id: Option<Uuid>,
    pub technician_user_id: Option<Uuid>,
    pub is_active: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CreateWarehouseInput {
    pub code: String,
    pub name: String,
    pub warehouse_kind: WarehouseKind,
    pub branch_id: Option<Uuid>,
    pub technician_user_id: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InventoryItemRecord {
    pub id: Uuid,
    pub sku: String,
    pub name: String,
    pub item_kind: String,
    pub category: String,
    pub uom: String,
    pub standard_unit_cost: Decimal,
    pub is_active: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CreateInventoryItemInput {
    pub sku: String,
    pub name: String,
    pub item_kind: InventoryItemKind,
    pub category: String,
    pub uom: Option<String>,
    pub standard_unit_cost: Decimal,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StockBalanceRecord {
    pub warehouse_id: Uuid,
    pub warehouse_code: String,
    pub warehouse_kind: String,
    pub item_id: Uuid,
    pub sku: String,
    pub item_name: String,
    pub uom: String,
    pub quantity_on_hand: Decimal,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StockLedgerRecord {
    pub id: Uuid,
    pub item_id: Uuid,
    pub movement_kind: String,
    pub from_warehouse_id: Option<Uuid>,
    pub to_warehouse_id: Option<Uuid>,
    pub quantity: Decimal,
    pub unit_cost: Decimal,
    pub total_value: Decimal,
    pub serialized_device_id: Option<Uuid>,
    pub subscription_id: Option<Uuid>,
    pub journal_entry_id: Option<Uuid>,
    pub notes: Option<String>,
    pub actor_id: Option<Uuid>,
    pub trace_id: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ReceiveStockInput {
    pub warehouse_id: Uuid,
    pub item_id: Uuid,
    pub quantity: Decimal,
    pub unit_cost: Option<Decimal>,
    pub notes: Option<String>,
    pub actor_id: Option<Uuid>,
    pub trace_id: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TransferStockInput {
    pub from_warehouse_id: Uuid,
    pub to_warehouse_id: Uuid,
    pub item_id: Uuid,
    pub quantity: Decimal,
    pub notes: Option<String>,
    pub actor_id: Option<Uuid>,
    pub trace_id: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ConsumeStockInput {
    pub warehouse_id: Uuid,
    pub item_id: Uuid,
    pub quantity: Decimal,
    pub subscription_id: Option<Uuid>,
    pub notes: Option<String>,
    pub actor_id: Option<Uuid>,
    pub trace_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SerializedDeviceRecord {
    pub id: Uuid,
    pub item_id: Uuid,
    pub serial_number: String,
    pub mac_address: Option<String>,
    pub status: String,
    pub ownership: String,
    pub unit_cost: Decimal,
    pub current_warehouse_id: Option<Uuid>,
    pub assigned_technician_id: Option<Uuid>,
    pub subscription_id: Option<Uuid>,
    pub notes: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SerializedDeviceHistoryRecord {
    pub id: Uuid,
    pub device_id: Uuid,
    pub from_status: Option<String>,
    pub to_status: String,
    pub from_warehouse_id: Option<Uuid>,
    pub to_warehouse_id: Option<Uuid>,
    pub from_subscription_id: Option<Uuid>,
    pub to_subscription_id: Option<Uuid>,
    pub technician_id: Option<Uuid>,
    pub notes: Option<String>,
    pub actor_id: Option<Uuid>,
    pub trace_id: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RegisterSerializedDeviceInput {
    pub item_id: Uuid,
    pub warehouse_id: Uuid,
    pub serial_number: String,
    pub mac_address: Option<String>,
    pub ownership: Option<CpeOwnership>,
    pub unit_cost: Option<Decimal>,
    pub notes: Option<String>,
    pub actor_id: Option<Uuid>,
    pub trace_id: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TransitionSerializedDeviceInput {
    pub to_status: CpeStatus,
    pub target_warehouse_id: Option<Uuid>,
    pub technician_id: Option<Uuid>,
    pub subscription_id: Option<Uuid>,
    pub ownership: Option<CpeOwnership>,
    pub notes: Option<String>,
    pub actor_id: Option<Uuid>,
    pub trace_id: String,
}

fn map_pg_err(err: sqlx::Error) -> DbError {
    if let sqlx::Error::Database(ref db_err) = err {
        if let Some(code) = db_err.code() {
            match code.as_ref() {
                "23505" => return DbError::Conflict(db_err.message().to_string()),
                "23514" | "23503" | "22P02" => {
                    return DbError::Validation(db_err.message().to_string())
                }
                _ => {}
            }
        }
    }
    DbError::Sqlx(err)
}

async fn adjust_balance_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    warehouse_id: Uuid,
    item_id: Uuid,
    delta: Decimal,
) -> Result<(), DbError> {
    if delta >= Decimal::ZERO {
        sqlx::query!(
            r#"
            INSERT INTO inventory_balances (warehouse_id, item_id, quantity_on_hand)
            VALUES ($1, $2, $3)
            ON CONFLICT (warehouse_id, item_id) DO UPDATE SET
                quantity_on_hand = inventory_balances.quantity_on_hand + EXCLUDED.quantity_on_hand,
                updated_at = NOW()
            "#,
            warehouse_id,
            item_id,
            delta,
        )
        .execute(&mut **tx)
        .await
        .map_err(map_pg_err)?;
    } else {
        let needed = -delta;
        let current: Option<Decimal> = sqlx::query_scalar!(
            r#"
            SELECT quantity_on_hand
            FROM inventory_balances
            WHERE warehouse_id = $1 AND item_id = $2
            FOR UPDATE
            "#,
            warehouse_id,
            item_id,
        )
        .fetch_optional(&mut **tx)
        .await?;

        let avail = current.unwrap_or(Decimal::ZERO);
        if avail < needed {
            return Err(DbError::Validation(format!(
                "insufficient stock in warehouse {warehouse_id}: available {avail}, required {needed}"
            )));
        }

        sqlx::query!(
            r#"
            UPDATE inventory_balances
            SET quantity_on_hand = quantity_on_hand - $3,
                updated_at = NOW()
            WHERE warehouse_id = $1 AND item_id = $2
            "#,
            warehouse_id,
            item_id,
            needed,
        )
        .execute(&mut **tx)
        .await
        .map_err(map_pg_err)?;
    }
    Ok(())
}

/// Posts a balanced double-entry journal into `journal_entries` + `journal_entry_lines` (ACC-01).
#[allow(clippy::too_many_arguments)]
async fn post_inventory_journal_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    reference_type: &str,
    reference_id: Uuid,
    debit_account: &str,
    credit_account: &str,
    amount: Decimal,
    description: &str,
    idempotency_key: &str,
) -> Result<Option<Uuid>, DbError> {
    if amount <= Decimal::ZERO {
        return Ok(None);
    }

    let entry_number = format!(
        "JE-INV-{}",
        Uuid::new_v4().simple().to_string()[..10].to_uppercase()
    );
    let entry_id: Uuid = sqlx::query_scalar!(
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
        VALUES ($1, $2, $3, 0, $4)
        "#,
        entry_id,
        debit_account,
        amount,
        description,
    )
    .execute(&mut **tx)
    .await
    .map_err(map_pg_err)?;

    sqlx::query!(
        r#"
        INSERT INTO journal_entry_lines (journal_entry_id, account_code, debit, credit, memo)
        VALUES ($1, $2, 0, $3, $4)
        "#,
        entry_id,
        credit_account,
        amount,
        description,
    )
    .execute(&mut **tx)
    .await
    .map_err(map_pg_err)?;

    Ok(Some(entry_id))
}

pub async fn create_warehouse(
    pool: &PgPool,
    input: CreateWarehouseInput,
) -> Result<WarehouseRecord, DbError> {
    let code = input.code.trim().to_ascii_uppercase();
    if code.is_empty() || code.len() > 32 {
        return Err(DbError::Validation("invalid warehouse code".into()));
    }
    let name = input.name.trim();
    if name.is_empty() {
        return Err(DbError::Validation("warehouse name is required".into()));
    }

    sqlx::query_as!(
        WarehouseRecord,
        r#"
        INSERT INTO inventory_warehouses (code, name, warehouse_kind, branch_id, technician_user_id)
        VALUES ($1, $2, $3, $4, $5)
        RETURNING id, code, name, warehouse_kind, branch_id, technician_user_id, is_active, created_at, updated_at
        "#,
        code,
        name,
        input.warehouse_kind.as_str(),
        input.branch_id,
        input.technician_user_id,
    )
    .fetch_one(pool)
    .await
    .map_err(map_pg_err)
}

pub async fn list_warehouses(
    pool: &PgPool,
    kind: Option<&str>,
) -> Result<Vec<WarehouseRecord>, DbError> {
    let rows = sqlx::query_as!(
        WarehouseRecord,
        r#"
        SELECT id, code, name, warehouse_kind, branch_id, technician_user_id, is_active, created_at, updated_at
        FROM inventory_warehouses
        WHERE ($1::text IS NULL OR warehouse_kind = $1)
        ORDER BY code ASC
        "#,
        kind,
    )
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

pub async fn create_inventory_item(
    pool: &PgPool,
    input: CreateInventoryItemInput,
) -> Result<InventoryItemRecord, DbError> {
    let sku = input.sku.trim().to_ascii_uppercase();
    if sku.is_empty() || sku.len() > 64 {
        return Err(DbError::Validation("invalid SKU".into()));
    }
    let name = input.name.trim();
    if name.is_empty() {
        return Err(DbError::Validation("item name is required".into()));
    }
    let category = input.category.trim();
    if category.is_empty() {
        return Err(DbError::Validation("item category is required".into()));
    }
    if input.standard_unit_cost < Decimal::ZERO {
        return Err(DbError::Validation(
            "standard_unit_cost cannot be negative".into(),
        ));
    }
    let uom = input
        .uom
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("unit");

    sqlx::query_as!(
        InventoryItemRecord,
        r#"
        INSERT INTO inventory_items (sku, name, item_kind, category, uom, standard_unit_cost)
        VALUES ($1, $2, $3, $4, $5, $6)
        RETURNING id, sku, name, item_kind, category, uom, standard_unit_cost, is_active, created_at, updated_at
        "#,
        sku,
        name,
        input.item_kind.as_str(),
        category,
        uom,
        input.standard_unit_cost,
    )
    .fetch_one(pool)
    .await
    .map_err(map_pg_err)
}

pub async fn list_inventory_items(pool: &PgPool) -> Result<Vec<InventoryItemRecord>, DbError> {
    let rows = sqlx::query_as!(
        InventoryItemRecord,
        r#"
        SELECT id, sku, name, item_kind, category, uom, standard_unit_cost, is_active, created_at, updated_at
        FROM inventory_items
        ORDER BY sku ASC
        "#
    )
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

pub async fn receive_consumable_stock(
    pool: &PgPool,
    input: ReceiveStockInput,
) -> Result<StockLedgerRecord, DbError> {
    let mut tx = pool.begin().await?;
    let item = sqlx::query!(
        r#"SELECT id, sku, item_kind, standard_unit_cost FROM inventory_items WHERE id = $1"#,
        input.item_id
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| DbError::Validation(format!("item {} not found", input.item_id)))?;

    if item.item_kind != "consumable" {
        return Err(DbError::Validation(
            "serialized items must be received via register_serialized_device".into(),
        ));
    }

    let unit_cost = input.unit_cost.unwrap_or(item.standard_unit_cost);
    let total_value = calculate_stock_value(input.quantity, unit_cost)
        .map_err(|e| DbError::Validation(e.to_string()))?;

    adjust_balance_in_tx(&mut tx, input.warehouse_id, input.item_id, input.quantity).await?;

    let ref_id = Uuid::new_v4();
    let journal_id = post_inventory_journal_in_tx(
        &mut tx,
        "inventory_inbound",
        ref_id,
        COA_INVENTORY,
        COA_INVENTORY_GRNI,
        total_value,
        &format!("Inbound stock {} qty {}", item.sku, input.quantity),
        &format!("inv-in:{ref_id}"),
    )
    .await?;

    let rec = sqlx::query_as!(
        StockLedgerRecord,
        r#"
        INSERT INTO inventory_stock_ledger (
            item_id, movement_kind, from_warehouse_id, to_warehouse_id,
            quantity, unit_cost, total_value, journal_entry_id, notes, actor_id, trace_id
        )
        VALUES ($1, 'inbound', NULL, $2, $3, $4, $5, $6, $7, $8, $9)
        RETURNING
            id, item_id, movement_kind, from_warehouse_id, to_warehouse_id,
            quantity, unit_cost, total_value, serialized_device_id, subscription_id,
            journal_entry_id, notes, actor_id, trace_id, created_at
        "#,
        input.item_id,
        input.warehouse_id,
        input.quantity,
        unit_cost,
        total_value,
        journal_id,
        input.notes,
        input.actor_id,
        input.trace_id,
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(map_pg_err)?;

    tx.commit().await?;
    Ok(rec)
}

pub async fn transfer_consumable_stock(
    pool: &PgPool,
    input: TransferStockInput,
) -> Result<StockLedgerRecord, DbError> {
    if input.from_warehouse_id == input.to_warehouse_id {
        return Err(DbError::Validation(
            "source and destination warehouses must differ".into(),
        ));
    }

    let mut tx = pool.begin().await?;
    let item = sqlx::query!(
        r#"SELECT id, standard_unit_cost FROM inventory_items WHERE id = $1"#,
        input.item_id
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| DbError::Validation(format!("item {} not found", input.item_id)))?;

    let total_value = calculate_stock_value(input.quantity, item.standard_unit_cost)
        .map_err(|e| DbError::Validation(e.to_string()))?;

    adjust_balance_in_tx(
        &mut tx,
        input.from_warehouse_id,
        input.item_id,
        -input.quantity,
    )
    .await?;
    adjust_balance_in_tx(
        &mut tx,
        input.to_warehouse_id,
        input.item_id,
        input.quantity,
    )
    .await?;

    let rec = sqlx::query_as!(
        StockLedgerRecord,
        r#"
        INSERT INTO inventory_stock_ledger (
            item_id, movement_kind, from_warehouse_id, to_warehouse_id,
            quantity, unit_cost, total_value, notes, actor_id, trace_id
        )
        VALUES ($1, 'transfer', $2, $3, $4, $5, $6, $7, $8, $9)
        RETURNING
            id, item_id, movement_kind, from_warehouse_id, to_warehouse_id,
            quantity, unit_cost, total_value, serialized_device_id, subscription_id,
            journal_entry_id, notes, actor_id, trace_id, created_at
        "#,
        input.item_id,
        input.from_warehouse_id,
        input.to_warehouse_id,
        input.quantity,
        item.standard_unit_cost,
        total_value,
        input.notes,
        input.actor_id,
        input.trace_id,
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(map_pg_err)?;

    tx.commit().await?;
    Ok(rec)
}

pub async fn consume_consumable_stock(
    pool: &PgPool,
    input: ConsumeStockInput,
) -> Result<StockLedgerRecord, DbError> {
    let mut tx = pool.begin().await?;
    let item = sqlx::query!(
        r#"SELECT id, sku, standard_unit_cost FROM inventory_items WHERE id = $1"#,
        input.item_id
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| DbError::Validation(format!("item {} not found", input.item_id)))?;

    let total_value = calculate_stock_value(input.quantity, item.standard_unit_cost)
        .map_err(|e| DbError::Validation(e.to_string()))?;

    adjust_balance_in_tx(&mut tx, input.warehouse_id, input.item_id, -input.quantity).await?;

    let ref_id = Uuid::new_v4();
    let journal_id = post_inventory_journal_in_tx(
        &mut tx,
        "inventory_consumed",
        ref_id,
        COA_INSTALLATION_COGS,
        COA_INVENTORY,
        total_value,
        &format!("Consumed {} qty {}", item.sku, input.quantity),
        &format!("inv-cons:{ref_id}"),
    )
    .await?;

    let rec = sqlx::query_as!(
        StockLedgerRecord,
        r#"
        INSERT INTO inventory_stock_ledger (
            item_id, movement_kind, from_warehouse_id, to_warehouse_id,
            quantity, unit_cost, total_value, subscription_id, journal_entry_id,
            notes, actor_id, trace_id
        )
        VALUES ($1, 'consume', $2, NULL, $3, $4, $5, $6, $7, $8, $9, $10)
        RETURNING
            id, item_id, movement_kind, from_warehouse_id, to_warehouse_id,
            quantity, unit_cost, total_value, serialized_device_id, subscription_id,
            journal_entry_id, notes, actor_id, trace_id, created_at
        "#,
        input.item_id,
        input.warehouse_id,
        input.quantity,
        item.standard_unit_cost,
        total_value,
        input.subscription_id,
        journal_id,
        input.notes,
        input.actor_id,
        input.trace_id,
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(map_pg_err)?;

    tx.commit().await?;
    Ok(rec)
}

pub async fn register_serialized_device(
    pool: &PgPool,
    input: RegisterSerializedDeviceInput,
) -> Result<SerializedDeviceRecord, DbError> {
    let sn = normalize_serial_number(&input.serial_number)
        .map_err(|e| DbError::Validation(e.to_string()))?;
    let mac = match input.mac_address.as_deref() {
        Some(raw) if !raw.trim().is_empty() => {
            Some(normalize_mac_address(raw).map_err(|e| DbError::Validation(e.to_string()))?)
        }
        _ => None,
    };
    let ownership = input.ownership.unwrap_or(CpeOwnership::Loaned);

    let mut tx = pool.begin().await?;
    let item = sqlx::query!(
        r#"SELECT id, sku, item_kind, standard_unit_cost FROM inventory_items WHERE id = $1"#,
        input.item_id
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| DbError::Validation(format!("item {} not found", input.item_id)))?;

    if item.item_kind != "serialized" {
        return Err(DbError::Validation(
            "item_kind must be 'serialized' for SN/MAC tracking".into(),
        ));
    }

    let unit_cost = input.unit_cost.unwrap_or(item.standard_unit_cost);
    let device = sqlx::query_as!(
        SerializedDeviceRecord,
        r#"
        INSERT INTO serialized_devices (
            item_id, serial_number, mac_address, status, ownership,
            unit_cost, current_warehouse_id, notes
        )
        VALUES ($1, $2, $3, 'in_warehouse', $4, $5, $6, $7)
        RETURNING
            id, item_id, serial_number, mac_address, status, ownership, unit_cost,
            current_warehouse_id, assigned_technician_id, subscription_id, notes,
            created_at, updated_at
        "#,
        input.item_id,
        sn,
        mac,
        ownership.as_str(),
        unit_cost,
        input.warehouse_id,
        input.notes,
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(map_pg_err)?;

    adjust_balance_in_tx(&mut tx, input.warehouse_id, input.item_id, Decimal::ONE).await?;

    let journal_id = post_inventory_journal_in_tx(
        &mut tx,
        "inventory_inbound",
        device.id,
        COA_INVENTORY,
        COA_INVENTORY_GRNI,
        unit_cost,
        &format!("Inbound CPE {} SN {}", item.sku, device.serial_number),
        &format!("cpe-in:{}", device.id),
    )
    .await?;

    sqlx::query!(
        r#"
        INSERT INTO inventory_stock_ledger (
            item_id, movement_kind, from_warehouse_id, to_warehouse_id,
            quantity, unit_cost, total_value, serialized_device_id, journal_entry_id,
            notes, actor_id, trace_id
        )
        VALUES ($1, 'inbound', NULL, $2, 1, $3, $3, $4, $5, $6, $7, $8)
        "#,
        input.item_id,
        input.warehouse_id,
        unit_cost,
        device.id,
        journal_id,
        input.notes,
        input.actor_id,
        input.trace_id,
    )
    .execute(&mut *tx)
    .await
    .map_err(map_pg_err)?;

    sqlx::query!(
        r#"
        INSERT INTO serialized_device_history (
            device_id, from_status, to_status, from_warehouse_id, to_warehouse_id,
            notes, actor_id, trace_id
        )
        VALUES ($1, NULL, 'in_warehouse', NULL, $2, $3, $4, $5)
        "#,
        device.id,
        input.warehouse_id,
        input.notes,
        input.actor_id,
        input.trace_id,
    )
    .execute(&mut *tx)
    .await
    .map_err(map_pg_err)?;

    tx.commit().await?;
    Ok(device)
}

pub async fn transition_serialized_device(
    pool: &PgPool,
    device_id: Uuid,
    input: TransitionSerializedDeviceInput,
) -> Result<SerializedDeviceRecord, DbError> {
    let mut tx = pool.begin().await?;
    let cur = sqlx::query_as!(
        SerializedDeviceRecord,
        r#"
        SELECT
            id, item_id, serial_number, mac_address, status, ownership, unit_cost,
            current_warehouse_id, assigned_technician_id, subscription_id, notes,
            created_at, updated_at
        FROM serialized_devices
        WHERE id = $1
        FOR UPDATE
        "#,
        device_id
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| DbError::Validation(format!("serialized device {device_id} not found")))?;

    let from_status =
        CpeStatus::parse(&cur.status).map_err(|e| DbError::Validation(e.to_string()))?;
    validate_cpe_transition(
        from_status,
        input.to_status,
        input.subscription_id.is_some(),
    )
    .map_err(|e| DbError::Validation(e.to_string()))?;

    let new_ownership = input
        .ownership
        .map(|o| o.as_str().to_string())
        .unwrap_or_else(|| cur.ownership.clone());

    let (new_wh, new_tech, new_sub, movement_kind) = match input.to_status {
        CpeStatus::InWarehouse => (
            input.target_warehouse_id.or(cur.current_warehouse_id),
            None,
            None,
            "return",
        ),
        CpeStatus::Reserved => (
            input.target_warehouse_id.or(cur.current_warehouse_id),
            input.technician_id.or(cur.assigned_technician_id),
            input.subscription_id,
            "transfer",
        ),
        CpeStatus::WithTechnician => (
            input.target_warehouse_id, // optional van_stock warehouse
            input.technician_id.or(cur.assigned_technician_id),
            input.subscription_id.or(cur.subscription_id),
            "issue_to_tech",
        ),
        CpeStatus::Installed => (
            None,
            input.technician_id.or(cur.assigned_technician_id),
            input.subscription_id,
            "consume",
        ),
        CpeStatus::PulledReturned => (
            input.target_warehouse_id,
            input.technician_id.or(cur.assigned_technician_id),
            None,
            "return",
        ),
        CpeStatus::Rma => (input.target_warehouse_id, None, None, "rma"),
        CpeStatus::Scrap => (None, None, None, "scrap"),
    };

    // Update warehouse balances when warehouse location changes
    if cur.current_warehouse_id != new_wh {
        if let Some(old_wh) = cur.current_warehouse_id {
            adjust_balance_in_tx(&mut tx, old_wh, cur.item_id, -Decimal::ONE).await?;
        }
        if let Some(dest_wh) = new_wh {
            adjust_balance_in_tx(&mut tx, dest_wh, cur.item_id, Decimal::ONE).await?;
        }
    }

    // ACC-01 sub-ledger journal for value-impacting transitions (purchased install or scrap)
    let journal_id = if input.to_status == CpeStatus::Installed && new_ownership == "purchased" {
        post_inventory_journal_in_tx(
            &mut tx,
            "inventory_consumed",
            cur.id,
            COA_INSTALLATION_COGS,
            COA_INVENTORY,
            cur.unit_cost,
            &format!("Purchased CPE installed SN {}", cur.serial_number),
            &format!("cpe-inst:{}:{}", cur.id, input.trace_id),
        )
        .await?
    } else if input.to_status == CpeStatus::Scrap {
        post_inventory_journal_in_tx(
            &mut tx,
            "inventory_scrap",
            cur.id,
            COA_INVENTORY_SCRAP_EXPENSE,
            COA_INVENTORY,
            cur.unit_cost,
            &format!("CPE scrapped SN {}", cur.serial_number),
            &format!("cpe-scrap:{}:{}", cur.id, input.trace_id),
        )
        .await?
    } else {
        None
    };

    let updated = sqlx::query_as!(
        SerializedDeviceRecord,
        r#"
        UPDATE serialized_devices
        SET status = $2,
            ownership = $3,
            current_warehouse_id = $4,
            assigned_technician_id = $5,
            subscription_id = $6,
            notes = COALESCE($7, notes),
            updated_at = NOW()
        WHERE id = $1
        RETURNING
            id, item_id, serial_number, mac_address, status, ownership, unit_cost,
            current_warehouse_id, assigned_technician_id, subscription_id, notes,
            created_at, updated_at
        "#,
        cur.id,
        input.to_status.as_str(),
        new_ownership,
        new_wh,
        new_tech,
        new_sub,
        input.notes,
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(map_pg_err)?;

    sqlx::query!(
        r#"
        INSERT INTO inventory_stock_ledger (
            item_id, movement_kind, from_warehouse_id, to_warehouse_id,
            quantity, unit_cost, total_value, serialized_device_id, subscription_id,
            journal_entry_id, notes, actor_id, trace_id
        )
        VALUES ($1, $2, $3, $4, 1, $5, $5, $6, $7, $8, $9, $10, $11)
        "#,
        cur.item_id,
        movement_kind,
        cur.current_warehouse_id,
        new_wh,
        cur.unit_cost,
        cur.id,
        new_sub,
        journal_id,
        input.notes,
        input.actor_id,
        input.trace_id,
    )
    .execute(&mut *tx)
    .await
    .map_err(map_pg_err)?;

    sqlx::query!(
        r#"
        INSERT INTO serialized_device_history (
            device_id, from_status, to_status, from_warehouse_id, to_warehouse_id,
            from_subscription_id, to_subscription_id, technician_id, notes, actor_id, trace_id
        )
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)
        "#,
        cur.id,
        cur.status,
        input.to_status.as_str(),
        cur.current_warehouse_id,
        new_wh,
        cur.subscription_id,
        new_sub,
        new_tech,
        input.notes,
        input.actor_id,
        input.trace_id,
    )
    .execute(&mut *tx)
    .await
    .map_err(map_pg_err)?;

    tx.commit().await?;
    Ok(updated)
}

pub async fn list_stock_balances(
    pool: &PgPool,
    warehouse_id: Option<Uuid>,
) -> Result<Vec<StockBalanceRecord>, DbError> {
    let rows = sqlx::query_as!(
        StockBalanceRecord,
        r#"
        SELECT
            b.warehouse_id,
            w.code AS warehouse_code,
            w.warehouse_kind,
            b.item_id,
            i.sku,
            i.name AS item_name,
            i.uom,
            b.quantity_on_hand,
            b.updated_at
        FROM inventory_balances b
        JOIN inventory_warehouses w ON w.id = b.warehouse_id
        JOIN inventory_items i ON i.id = b.item_id
        WHERE ($1::uuid IS NULL OR b.warehouse_id = $1)
        ORDER BY w.code ASC, i.sku ASC
        "#,
        warehouse_id,
    )
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

pub async fn list_stock_ledger(
    pool: &PgPool,
    item_id: Option<Uuid>,
    limit: i64,
) -> Result<Vec<StockLedgerRecord>, DbError> {
    let capped = limit.clamp(1, 500);
    let rows = sqlx::query_as!(
        StockLedgerRecord,
        r#"
        SELECT
            id, item_id, movement_kind, from_warehouse_id, to_warehouse_id,
            quantity, unit_cost, total_value, serialized_device_id, subscription_id,
            journal_entry_id, notes, actor_id, trace_id, created_at
        FROM inventory_stock_ledger
        WHERE ($1::uuid IS NULL OR item_id = $1)
        ORDER BY created_at DESC
        LIMIT $2
        "#,
        item_id,
        capped,
    )
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

pub async fn list_serialized_devices(
    pool: &PgPool,
    status: Option<&str>,
    subscription_id: Option<Uuid>,
    warehouse_id: Option<Uuid>,
) -> Result<Vec<SerializedDeviceRecord>, DbError> {
    let rows = sqlx::query_as!(
        SerializedDeviceRecord,
        r#"
        SELECT
            id, item_id, serial_number, mac_address, status, ownership, unit_cost,
            current_warehouse_id, assigned_technician_id, subscription_id, notes,
            created_at, updated_at
        FROM serialized_devices
        WHERE ($1::text IS NULL OR status = $1)
          AND ($2::uuid IS NULL OR subscription_id = $2)
          AND ($3::uuid IS NULL OR current_warehouse_id = $3)
        ORDER BY created_at DESC
        LIMIT 200
        "#,
        status,
        subscription_id,
        warehouse_id,
    )
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

pub async fn list_serialized_device_history(
    pool: &PgPool,
    device_id: Uuid,
) -> Result<Vec<SerializedDeviceHistoryRecord>, DbError> {
    let rows = sqlx::query_as!(
        SerializedDeviceHistoryRecord,
        r#"
        SELECT
            id, device_id, from_status, to_status, from_warehouse_id, to_warehouse_id,
            from_subscription_id, to_subscription_id, technician_id, notes, actor_id,
            trace_id, created_at
        FROM serialized_device_history
        WHERE device_id = $1
        ORDER BY created_at ASC
        "#,
        device_id,
    )
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    fn dec(s: &str) -> Decimal {
        Decimal::from_str(s).expect("valid decimal")
    }

    async fn seed_subscription(pool: &PgPool, suffix: &str) -> (Uuid, Uuid) {
        let branch_id: Uuid = sqlx::query_scalar!(
            "INSERT INTO branches (code, name) VALUES ($1, $2) RETURNING id",
            format!("INV-B-{suffix}"),
            format!("Branch Inv {suffix}"),
        )
        .fetch_one(pool)
        .await
        .expect("branch");
        let pkg_id: Uuid = sqlx::query_scalar!(
            "INSERT INTO service_packages (code, name, download_mbps, upload_mbps, otc_amount, mrc_amount, sla_tier, radius_profile)
             VALUES ($1, 'Fiber 50', 50, 50, 0, 300000, 'silver', 'prof-50') RETURNING id",
            format!("INV-P-{suffix}"),
        )
        .fetch_one(pool)
        .await
        .expect("pkg");
        let cust_id: Uuid = sqlx::query_scalar!(
            "INSERT INTO customers (customer_code, customer_type, full_name, phone, billing_address)
             VALUES ($1, 'residential', 'Inv Customer', '0812555000', 'Medan') RETURNING id",
            format!("INV-C-{suffix}"),
        )
        .fetch_one(pool)
        .await
        .expect("cust");
        let loc_id: Uuid = sqlx::query_scalar!(
            "INSERT INTO customer_service_locations (customer_id, branch_id, site_label, installation_address)
             VALUES ($1, $2, 'Home', 'Medan') RETURNING id",
            cust_id,
            branch_id,
        )
        .fetch_one(pool)
        .await
        .expect("loc");
        let sub_id: Uuid = sqlx::query_scalar!(
            "INSERT INTO subscriptions (subscription_code, customer_id, service_location_id, package_id, status)
             VALUES ($1, $2, $3, $4, 'active') RETURNING id",
            format!("INV-S-{suffix}"),
            cust_id,
            loc_id,
            pkg_id,
        )
        .fetch_one(pool)
        .await
        .expect("sub");
        (branch_id, sub_id)
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn serialized_cpe_lifecycle_1_to_n_history_anti_duplicate_and_scrap_journal(
        pool: PgPool,
    ) {
        let (branch_id, sub_id) = seed_subscription(&pool, "CPE1").await;

        let wh_central = create_warehouse(
            &pool,
            CreateWarehouseInput {
                code: "WH-PUSAT".into(),
                name: "Gudang Pusat".into(),
                warehouse_kind: WarehouseKind::Central,
                branch_id: Some(branch_id),
                technician_user_id: None,
            },
        )
        .await
        .expect("wh central");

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
}
