use chrono::{DateTime, Duration, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{PgPool, Postgres, Transaction};
use telcore_core::{
    calculate_stock_value, normalize_serial_number, validate_attachment_key, validate_gps_checkin,
    validate_optical_attenuation_dbm, validate_work_order_transition, SubscriptionStatus,
    WorkOrderKind, WorkOrderStatus, COA_INSTALLATION_COGS, COA_INVENTORY,
};
use uuid::Uuid;

use crate::catalog::{CatalogRepo, TransitionSubscriptionInput};
use crate::DbError;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkOrderRecord {
    pub id: Uuid,
    pub wo_number: String,
    pub wo_kind: String,
    pub status: String,
    pub branch_id: Option<Uuid>,
    pub ticket_id: Option<Uuid>,
    pub subscription_id: Uuid,
    pub assigned_technician_id: Uuid,
    pub team_id: Option<Uuid>,
    pub scheduled_at: DateTime<Utc>,
    pub accepted_at: Option<DateTime<Utc>>,
    pub checked_in_at: Option<DateTime<Utc>>,
    pub checkin_latitude: Option<f64>,
    pub checkin_longitude: Option<f64>,
    pub optical_rx_dbm: Option<Decimal>,
    pub optical_signal_quality: Option<String>,
    pub installed_device_id: Option<Uuid>,
    pub replaced_device_id: Option<Uuid>,
    pub odp_id: Option<Uuid>,
    pub odp_port_number: Option<i32>,
    pub first_invoice_id: Option<Uuid>,
    pub baa_signer_name: Option<String>,
    pub baa_signature_data: Option<String>,
    pub installation_photo_keys: Vec<String>,
    pub notes: Option<String>,
    pub completed_at: Option<DateTime<Utc>>,
    pub created_by: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CreateWorkOrderInput {
    pub wo_kind: WorkOrderKind,
    pub branch_id: Option<Uuid>,
    pub ticket_id: Option<Uuid>,
    pub subscription_id: Uuid,
    pub assigned_technician_id: Uuid,
    pub team_id: Option<Uuid>,
    pub scheduled_at: DateTime<Utc>,
    pub notes: Option<String>,
    pub created_by: Option<Uuid>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CheckinWorkOrderInput {
    pub latitude: f64,
    pub longitude: f64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct MaterialUsageInput {
    pub warehouse_id: Uuid,
    pub item_id: Uuid,
    pub quantity: Decimal,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CompletePsbWorkOrderInput {
    pub cpe_serial_number: String,
    pub odp_id: Uuid,
    pub odp_port_number: i32,
    pub optical_rx_dbm: Decimal,
    #[serde(default)]
    pub materials: Vec<MaterialUsageInput>,
    #[serde(default)]
    pub installation_photo_keys: Vec<String>,
    pub baa_signer_name: String,
    pub baa_signature_data: String,
    pub notes: Option<String>,
    pub actor_id: Option<Uuid>,
    pub trace_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PsbCompletionOutcome {
    pub work_order: WorkOrderRecord,
    pub subscription_status: String,
    pub installed_device_id: Uuid,
    pub installed_serial_number: String,
    pub odp_assignment_id: Uuid,
    pub first_invoice_id: Uuid,
    pub first_invoice_number: String,
    pub first_invoice_total: Decimal,
    pub provisioning_outbox_id: Uuid,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CompleteIncidentReplacementInput {
    pub old_cpe_serial_number: String,
    pub new_cpe_serial_number: String,
    pub optical_rx_dbm: Decimal,
    #[serde(default)]
    pub materials: Vec<MaterialUsageInput>,
    #[serde(default)]
    pub installation_photo_keys: Vec<String>,
    pub notes: Option<String>,
    pub actor_id: Option<Uuid>,
    pub trace_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IncidentReplacementOutcome {
    pub work_order: WorkOrderRecord,
    pub old_device_id: Uuid,
    pub old_device_status: String,
    pub new_device_id: Uuid,
    pub new_device_status: String,
    pub provisioning_outbox_id: Uuid,
}

fn map_pg_err(err: sqlx::Error) -> DbError {
    if let sqlx::Error::Database(db_err) = &err {
        if let Some(code) = db_err.code() {
            if code == "23505" {
                return DbError::Conflict(db_err.message().to_string());
            }
            if code == "23503" || code == "23514" || code == "P0001" {
                return DbError::Validation(db_err.message().to_string());
            }
        }
    }
    DbError::Sqlx(err)
}

async fn deduct_materials_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    work_order_id: Uuid,
    subscription_id: Uuid,
    materials: &[MaterialUsageInput],
    actor_id: Option<Uuid>,
    trace_id: &str,
) -> Result<(), DbError> {
    for (idx, m) in materials.iter().enumerate() {
        if m.quantity <= Decimal::ZERO {
            return Err(DbError::Validation(
                "material quantity must be positive".into(),
            ));
        }
        let item = sqlx::query!(
            r#"SELECT id, sku, standard_unit_cost FROM inventory_items WHERE id = $1"#,
            m.item_id
        )
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(|| DbError::Validation("material item not found".into()))?;

        let avail: Option<Decimal> = sqlx::query_scalar!(
            r#"
            SELECT quantity_on_hand
            FROM inventory_balances
            WHERE warehouse_id = $1 AND item_id = $2
            FOR UPDATE
            "#,
            m.warehouse_id,
            m.item_id,
        )
        .fetch_optional(&mut **tx)
        .await?;

        let on_hand = avail.unwrap_or(Decimal::ZERO);
        if on_hand < m.quantity {
            return Err(DbError::Validation(format!(
                "insufficient van/warehouse stock for SKU {}: available {on_hand}, required {}",
                item.sku, m.quantity
            )));
        }

        sqlx::query!(
            r#"
            UPDATE inventory_balances
            SET quantity_on_hand = quantity_on_hand - $3,
                updated_at = NOW()
            WHERE warehouse_id = $1 AND item_id = $2
            "#,
            m.warehouse_id,
            m.item_id,
            m.quantity,
        )
        .execute(&mut **tx)
        .await
        .map_err(map_pg_err)?;

        let total_value = calculate_stock_value(m.quantity, item.standard_unit_cost)
            .map_err(|e| DbError::Validation(e.to_string()))?;

        let journal_id = if total_value > Decimal::ZERO {
            let entry_number = format!(
                "JE-FS-{}",
                Uuid::new_v4().simple().to_string()[..10].to_ascii_uppercase()
            );
            let desc = format!(
                "Field WO material consumption SKU {} qty {}",
                item.sku, m.quantity
            );
            let idemp = format!("fs-mat-{work_order_id}-{idx}");
            let jid: Uuid = sqlx::query_scalar!(
                r#"
                INSERT INTO journal_entries (
                    entry_number, entry_date, reference_type, reference_id,
                    currency, description, total_debit, total_credit, idempotency_key
                )
                VALUES ($1, CURRENT_DATE, 'inventory_consumed', $2, 'IDR', $3, $4, $4, $5)
                RETURNING id
                "#,
                entry_number,
                work_order_id,
                desc,
                total_value,
                idemp,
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
                jid,
                COA_INSTALLATION_COGS,
                COA_INVENTORY,
                total_value,
                desc,
            )
            .execute(&mut **tx)
            .await
            .map_err(map_pg_err)?;
            Some(jid)
        } else {
            None
        };

        let ledger_id: Uuid = sqlx::query_scalar!(
            r#"
            INSERT INTO inventory_stock_ledger (
                item_id, movement_kind, from_warehouse_id, quantity, unit_cost,
                total_value, subscription_id, journal_entry_id, notes, actor_id, trace_id
            )
            VALUES ($1, 'consume', $2, $3, $4, $5, $6, $7, $8, $9, $10)
            RETURNING id
            "#,
            m.item_id,
            m.warehouse_id,
            m.quantity,
            item.standard_unit_cost,
            total_value,
            subscription_id,
            journal_id,
            format!("Consumed during field WO {work_order_id}"),
            actor_id,
            trace_id,
        )
        .fetch_one(&mut **tx)
        .await
        .map_err(map_pg_err)?;

        sqlx::query!(
            r#"
            INSERT INTO work_order_material_usages (work_order_id, warehouse_id, item_id, quantity, stock_ledger_id)
            VALUES ($1, $2, $3, $4, $5)
            "#,
            work_order_id,
            m.warehouse_id,
            m.item_id,
            m.quantity,
            ledger_id,
        )
        .execute(&mut **tx)
        .await
        .map_err(map_pg_err)?;
    }
    Ok(())
}

pub async fn create_work_order(
    pool: &PgPool,
    input: CreateWorkOrderInput,
) -> Result<WorkOrderRecord, DbError> {
    let prefix = match input.wo_kind {
        WorkOrderKind::PsbInstallation => "WO-PSB",
        WorkOrderKind::IncidentRepair => "WO-INC",
        WorkOrderKind::Relocation => "WO-REL",
        WorkOrderKind::Dismantle => "WO-DSM",
    };
    let wo_number = format!(
        "{prefix}-{}-{}",
        Utc::now().format("%Y%m%d"),
        Uuid::new_v4().simple().to_string()[..8].to_ascii_uppercase()
    );

    sqlx::query_as!(
        WorkOrderRecord,
        r#"
        INSERT INTO field_work_orders (
            wo_number, wo_kind, status, branch_id, ticket_id, subscription_id,
            assigned_technician_id, team_id, scheduled_at, notes, created_by
        )
        VALUES ($1, $2, 'assigned', $3, $4, $5, $6, $7, $8, $9, $10)
        RETURNING
            id, wo_number, wo_kind, status, branch_id, ticket_id, subscription_id,
            assigned_technician_id, team_id, scheduled_at, accepted_at, checked_in_at,
            checkin_latitude, checkin_longitude, optical_rx_dbm, optical_signal_quality,
            installed_device_id, replaced_device_id, odp_id, odp_port_number,
            first_invoice_id, baa_signer_name, baa_signature_data,
            installation_photo_keys, notes, completed_at, created_by, created_at, updated_at
        "#,
        wo_number,
        input.wo_kind.as_str(),
        input.branch_id,
        input.ticket_id,
        input.subscription_id,
        input.assigned_technician_id,
        input.team_id,
        input.scheduled_at,
        input.notes,
        input.created_by,
    )
    .fetch_one(pool)
    .await
    .map_err(map_pg_err)
}

pub async fn list_work_orders(
    pool: &PgPool,
    status: Option<&str>,
    wo_kind: Option<&str>,
    technician_scope_id: Option<Uuid>,
    team_scope_id: Option<Uuid>,
) -> Result<Vec<WorkOrderRecord>, DbError> {
    sqlx::query_as!(
        WorkOrderRecord,
        r#"
        SELECT
            id, wo_number, wo_kind, status, branch_id, ticket_id, subscription_id,
            assigned_technician_id, team_id, scheduled_at, accepted_at, checked_in_at,
            checkin_latitude, checkin_longitude, optical_rx_dbm, optical_signal_quality,
            installed_device_id, replaced_device_id, odp_id, odp_port_number,
            first_invoice_id, baa_signer_name, baa_signature_data,
            installation_photo_keys, notes, completed_at, created_by, created_at, updated_at
        FROM field_work_orders
        WHERE ($1::text IS NULL OR status = $1)
          AND ($2::text IS NULL OR wo_kind = $2)
          AND (
              $3::uuid IS NULL
              OR assigned_technician_id = $3
              OR ($4::uuid IS NOT NULL AND team_id = $4)
          )
        ORDER BY scheduled_at ASC, created_at DESC
        "#,
        status,
        wo_kind,
        technician_scope_id,
        team_scope_id,
    )
    .fetch_all(pool)
    .await
    .map_err(DbError::from)
}

pub async fn accept_work_order(
    pool: &PgPool,
    wo_id: Uuid,
    actor_id: Option<Uuid>,
) -> Result<WorkOrderRecord, DbError> {
    let mut tx = pool.begin().await?;
    let cur = sqlx::query!(
        r#"SELECT id, status, assigned_technician_id FROM field_work_orders WHERE id = $1 FOR UPDATE"#,
        wo_id
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| DbError::Validation("work order not found".into()))?;

    let from =
        WorkOrderStatus::parse(&cur.status).map_err(|e| DbError::Validation(e.to_string()))?;
    validate_work_order_transition(from, WorkOrderStatus::Accepted)
        .map_err(|e| DbError::Validation(e.to_string()))?;

    let _ = actor_id;
    let updated = sqlx::query_as!(
        WorkOrderRecord,
        r#"
        UPDATE field_work_orders
        SET status = 'accepted',
            accepted_at = NOW(),
            updated_at = NOW()
        WHERE id = $1
        RETURNING
            id, wo_number, wo_kind, status, branch_id, ticket_id, subscription_id,
            assigned_technician_id, team_id, scheduled_at, accepted_at, checked_in_at,
            checkin_latitude, checkin_longitude, optical_rx_dbm, optical_signal_quality,
            installed_device_id, replaced_device_id, odp_id, odp_port_number,
            first_invoice_id, baa_signer_name, baa_signature_data,
            installation_photo_keys, notes, completed_at, created_by, created_at, updated_at
        "#,
        wo_id,
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(map_pg_err)?;

    tx.commit().await?;
    Ok(updated)
}

pub async fn checkin_work_order(
    pool: &PgPool,
    wo_id: Uuid,
    input: CheckinWorkOrderInput,
) -> Result<WorkOrderRecord, DbError> {
    validate_gps_checkin(input.latitude, input.longitude)
        .map_err(|e| DbError::Validation(e.to_string()))?;

    let mut tx = pool.begin().await?;
    let cur = sqlx::query!(
        r#"SELECT id, status FROM field_work_orders WHERE id = $1 FOR UPDATE"#,
        wo_id
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| DbError::Validation("work order not found".into()))?;

    let from =
        WorkOrderStatus::parse(&cur.status).map_err(|e| DbError::Validation(e.to_string()))?;
    validate_work_order_transition(from, WorkOrderStatus::CheckedIn)
        .map_err(|e| DbError::Validation(e.to_string()))?;

    let updated = sqlx::query_as!(
        WorkOrderRecord,
        r#"
        UPDATE field_work_orders
        SET status = 'checked_in',
            checked_in_at = NOW(),
            checkin_latitude = $2,
            checkin_longitude = $3,
            updated_at = NOW()
        WHERE id = $1
        RETURNING
            id, wo_number, wo_kind, status, branch_id, ticket_id, subscription_id,
            assigned_technician_id, team_id, scheduled_at, accepted_at, checked_in_at,
            checkin_latitude, checkin_longitude, optical_rx_dbm, optical_signal_quality,
            installed_device_id, replaced_device_id, odp_id, odp_port_number,
            first_invoice_id, baa_signer_name, baa_signature_data,
            installation_photo_keys, notes, completed_at, created_by, created_at, updated_at
        "#,
        wo_id,
        input.latitude,
        input.longitude,
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(map_pg_err)?;

    tx.commit().await?;
    Ok(updated)
}

/// End-to-End ACID Order-to-Activate orchestration for PSB installation Work Orders:
/// 1. Bind CPE SN to subscription (`installed` + immutable history)
/// 2. Deduct consumable materials (dropcore, etc.) from van/warehouse stock + ACC-01 journals
/// 3. Mark ODP port (`subscription_odp_assignments` with DB anti-race & capacity checks)
/// 4. Activate subscription (`pending_install -> active`)
/// 5. Issue first invoice (`otc + mrc - discount`)
/// 6. Publish `telcore.provisioning.activate` event to NATS outbox
/// 7. Mark Work Order `completed` with optical Rx, installation photos, and BAA digital signature.
pub async fn complete_psb_work_order(
    pool: &PgPool,
    wo_id: Uuid,
    input: CompletePsbWorkOrderInput,
) -> Result<PsbCompletionOutcome, DbError> {
    let quality = validate_optical_attenuation_dbm(input.optical_rx_dbm)
        .map_err(|e| DbError::Validation(e.to_string()))?;
    let sn = normalize_serial_number(&input.cpe_serial_number)
        .map_err(|e| DbError::Validation(e.to_string()))?;
    let signer = input.baa_signer_name.trim();
    if signer.is_empty() || input.baa_signature_data.trim().is_empty() {
        return Err(DbError::Validation(
            "baa_signer_name and baa_signature_data are required".into(),
        ));
    }
    let mut validated_photos = Vec::with_capacity(input.installation_photo_keys.len());
    for key in &input.installation_photo_keys {
        validated_photos
            .push(validate_attachment_key(key).map_err(|e| DbError::Validation(e.to_string()))?);
    }

    let mut tx = pool.begin().await?;

    let wo = sqlx::query!(
        r#"
        SELECT id, wo_number, wo_kind, status, subscription_id, assigned_technician_id
        FROM field_work_orders
        WHERE id = $1
        FOR UPDATE
        "#,
        wo_id
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| DbError::Validation("work order not found".into()))?;

    if wo.wo_kind != "psb_installation" {
        return Err(DbError::Validation(
            "complete_psb_work_order requires wo_kind = 'psb_installation'".into(),
        ));
    }
    let from =
        WorkOrderStatus::parse(&wo.status).map_err(|e| DbError::Validation(e.to_string()))?;
    validate_work_order_transition(from, WorkOrderStatus::Completed)
        .map_err(|e| DbError::Validation(e.to_string()))?;

    // 1. Bind CPE SN to subscription
    let dev = sqlx::query!(
        r#"
        SELECT id, item_id, serial_number, mac_address, status, current_warehouse_id
        FROM serialized_devices
        WHERE serial_number = $1
        FOR UPDATE
        "#,
        sn
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| DbError::Validation(format!("CPE serial number not found: {sn}")))?;

    if !matches!(
        dev.status.as_str(),
        "in_warehouse" | "reserved" | "with_technician"
    ) {
        return Err(DbError::Conflict(format!(
            "CPE {sn} cannot be installed from status '{}'",
            dev.status
        )));
    }

    if let Some(wh_id) = dev.current_warehouse_id {
        sqlx::query!(
            r#"
            UPDATE inventory_balances
            SET quantity_on_hand = GREATEST(quantity_on_hand - 1, 0),
                updated_at = NOW()
            WHERE warehouse_id = $1 AND item_id = $2
            "#,
            wh_id,
            dev.item_id,
        )
        .execute(&mut *tx)
        .await
        .map_err(map_pg_err)?;
    }

    sqlx::query!(
        r#"
        UPDATE serialized_devices
        SET status = 'installed',
            current_warehouse_id = NULL,
            subscription_id = $2,
            assigned_technician_id = $3,
            updated_at = NOW()
        WHERE id = $1
        "#,
        dev.id,
        wo.subscription_id,
        wo.assigned_technician_id,
    )
    .execute(&mut *tx)
    .await
    .map_err(map_pg_err)?;

    sqlx::query!(
        r#"
        INSERT INTO serialized_device_history (
            device_id, from_status, to_status, from_warehouse_id,
            to_subscription_id, technician_id, notes, actor_id, trace_id
        )
        VALUES ($1, $2, 'installed', $3, $4, $5, $6, $7, $8)
        "#,
        dev.id,
        dev.status,
        dev.current_warehouse_id,
        wo.subscription_id,
        wo.assigned_technician_id,
        format!("Installed via PSB {}", wo.wo_number),
        input.actor_id,
        input.trace_id,
    )
    .execute(&mut *tx)
    .await
    .map_err(map_pg_err)?;

    // 2. Deduct consumables (dropcore, connectors, etc.) + ACC-01 journals
    deduct_materials_in_tx(
        &mut tx,
        wo.id,
        wo.subscription_id,
        &input.materials,
        input.actor_id,
        &input.trace_id,
    )
    .await?;

    // 3. Assign ODP port (DB triggers enforce port capacity & anti-race)
    let odp_assignment_id: Uuid = sqlx::query_scalar!(
        r#"
        INSERT INTO subscription_odp_assignments (subscription_id, odp_id, port_number, onu_serial, status)
        VALUES ($1, $2, $3, $4, 'active')
        RETURNING id
        "#,
        wo.subscription_id,
        input.odp_id,
        input.odp_port_number,
        dev.serial_number,
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(map_pg_err)?;

    // 4. Activate subscription
    let sub_info = sqlx::query!(
        r#"
        SELECT
            s.id, s.customer_id, s.status, s.discount_amount,
            p.name AS package_name, p.currency, p.otc_amount, p.mrc_amount, p.radius_profile
        FROM subscriptions s
        JOIN service_packages p ON p.id = s.package_id
        WHERE s.id = $1
        FOR UPDATE OF s
        "#,
        wo.subscription_id
    )
    .fetch_one(&mut *tx)
    .await?;

    let final_sub_status = if sub_info.status != "active" {
        let (_, after) = CatalogRepo::transition_subscription_in_tx(
            &mut tx,
            TransitionSubscriptionInput {
                subscription_id: wo.subscription_id,
                target_status: SubscriptionStatus::Active,
                effective_date: Utc::now(),
                reason: Some(format!("Activated via PSB {}", wo.wo_number)),
                changed_by: input.actor_id,
                request_id: input.trace_id.clone(),
            },
        )
        .await?
        .ok_or_else(|| DbError::Validation("subscription not found".into()))?;
        after.status
    } else {
        sub_info.status.clone()
    };

    // 5. Issue first invoice (OTC + MRC - discount)
    let subtotal = sub_info.otc_amount + sub_info.mrc_amount;
    let total = (subtotal - sub_info.discount_amount).max(Decimal::ZERO);
    let today = Utc::now().date_naive();
    let period_end = today + Duration::days(30);
    let due_date = today + Duration::days(7);
    let inv_number = format!(
        "INV-PSB-{}-{}",
        today.format("%Y%m%d"),
        Uuid::new_v4().simple().to_string()[..8].to_ascii_uppercase()
    );
    let idemp_key = format!("psb-wo-{}", wo.id);

    let first_invoice_id: Uuid = sqlx::query_scalar!(
        r#"
        INSERT INTO invoices (
            invoice_number, subscription_id, customer_id, idempotency_key,
            billing_model, billing_cycle_type, period_start, period_end,
            issue_date, due_date, currency, subtotal_amount, discount_amount,
            total_amount, status, is_prorated, billable_days, cycle_days
        )
        VALUES (
            $1, $2, $3, $4,
            'prepaid', 'anniversary', $5, $6,
            $5, $7, $8, $9, $10,
            $11, 'issued', FALSE, 30, 30
        )
        RETURNING id
        "#,
        inv_number,
        wo.subscription_id,
        sub_info.customer_id,
        idemp_key,
        today,
        period_end,
        due_date,
        sub_info.currency,
        subtotal,
        sub_info.discount_amount,
        total,
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(map_pg_err)?;

    if sub_info.otc_amount > Decimal::ZERO {
        sqlx::query!(
            r#"
            INSERT INTO invoice_items (invoice_id, item_kind, description, quantity, unit_amount, line_amount, is_prorated)
            VALUES ($1, 'package_otc', $2, 1, $3, $3, FALSE)
            "#,
            first_invoice_id,
            format!("Biaya Instalasi (PSB) {}", sub_info.package_name),
            sub_info.otc_amount,
        )
        .execute(&mut *tx)
        .await
        .map_err(map_pg_err)?;
    }

    sqlx::query!(
        r#"
        INSERT INTO invoice_items (invoice_id, item_kind, description, quantity, unit_amount, line_amount, is_prorated)
        VALUES ($1, 'package_mrc', $2, 1, $3, $3, FALSE)
        "#,
        first_invoice_id,
        format!("Langganan Bulan Pertama {}", sub_info.package_name),
        sub_info.mrc_amount,
    )
    .execute(&mut *tx)
    .await
    .map_err(map_pg_err)?;

    // 6. Enqueue provisioning activation event to NATS outbox
    let prov_payload = json!({
        "work_order_id": wo.id,
        "wo_number": wo.wo_number,
        "subscription_id": wo.subscription_id,
        "radius_profile": sub_info.radius_profile,
        "odp_id": input.odp_id,
        "odp_port_number": input.odp_port_number,
        "cpe_device_id": dev.id,
        "cpe_serial_number": dev.serial_number,
        "cpe_mac_address": dev.mac_address,
        "optical_rx_dbm": input.optical_rx_dbm,
        "first_invoice_id": first_invoice_id,
    });
    let provisioning_outbox_id: Uuid = sqlx::query_scalar!(
        r#"
        INSERT INTO outbox_events (aggregate_type, aggregate_id, event_type, subject, trace_id, payload)
        VALUES ('subscription', $1, 'subscription.activated', 'telcore.provisioning.activate', $2, $3)
        RETURNING id
        "#,
        wo.subscription_id.to_string(),
        input.trace_id,
        prov_payload,
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(map_pg_err)?;

    // 7. Complete Work Order
    let completed_wo = sqlx::query_as!(
        WorkOrderRecord,
        r#"
        UPDATE field_work_orders
        SET status = 'completed',
            optical_rx_dbm = $2,
            optical_signal_quality = $3,
            installed_device_id = $4,
            odp_id = $5,
            odp_port_number = $6,
            first_invoice_id = $7,
            baa_signer_name = $8,
            baa_signature_data = $9,
            installation_photo_keys = $10,
            notes = COALESCE($11, notes),
            completed_at = NOW(),
            updated_at = NOW()
        WHERE id = $1
        RETURNING
            id, wo_number, wo_kind, status, branch_id, ticket_id, subscription_id,
            assigned_technician_id, team_id, scheduled_at, accepted_at, checked_in_at,
            checkin_latitude, checkin_longitude, optical_rx_dbm, optical_signal_quality,
            installed_device_id, replaced_device_id, odp_id, odp_port_number,
            first_invoice_id, baa_signer_name, baa_signature_data,
            installation_photo_keys, notes, completed_at, created_by, created_at, updated_at
        "#,
        wo.id,
        input.optical_rx_dbm,
        quality.as_str(),
        dev.id,
        input.odp_id,
        input.odp_port_number,
        first_invoice_id,
        signer,
        input.baa_signature_data.trim(),
        &validated_photos,
        input.notes,
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(map_pg_err)?;

    tx.commit().await?;

    Ok(PsbCompletionOutcome {
        work_order: completed_wo,
        subscription_status: final_sub_status,
        installed_device_id: dev.id,
        installed_serial_number: dev.serial_number,
        odp_assignment_id,
        first_invoice_id,
        first_invoice_number: inv_number,
        first_invoice_total: total,
        provisioning_outbox_id,
    })
}

/// End-to-End ACID Incident-to-Resolution ONT replacement:
/// - Old faulty ONT: `installed -> pulled_returned -> rma` (preserving full immutable history)
/// - New ONT: `in_warehouse/reserved/with_technician -> installed` bound to `subscription_id`
/// - Updates active ODP assignment `onu_serial` to the new SN
/// - Optional repair material deduction & publishes `telcore.provisioning.cpe_replaced` event.
pub async fn complete_incident_ont_replacement(
    pool: &PgPool,
    wo_id: Uuid,
    input: CompleteIncidentReplacementInput,
) -> Result<IncidentReplacementOutcome, DbError> {
    let quality = validate_optical_attenuation_dbm(input.optical_rx_dbm)
        .map_err(|e| DbError::Validation(e.to_string()))?;
    let old_sn = normalize_serial_number(&input.old_cpe_serial_number)
        .map_err(|e| DbError::Validation(e.to_string()))?;
    let new_sn = normalize_serial_number(&input.new_cpe_serial_number)
        .map_err(|e| DbError::Validation(e.to_string()))?;
    if old_sn == new_sn {
        return Err(DbError::Validation(
            "old and new CPE serial numbers must differ".into(),
        ));
    }
    let mut validated_photos = Vec::with_capacity(input.installation_photo_keys.len());
    for key in &input.installation_photo_keys {
        validated_photos
            .push(validate_attachment_key(key).map_err(|e| DbError::Validation(e.to_string()))?);
    }

    let mut tx = pool.begin().await?;
    let wo = sqlx::query!(
        r#"
        SELECT id, wo_number, wo_kind, status, subscription_id, assigned_technician_id
        FROM field_work_orders
        WHERE id = $1
        FOR UPDATE
        "#,
        wo_id
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| DbError::Validation("work order not found".into()))?;

    if wo.wo_kind != "incident_repair" {
        return Err(DbError::Validation(
            "complete_incident_ont_replacement requires wo_kind = 'incident_repair'".into(),
        ));
    }
    let from =
        WorkOrderStatus::parse(&wo.status).map_err(|e| DbError::Validation(e.to_string()))?;
    validate_work_order_transition(from, WorkOrderStatus::Completed)
        .map_err(|e| DbError::Validation(e.to_string()))?;

    // 1. Old faulty ONT: Installed -> Pulled/Returned -> RMA
    let old_dev = sqlx::query!(
        r#"
        SELECT id, serial_number, status, subscription_id
        FROM serialized_devices
        WHERE serial_number = $1
        FOR UPDATE
        "#,
        old_sn
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| DbError::Validation(format!("old CPE not found: {old_sn}")))?;

    if old_dev.status != "installed" || old_dev.subscription_id != Some(wo.subscription_id) {
        return Err(DbError::Conflict(format!(
            "old CPE {old_sn} is not currently installed on subscription {}",
            wo.subscription_id
        )));
    }

    sqlx::query!(
        r#"
        UPDATE serialized_devices
        SET status = 'rma',
            subscription_id = NULL,
            current_warehouse_id = NULL,
            assigned_technician_id = $2,
            updated_at = NOW()
        WHERE id = $1
        "#,
        old_dev.id,
        wo.assigned_technician_id,
    )
    .execute(&mut *tx)
    .await
    .map_err(map_pg_err)?;

    // Record both steps of Installed -> Pulled/Returned -> RMA in immutable history
    sqlx::query!(
        r#"
        INSERT INTO serialized_device_history (
            device_id, from_status, to_status, from_subscription_id,
            technician_id, notes, actor_id, trace_id
        )
        VALUES ($1, 'installed', 'pulled_returned', $2, $3, $4, $5, $6)
        "#,
        old_dev.id,
        wo.subscription_id,
        wo.assigned_technician_id,
        format!("Faulty ONT pulled during {}", wo.wo_number),
        input.actor_id,
        input.trace_id,
    )
    .execute(&mut *tx)
    .await
    .map_err(map_pg_err)?;

    sqlx::query!(
        r#"
        INSERT INTO serialized_device_history (
            device_id, from_status, to_status, technician_id, notes, actor_id, trace_id
        )
        VALUES ($1, 'pulled_returned', 'rma', $2, $3, $4, $5)
        "#,
        old_dev.id,
        wo.assigned_technician_id,
        format!("Faulty ONT flagged for RMA during {}", wo.wo_number),
        input.actor_id,
        input.trace_id,
    )
    .execute(&mut *tx)
    .await
    .map_err(map_pg_err)?;

    // 2. New replacement ONT -> Installed bound to subscription
    let new_dev = sqlx::query!(
        r#"
        SELECT id, item_id, serial_number, mac_address, status, current_warehouse_id
        FROM serialized_devices
        WHERE serial_number = $1
        FOR UPDATE
        "#,
        new_sn
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| DbError::Validation(format!("new CPE not found: {new_sn}")))?;

    if !matches!(
        new_dev.status.as_str(),
        "in_warehouse" | "reserved" | "with_technician"
    ) {
        return Err(DbError::Conflict(format!(
            "new CPE {new_sn} cannot be installed from status '{}'",
            new_dev.status
        )));
    }

    if let Some(wh_id) = new_dev.current_warehouse_id {
        sqlx::query!(
            r#"
            UPDATE inventory_balances
            SET quantity_on_hand = GREATEST(quantity_on_hand - 1, 0),
                updated_at = NOW()
            WHERE warehouse_id = $1 AND item_id = $2
            "#,
            wh_id,
            new_dev.item_id,
        )
        .execute(&mut *tx)
        .await
        .map_err(map_pg_err)?;
    }

    sqlx::query!(
        r#"
        UPDATE serialized_devices
        SET status = 'installed',
            current_warehouse_id = NULL,
            subscription_id = $2,
            assigned_technician_id = $3,
            updated_at = NOW()
        WHERE id = $1
        "#,
        new_dev.id,
        wo.subscription_id,
        wo.assigned_technician_id,
    )
    .execute(&mut *tx)
    .await
    .map_err(map_pg_err)?;

    sqlx::query!(
        r#"
        INSERT INTO serialized_device_history (
            device_id, from_status, to_status, from_warehouse_id,
            to_subscription_id, technician_id, notes, actor_id, trace_id
        )
        VALUES ($1, $2, 'installed', $3, $4, $5, $6, $7, $8)
        "#,
        new_dev.id,
        new_dev.status,
        new_dev.current_warehouse_id,
        wo.subscription_id,
        wo.assigned_technician_id,
        format!("Replacement ONT installed via {}", wo.wo_number),
        input.actor_id,
        input.trace_id,
    )
    .execute(&mut *tx)
    .await
    .map_err(map_pg_err)?;

    // Update active ODP assignment ONU serial if present
    sqlx::query!(
        r#"
        UPDATE subscription_odp_assignments
        SET onu_serial = $2
        WHERE subscription_id = $1 AND status = 'active'
        "#,
        wo.subscription_id,
        new_dev.serial_number,
    )
    .execute(&mut *tx)
    .await
    .map_err(map_pg_err)?;

    // 3. Optional repair consumables
    deduct_materials_in_tx(
        &mut tx,
        wo.id,
        wo.subscription_id,
        &input.materials,
        input.actor_id,
        &input.trace_id,
    )
    .await?;

    // 4. Outbox event for AAA/OLT CPE replacement provisioning
    let payload = json!({
        "work_order_id": wo.id,
        "wo_number": wo.wo_number,
        "subscription_id": wo.subscription_id,
        "old_device_id": old_dev.id,
        "old_serial_number": old_dev.serial_number,
        "new_device_id": new_dev.id,
        "new_serial_number": new_dev.serial_number,
        "new_mac_address": new_dev.mac_address,
        "optical_rx_dbm": input.optical_rx_dbm,
    });
    let provisioning_outbox_id: Uuid = sqlx::query_scalar!(
        r#"
        INSERT INTO outbox_events (aggregate_type, aggregate_id, event_type, subject, trace_id, payload)
        VALUES ('subscription', $1, 'subscription.cpe_replaced', 'telcore.provisioning.cpe_replaced', $2, $3)
        RETURNING id
        "#,
        wo.subscription_id.to_string(),
        input.trace_id,
        payload,
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(map_pg_err)?;

    let completed_wo = sqlx::query_as!(
        WorkOrderRecord,
        r#"
        UPDATE field_work_orders
        SET status = 'completed',
            optical_rx_dbm = $2,
            optical_signal_quality = $3,
            installed_device_id = $4,
            replaced_device_id = $5,
            installation_photo_keys = $6,
            notes = COALESCE($7, notes),
            completed_at = NOW(),
            updated_at = NOW()
        WHERE id = $1
        RETURNING
            id, wo_number, wo_kind, status, branch_id, ticket_id, subscription_id,
            assigned_technician_id, team_id, scheduled_at, accepted_at, checked_in_at,
            checkin_latitude, checkin_longitude, optical_rx_dbm, optical_signal_quality,
            installed_device_id, replaced_device_id, odp_id, odp_port_number,
            first_invoice_id, baa_signer_name, baa_signature_data,
            installation_photo_keys, notes, completed_at, created_by, created_at, updated_at
        "#,
        wo.id,
        input.optical_rx_dbm,
        quality.as_str(),
        new_dev.id,
        old_dev.id,
        &validated_photos,
        input.notes,
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(map_pg_err)?;

    tx.commit().await?;

    Ok(IncidentReplacementOutcome {
        work_order: completed_wo,
        old_device_id: old_dev.id,
        old_device_status: "rma".to_string(),
        new_device_id: new_dev.id,
        new_device_status: "installed".to_string(),
        provisioning_outbox_id,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::{AuthRepo, CreateUserInput};
    use crate::inventory::{
        create_inventory_item, create_warehouse, list_serialized_device_history,
        list_stock_balances, receive_consumable_stock, register_serialized_device,
        CreateInventoryItemInput, CreateWarehouseInput, ReceiveStockInput,
        RegisterSerializedDeviceInput,
    };
    use std::str::FromStr;
    use telcore_core::{CpeOwnership, InventoryItemKind, WarehouseKind};

    async fn seed_topology_and_subscription(
        pool: &PgPool,
        suffix: &str,
        sub_status: &str,
    ) -> (Uuid, Uuid, Uuid, Uuid) {
        let bid: Uuid = sqlx::query_scalar!(
            "INSERT INTO branches (code, name) VALUES ($1, 'Cabang FS') RETURNING id",
            format!("BR-FS-{suffix}")
        )
        .fetch_one(pool)
        .await
        .expect("branch");
        let pop_id: Uuid = sqlx::query_scalar!(
            "INSERT INTO network_pops (branch_id, code, name) VALUES ($1, $2, 'POP FS') RETURNING id",
            bid,
            format!("POP-FS-{suffix}")
        )
        .fetch_one(pool)
        .await
        .expect("pop");
        let odc_id: Uuid = sqlx::query_scalar!(
            "INSERT INTO odc_cabinets (pop_id, code, name, splitter_ratio) VALUES ($1, $2, 'ODC FS', '1:4') RETURNING id",
            pop_id,
            format!("ODC-FS-{suffix}")
        )
        .fetch_one(pool)
        .await
        .expect("odc");
        let odp_id: Uuid = sqlx::query_scalar!(
            "INSERT INTO odp_boxes (odc_id, code, name, splitter_ratio, port_capacity, latitude, longitude)
             VALUES ($1, $2, 'ODP FS', '1:8', 8, 3.5952, 98.6722) RETURNING id",
            odc_id,
            format!("ODP-FS-{suffix}")
        )
        .fetch_one(pool)
        .await
        .expect("odp");

        let cid: Uuid = sqlx::query_scalar!(
            "INSERT INTO customers (customer_code, customer_type, full_name, phone, billing_address)
             VALUES ($1, 'residential', 'Pelanggan PSB', '0812777888', 'Medan') RETURNING id",
            format!("CUST-FS-{suffix}")
        )
        .fetch_one(pool)
        .await
        .expect("cust");
        let loc_id: Uuid = sqlx::query_scalar!(
            "INSERT INTO customer_service_locations (customer_id, branch_id, site_label, installation_address)
             VALUES ($1, $2, 'Rumah', 'Medan') RETURNING id",
            cid,
            bid
        )
        .fetch_one(pool)
        .await
        .expect("loc");
        let pkg_id: Uuid = sqlx::query_scalar!(
            "INSERT INTO service_packages (code, name, download_mbps, upload_mbps, currency, otc_amount, mrc_amount, sla_tier, radius_profile)
             VALUES ($1, 'Fiber 100', 100, 100, 'IDR', 150000, 350000, 'gold', 'prof-100m') RETURNING id",
            format!("PKG-FS-{suffix}")
        )
        .fetch_one(pool)
        .await
        .expect("pkg");
        let sub_id: Uuid = sqlx::query_scalar!(
            "INSERT INTO subscriptions (subscription_code, customer_id, service_location_id, package_id, status)
             VALUES ($1, $2, $3, $4, $5) RETURNING id",
            format!("SUB-FS-{suffix}"),
            cid,
            loc_id,
            pkg_id,
            sub_status
        )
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
    async fn incident_ont_replacement_updates_binding_and_marks_old_ont_pulled_then_rma(
        pool: PgPool,
    ) {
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
}
