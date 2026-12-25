use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Row};
use telcore_core::{
    build_mass_outage_resolution_message, map_alert_severity_to_impact_urgency, AlertStatus,
    AlertTargetKind, NormalizedMonitoringAlert,
};
use uuid::Uuid;

use crate::{
    platform::outbox::{NewOutboxEvent, OutboxRepo},
    DbError,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImpactedCustomerRecord {
    pub customer_id: Uuid,
    pub customer_code: String,
    pub customer_name: String,
    pub phone: String,
    pub subscription_id: Uuid,
    pub subscription_code: String,
    pub odp_id: Uuid,
    pub odp_code: String,
    pub onu_serial: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TopologyImpactReport {
    pub target_kind: String,
    pub olt_device_id: Option<Uuid>,
    pub olt_pon_port_id: Option<Uuid>,
    pub odp_id: Option<Uuid>,
    pub branch_id: Option<Uuid>,
    pub affected_count: usize,
    pub affected_customers: Vec<ImpactedCustomerRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MonitoringAlertRecord {
    pub id: Uuid,
    pub source: String,
    pub external_alert_id: String,
    pub status: String,
    pub severity: String,
    pub summary: String,
    pub target_kind: String,
    pub olt_device_id: Option<Uuid>,
    pub olt_pon_port_id: Option<Uuid>,
    pub odp_id: Option<Uuid>,
    pub incident_ticket_id: Option<Uuid>,
    pub affected_customer_count: i32,
    pub fired_at: DateTime<Utc>,
    pub resolved_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IngestedAlertResult {
    pub alert: MonitoringAlertRecord,
    pub incident_ticket_number: Option<String>,
    pub impact: TopologyImpactReport,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParentOutageCascadeResult {
    pub parent_ticket_id: Uuid,
    pub parent_ticket_number: String,
    pub cascaded_child_ticket_ids: Vec<Uuid>,
    pub notifications_queued: usize,
    pub outbox_event_id: Uuid,
}

pub async fn analyze_topology_impact(
    pool: &PgPool,
    target_kind: AlertTargetKind,
    olt_code: Option<&str>,
    pon_slot: Option<i16>,
    pon_port: Option<i16>,
    odp_code: Option<&str>,
) -> Result<TopologyImpactReport, DbError> {
    let mut olt_device_id: Option<Uuid> = None;
    let mut olt_pon_port_id: Option<Uuid> = None;
    let mut odp_id: Option<Uuid> = None;
    let mut branch_id: Option<Uuid> = None;

    match target_kind {
        AlertTargetKind::Odp => {
            if let Some(code) = odp_code {
                if let Some(row) = sqlx::query(
                    r#"
                    SELECT odp.id AS odp_id, odc.olt_pon_port_id, pp.olt_device_id, pop.branch_id
                    FROM odp_boxes odp
                    JOIN odc_cabinets odc ON odc.id = odp.odc_id
                    JOIN network_pops pop ON pop.id = odc.pop_id
                    LEFT JOIN olt_pon_ports pp ON pp.id = odc.olt_pon_port_id
                    WHERE LOWER(odp.code) = LOWER($1)
                    "#,
                )
                .bind(code.trim())
                .fetch_optional(pool)
                .await?
                {
                    odp_id = Some(row.try_get("odp_id")?);
                    olt_pon_port_id = row.try_get("olt_pon_port_id")?;
                    olt_device_id = row.try_get("olt_device_id")?;
                    branch_id = Some(row.try_get("branch_id")?);
                }
            }
        }
        AlertTargetKind::PonPort => {
            if let (Some(code), Some(slot), Some(port)) = (olt_code, pon_slot, pon_port) {
                if let Some(row) = sqlx::query(
                    r#"
                    SELECT pp.id AS pon_port_id, d.id AS olt_device_id, pop.branch_id
                    FROM olt_pon_ports pp
                    JOIN network_devices d ON d.id = pp.olt_device_id
                    JOIN network_pops pop ON pop.id = d.pop_id
                    WHERE LOWER(d.code) = LOWER($1)
                      AND pp.slot_number = $2
                      AND pp.port_number = $3
                    "#,
                )
                .bind(code.trim())
                .bind(slot)
                .bind(port)
                .fetch_optional(pool)
                .await?
                {
                    olt_pon_port_id = Some(row.try_get("pon_port_id")?);
                    olt_device_id = Some(row.try_get("olt_device_id")?);
                    branch_id = Some(row.try_get("branch_id")?);
                }
            }
        }
        AlertTargetKind::Olt => {
            if let Some(code) = olt_code {
                if let Some(row) = sqlx::query(
                    r#"
                    SELECT d.id AS olt_device_id, pop.branch_id
                    FROM network_devices d
                    JOIN network_pops pop ON pop.id = d.pop_id
                    WHERE LOWER(d.code) = LOWER($1) AND d.role = 'olt'
                    "#,
                )
                .bind(code.trim())
                .fetch_optional(pool)
                .await?
                {
                    olt_device_id = Some(row.try_get("olt_device_id")?);
                    branch_id = Some(row.try_get("branch_id")?);
                }
            }
        }
    }

    let rows = match target_kind {
        AlertTargetKind::Odp => {
            if let Some(oid) = odp_id {
                sqlx::query(
                    r#"
                    SELECT c.id AS customer_id, c.customer_code, c.full_name AS customer_name, c.phone,
                           s.id AS subscription_id, s.subscription_code,
                           odp.id AS odp_id, odp.code AS odp_code, a.onu_serial
                    FROM subscription_odp_assignments a
                    JOIN odp_boxes odp ON odp.id = a.odp_id
                    JOIN subscriptions s ON s.id = a.subscription_id
                    JOIN customers c ON c.id = s.customer_id
                    WHERE a.status = 'active' AND s.status = 'active' AND odp.id = $1
                    ORDER BY c.customer_code ASC
                    "#,
                )
                .bind(oid)
                .fetch_all(pool)
                .await?
            } else {
                Vec::new()
            }
        }
        AlertTargetKind::PonPort => {
            if let Some(pp_id) = olt_pon_port_id {
                sqlx::query(
                    r#"
                    SELECT c.id AS customer_id, c.customer_code, c.full_name AS customer_name, c.phone,
                           s.id AS subscription_id, s.subscription_code,
                           odp.id AS odp_id, odp.code AS odp_code, a.onu_serial
                    FROM subscription_odp_assignments a
                    JOIN odp_boxes odp ON odp.id = a.odp_id
                    JOIN odc_cabinets odc ON odc.id = odp.odc_id
                    JOIN subscriptions s ON s.id = a.subscription_id
                    JOIN customers c ON c.id = s.customer_id
                    WHERE a.status = 'active' AND s.status = 'active' AND odc.olt_pon_port_id = $1
                    ORDER BY c.customer_code ASC
                    "#,
                )
                .bind(pp_id)
                .fetch_all(pool)
                .await?
            } else {
                Vec::new()
            }
        }
        AlertTargetKind::Olt => {
            if let Some(dev_id) = olt_device_id {
                sqlx::query(
                    r#"
                    SELECT c.id AS customer_id, c.customer_code, c.full_name AS customer_name, c.phone,
                           s.id AS subscription_id, s.subscription_code,
                           odp.id AS odp_id, odp.code AS odp_code, a.onu_serial
                    FROM subscription_odp_assignments a
                    JOIN odp_boxes odp ON odp.id = a.odp_id
                    JOIN odc_cabinets odc ON odc.id = odp.odc_id
                    JOIN olt_pon_ports pp ON pp.id = odc.olt_pon_port_id
                    JOIN subscriptions s ON s.id = a.subscription_id
                    JOIN customers c ON c.id = s.customer_id
                    WHERE a.status = 'active' AND s.status = 'active' AND pp.olt_device_id = $1
                    ORDER BY c.customer_code ASC
                    "#,
                )
                .bind(dev_id)
                .fetch_all(pool)
                .await?
            } else {
                Vec::new()
            }
        }
    };

    let mut affected = Vec::with_capacity(rows.len());
    for r in rows {
        affected.push(ImpactedCustomerRecord {
            customer_id: r.try_get("customer_id")?,
            customer_code: r.try_get("customer_code")?,
            customer_name: r.try_get("customer_name")?,
            phone: r.try_get("phone")?,
            subscription_id: r.try_get("subscription_id")?,
            subscription_code: r.try_get("subscription_code")?,
            odp_id: r.try_get("odp_id")?,
            odp_code: r.try_get("odp_code")?,
            onu_serial: r.try_get("onu_serial")?,
        });
    }

    Ok(TopologyImpactReport {
        target_kind: target_kind.as_str().to_string(),
        olt_device_id,
        olt_pon_port_id,
        odp_id,
        branch_id,
        affected_count: affected.len(),
        affected_customers: affected,
    })
}

fn map_alert_row(row: &sqlx::postgres::PgRow) -> Result<MonitoringAlertRecord, DbError> {
    Ok(MonitoringAlertRecord {
        id: row.try_get("id")?,
        source: row.try_get("source")?,
        external_alert_id: row.try_get("external_alert_id")?,
        status: row.try_get("status")?,
        severity: row.try_get("severity")?,
        summary: row.try_get("summary")?,
        target_kind: row.try_get("target_kind")?,
        olt_device_id: row.try_get("olt_device_id")?,
        olt_pon_port_id: row.try_get("olt_pon_port_id")?,
        odp_id: row.try_get("odp_id")?,
        incident_ticket_id: row.try_get("incident_ticket_id")?,
        affected_customer_count: row.try_get("affected_customer_count")?,
        fired_at: row.try_get("fired_at")?,
        resolved_at: row.try_get("resolved_at")?,
    })
}

pub async fn ingest_monitoring_alert(
    pool: &PgPool,
    alert: &NormalizedMonitoringAlert,
    raw_payload: serde_json::Value,
    trace_id: &str,
    now: DateTime<Utc>,
) -> Result<IngestedAlertResult, DbError> {
    let impact = analyze_topology_impact(
        pool,
        alert.target_kind,
        alert.olt_code.as_deref(),
        alert.pon_slot,
        alert.pon_port,
        alert.odp_code.as_deref(),
    )
    .await?;

    let mut tx = pool.begin().await?;

    // Check existing alert for idempotency
    let existing = sqlx::query(
        r#"
        SELECT id, source, external_alert_id, status, severity, summary, target_kind,
               olt_device_id, olt_pon_port_id, odp_id, incident_ticket_id,
               affected_customer_count, fired_at, resolved_at
        FROM monitoring_alerts
        WHERE source = $1 AND external_alert_id = $2
        FOR UPDATE
        "#,
    )
    .bind(alert.source.as_str())
    .bind(&alert.external_alert_id)
    .fetch_optional(&mut *tx)
    .await?;

    if let Some(ex_row) = existing {
        let ex_id: Uuid = ex_row.try_get("id")?;
        let ex_ticket_id: Option<Uuid> = ex_row.try_get("incident_ticket_id")?;
        let updated_row = if alert.status == AlertStatus::Resolved {
            sqlx::query(
                r#"
                UPDATE monitoring_alerts
                SET status = 'resolved', resolved_at = $2, raw_payload = $3
                WHERE id = $1
                RETURNING id, source, external_alert_id, status, severity, summary, target_kind,
                          olt_device_id, olt_pon_port_id, odp_id, incident_ticket_id,
                          affected_customer_count, fired_at, resolved_at
                "#,
            )
            .bind(ex_id)
            .bind(now)
            .bind(&raw_payload)
            .fetch_one(&mut *tx)
            .await?
        } else {
            ex_row
        };

        let ticket_number: Option<String> = if let Some(tid) = ex_ticket_id {
            sqlx::query_scalar("SELECT ticket_number FROM tickets WHERE id = $1")
                .bind(tid)
                .fetch_optional(&mut *tx)
                .await?
        } else {
            None
        };

        tx.commit().await?;
        return Ok(IngestedAlertResult {
            alert: map_alert_row(&updated_row)?,
            incident_ticket_number: ticket_number,
            impact,
        });
    }

    // Create proactive parent incident ticket when firing
    let mut incident_ticket_id = None;
    let mut incident_ticket_number = None;

    if alert.status == AlertStatus::Firing {
        let (impact_lvl, urgency_lvl) = map_alert_severity_to_impact_urgency(&alert.severity);
        let priority = match (impact_lvl, urgency_lvl) {
            ("high", "high") => "p1",
            ("high", "medium") | ("medium", "high") => "p2",
            ("medium", "medium") => "p3",
            _ => "p4",
        };
        let tnum = format!(
            "INC-MON-{}",
            Uuid::new_v4().simple().to_string()[..8].to_ascii_uppercase()
        );
        let affected_summary = format!(
            "{} | Pelanggan terdampak: {}",
            alert.description, impact.affected_count
        );
        let tid: Uuid = sqlx::query_scalar(
            r#"
            INSERT INTO tickets (
                ticket_number, ticket_type, category, subject, description,
                status, impact, urgency, priority, branch_id,
                calendar_mode, response_target_minutes, resolution_target_minutes,
                is_mass_outage_parent
            )
            VALUES ($1, 'incident', 'mass_outage', $2, $3, 'new', $4, $5, $6, $7, '24x7', 15, 240, TRUE)
            RETURNING id
            "#,
        )
        .bind(&tnum)
        .bind(&alert.summary)
        .bind(&affected_summary)
        .bind(impact_lvl)
        .bind(urgency_lvl)
        .bind(priority)
        .bind(impact.branch_id)
        .fetch_one(&mut *tx)
        .await?;

        incident_ticket_id = Some(tid);
        incident_ticket_number = Some(tnum);
    }

    let row = sqlx::query(
        r#"
        INSERT INTO monitoring_alerts (
            source, external_alert_id, status, severity, summary, target_kind,
            olt_device_id, olt_pon_port_id, odp_id, incident_ticket_id,
            affected_customer_count, raw_payload, fired_at, resolved_at
        )
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14)
        RETURNING id, source, external_alert_id, status, severity, summary, target_kind,
                  olt_device_id, olt_pon_port_id, odp_id, incident_ticket_id,
                  affected_customer_count, fired_at, resolved_at
        "#,
    )
    .bind(alert.source.as_str())
    .bind(&alert.external_alert_id)
    .bind(alert.status.as_str())
    .bind(&alert.severity)
    .bind(&alert.summary)
    .bind(alert.target_kind.as_str())
    .bind(impact.olt_device_id)
    .bind(impact.olt_pon_port_id)
    .bind(impact.odp_id)
    .bind(incident_ticket_id)
    .bind(impact.affected_count as i32)
    .bind(&raw_payload)
    .bind(alert.fired_at)
    .bind(if alert.status == AlertStatus::Resolved {
        Some(now)
    } else {
        None
    })
    .fetch_one(&mut *tx)
    .await?;

    let alert_record = map_alert_row(&row)?;

    OutboxRepo::enqueue_in_tx(
        &mut tx,
        NewOutboxEvent {
            aggregate_type: "monitoring_alert".to_string(),
            aggregate_id: alert_record.id.to_string(),
            event_type: "monitoring.alert_ingested".to_string(),
            subject: "telcore.platform.monitoring.alert_ingested".to_string(),
            trace_id: trace_id.to_string(),
            payload: serde_json::json!({
                "alert_id": alert_record.id,
                "source": alert_record.source,
                "status": alert_record.status,
                "incident_ticket_id": alert_record.incident_ticket_id,
                "affected_customer_count": alert_record.affected_customer_count,
            }),
            max_attempts: 5,
        },
    )
    .await?;

    tx.commit().await?;

    Ok(IngestedAlertResult {
        alert: alert_record,
        incident_ticket_number,
        impact,
    })
}

pub async fn list_monitoring_alerts(
    pool: &PgPool,
    status: Option<&str>,
) -> Result<Vec<MonitoringAlertRecord>, DbError> {
    let rows = sqlx::query(
        r#"
        SELECT id, source, external_alert_id, status, severity, summary, target_kind,
               olt_device_id, olt_pon_port_id, odp_id, incident_ticket_id,
               affected_customer_count, fired_at, resolved_at
        FROM monitoring_alerts
        WHERE ($1::TEXT IS NULL OR status = $1)
        ORDER BY fired_at DESC
        LIMIT 100
        "#,
    )
    .bind(status)
    .fetch_all(pool)
    .await?;

    rows.iter().map(map_alert_row).collect()
}

pub async fn link_child_tickets_to_parent(
    pool: &PgPool,
    parent_ticket_id: Uuid,
    child_ticket_ids: &[Uuid],
) -> Result<u64, DbError> {
    if child_ticket_ids.is_empty() {
        return Err(DbError::Validation(
            "child_ticket_ids must not be empty".into(),
        ));
    }
    if child_ticket_ids.contains(&parent_ticket_id) {
        return Err(DbError::Validation(
            "parent ticket cannot be linked as its own child".into(),
        ));
    }

    let mut tx = pool.begin().await?;
    let parent_type: Option<String> =
        sqlx::query_scalar("SELECT ticket_type FROM tickets WHERE id = $1 FOR UPDATE")
            .bind(parent_ticket_id)
            .fetch_optional(&mut *tx)
            .await?;
    let Some(pt) = parent_type else {
        return Err(DbError::Sqlx(sqlx::Error::RowNotFound));
    };
    if pt != "incident" {
        return Err(DbError::Validation(
            "parent mass outage ticket must be of type 'incident'".into(),
        ));
    }

    sqlx::query(
        "UPDATE tickets SET is_mass_outage_parent = TRUE, updated_at = NOW() WHERE id = $1",
    )
    .bind(parent_ticket_id)
    .execute(&mut *tx)
    .await?;

    let mut linked = 0u64;
    for cid in child_ticket_ids {
        let rows_affected = sqlx::query(
            r#"
            UPDATE tickets
            SET parent_ticket_id = $1, updated_at = NOW()
            WHERE id = $2 AND id <> $1 AND is_mass_outage_parent = FALSE
            "#,
        )
        .bind(parent_ticket_id)
        .bind(cid)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        linked += rows_affected;
    }

    tx.commit().await?;
    Ok(linked)
}

pub async fn close_parent_incident_and_cascade(
    pool: &PgPool,
    parent_ticket_id: Uuid,
    resolution_note: &str,
    actor_id: Option<Uuid>,
    trace_id: &str,
    now: DateTime<Utc>,
) -> Result<ParentOutageCascadeResult, DbError> {
    let note = resolution_note.trim();
    if note.is_empty() {
        return Err(DbError::Validation(
            "resolution_note is required when closing parent mass outage".into(),
        ));
    }

    let mut tx = pool.begin().await?;

    let parent_row = sqlx::query(
        r#"
        SELECT id, ticket_number, ticket_type
        FROM tickets
        WHERE id = $1
        FOR UPDATE
        "#,
    )
    .bind(parent_ticket_id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(parent_row) = parent_row else {
        return Err(DbError::Sqlx(sqlx::Error::RowNotFound));
    };
    let parent_number: String = parent_row.try_get("ticket_number")?;
    let parent_type: String = parent_row.try_get("ticket_type")?;
    if parent_type != "incident" {
        return Err(DbError::Validation(
            "only incident tickets can be closed as mass outage parent".into(),
        ));
    }

    // 1. Close Parent Incident
    sqlx::query(
        r#"
        UPDATE tickets
        SET status = 'closed',
            resolved_at = COALESCE(resolved_at, $2),
            closed_at = $2,
            is_mass_outage_parent = TRUE,
            updated_at = $2
        WHERE id = $1
        "#,
    )
    .bind(parent_ticket_id)
    .bind(now)
    .execute(&mut *tx)
    .await?;

    // 2. Atomically cascade close to all open Child Tickets
    let child_rows = sqlx::query(
        r#"
        UPDATE tickets t
        SET status = 'closed',
            resolved_at = COALESCE(t.resolved_at, $2),
            closed_at = $2,
            updated_at = $2
        WHERE t.parent_ticket_id = $1
          AND t.status NOT IN ('closed', 'cancelled')
        RETURNING t.id, t.ticket_number, t.customer_id
        "#,
    )
    .bind(parent_ticket_id)
    .bind(now)
    .fetch_all(&mut *tx)
    .await?;

    let mut cascaded_ids = Vec::with_capacity(child_rows.len());
    for cr in &child_rows {
        let child_id: Uuid = cr.try_get("id")?;
        let child_number: String = cr.try_get("ticket_number")?;
        let customer_id: Option<Uuid> = cr.try_get("customer_id")?;
        cascaded_ids.push(child_id);

        let customer_name: String = if let Some(cid) = customer_id {
            sqlx::query_scalar("SELECT full_name FROM customers WHERE id = $1")
                .bind(cid)
                .fetch_optional(&mut *tx)
                .await?
                .unwrap_or_else(|| "Pelanggan".to_string())
        } else {
            "Pelanggan".to_string()
        };

        let msg = build_mass_outage_resolution_message(
            &parent_number,
            &child_number,
            &customer_name,
            note,
        );

        // Public resolution comment on each child ticket
        sqlx::query(
            r#"
            INSERT INTO ticket_comments (ticket_id, visibility, body, author_id, customer_notified)
            VALUES ($1, 'public', $2, $3, TRUE)
            "#,
        )
        .bind(child_id)
        .bind(&msg)
        .bind(actor_id)
        .execute(&mut *tx)
        .await?;

        // Queue mass resolution notification record
        sqlx::query(
            r#"
            INSERT INTO mass_outage_notifications (
                parent_ticket_id, child_ticket_id, customer_id, channel, message, status
            )
            VALUES ($1, $2, $3, 'whatsapp', $4, 'queued')
            "#,
        )
        .bind(parent_ticket_id)
        .bind(child_id)
        .bind(customer_id)
        .bind(&msg)
        .execute(&mut *tx)
        .await?;
    }

    // 3. Enqueue NATS JetStream event via Transactional Outbox
    let outbox = OutboxRepo::enqueue_in_tx(
        &mut tx,
        NewOutboxEvent {
            aggregate_type: "mass_outage".to_string(),
            aggregate_id: parent_ticket_id.to_string(),
            event_type: "ticketing.mass_outage_closed".to_string(),
            subject: "telcore.platform.ticketing.mass_outage_closed".to_string(),
            trace_id: trace_id.to_string(),
            payload: serde_json::json!({
                "parent_ticket_id": parent_ticket_id,
                "parent_ticket_number": parent_number,
                "cascaded_child_ticket_ids": cascaded_ids,
                "notifications_queued": cascaded_ids.len(),
                "resolution_note": note,
            }),
            max_attempts: 5,
        },
    )
    .await?;

    tx.commit().await?;

    Ok(ParentOutageCascadeResult {
        parent_ticket_id,
        parent_ticket_number: parent_number,
        notifications_queued: cascaded_ids.len(),
        cascaded_child_ticket_ids: cascaded_ids,
        outbox_event_id: outbox.id,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use telcore_core::parse_zabbix_webhook;

    #[sqlx::test(migrations = "./migrations")]
    async fn pon_port_alert_impact_analysis_and_parent_child_mass_outage_cascade(pool: PgPool) {
        let now = Utc::now();
        let branch_id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO branches (id, code, name, is_active) VALUES ($1, 'MON1', 'Cabang Monitoring', true)",
        )
        .bind(branch_id)
        .execute(&pool)
        .await
        .expect("branch");

        // Topology: POP -> OLT -> PON Port 1/3 -> ODC -> ODP -> 2 active customer subscriptions
        let pop_id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO network_pops (id, branch_id, code, name) VALUES ($1, $2, 'POP-MON1', 'POP Mon')",
        )
        .bind(pop_id)
        .bind(branch_id)
        .execute(&pool)
        .await
        .expect("pop");

        let olt_id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO network_devices (id, pop_id, code, name, role, vendor, management_ip) VALUES ($1, $2, 'OLT-MON-01', 'ZTE Mon', 'olt', 'ZTE', '10.77.0.1'::inet)",
        )
        .bind(olt_id)
        .bind(pop_id)
        .execute(&pool)
        .await
        .expect("olt");

        let pon_id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO olt_pon_ports (id, olt_device_id, slot_number, port_number, label) VALUES ($1, $2, 1, 3, 'GPON 1/3')",
        )
        .bind(pon_id)
        .bind(olt_id)
        .execute(&pool)
        .await
        .expect("pon");

        let odc_id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO odc_cabinets (id, pop_id, olt_pon_port_id, code, name) VALUES ($1, $2, $3, 'ODC-MON-1', 'ODC Mon 1')",
        )
        .bind(odc_id)
        .bind(pop_id)
        .bind(pon_id)
        .execute(&pool)
        .await
        .expect("odc");

        let odp_id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO odp_boxes (id, odc_id, code, name, port_capacity) VALUES ($1, $2, 'ODP-MON-1', 'ODP Mon 1', 8)",
        )
        .bind(odp_id)
        .bind(odc_id)
        .execute(&pool)
        .await
        .expect("odp");

        let pkg_id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO service_packages (id, code, name, download_mbps, upload_mbps, currency, otc_amount, mrc_amount, sla_tier, radius_profile) VALUES ($1, 'PKG-MON', 'Fiber 50M', 50, 25, 'IDR', 100000, 250000, 'bronze', 'prof-50m')",
        )
        .bind(pkg_id)
        .execute(&pool)
        .await
        .expect("pkg");

        let mut child_ticket_ids = Vec::new();
        for idx in 1..=2i32 {
            let cid = Uuid::new_v4();
            sqlx::query(
                "INSERT INTO customers (id, customer_code, customer_type, full_name, phone, billing_address) VALUES ($1, $2, 'residential', $3, '0812000000', 'Jl. Uji')",
            )
            .bind(cid)
            .bind(format!("CUST-MON-{idx}"))
            .bind(format!("Pelanggan {idx}"))
            .execute(&pool)
            .await
            .expect("cust");

            let lid = Uuid::new_v4();
            sqlx::query(
                "INSERT INTO customer_service_locations (id, customer_id, branch_id, site_label, installation_address) VALUES ($1, $2, $3, 'Rumah', 'Jl. Uji')",
            )
            .bind(lid)
            .bind(cid)
            .bind(branch_id)
            .execute(&pool)
            .await
            .expect("loc");

            let sid = Uuid::new_v4();
            sqlx::query(
                "INSERT INTO subscriptions (id, subscription_code, customer_id, service_location_id, package_id, status, billing_cycle_type, billing_model) VALUES ($1, $2, $3, $4, $5, 'active', 'calendar_first', 'prepaid')",
            )
            .bind(sid)
            .bind(format!("SUB-MON-{idx}"))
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
            .bind(format!("ZTEGMON000{idx}"))
            .execute(&pool)
            .await
            .expect("odp assign");

            let child_tid: Uuid = sqlx::query_scalar(
                "INSERT INTO tickets (ticket_number, ticket_type, category, subject, description, status, impact, urgency, priority, branch_id, customer_id, subscription_id, calendar_mode, response_target_minutes, resolution_target_minutes) VALUES ($1, 'incident', 'no_internet', 'Internet Mati', 'LOS merah', 'new', 'medium', 'high', 'p2', $2, $3, $4, '24x7', 30, 480) RETURNING id",
            )
            .bind(format!("INC-CHILD-{idx}"))
            .bind(branch_id)
            .bind(cid)
            .bind(sid)
            .fetch_one(&pool)
            .await
            .expect("child ticket");
            child_ticket_ids.push(child_tid);
        }

        // 1. Ingest Zabbix PON port down alert -> impact analysis discovers both customers automatically
        let raw = serde_json::json!({
            "event_id": "ZBX-PON-100",
            "status": "PROBLEM",
            "severity": "disaster",
            "trigger_name": "PON Port 1/3 Down",
            "olt_code": "OLT-MON-01",
            "pon_interface": "1/3",
            "message": "Optical line cut on PON 1/3"
        });
        let alert = parse_zabbix_webhook(&raw, now).expect("parse");
        let ingested = ingest_monitoring_alert(&pool, &alert, raw, "trace-mon-1", now)
            .await
            .expect("ingest");
        assert_eq!(ingested.impact.affected_count, 2);
        let parent_id = ingested.alert.incident_ticket_id.expect("parent ticket");

        // 2. Link both customer complaint tickets as children of the Parent Mass Outage Incident
        let linked = link_child_tickets_to_parent(&pool, parent_id, &child_ticket_ids)
            .await
            .expect("link");
        assert_eq!(linked, 2);

        // 3. Close Parent Incident -> atomically closes both Child Tickets, queues mass notifications & outbox event
        let cascade = close_parent_incident_and_cascade(
            &pool,
            parent_id,
            "Splicing fiber PON 1/3 selesai dan seluruh ONT kembali online",
            None,
            "trace-mon-close",
            now,
        )
        .await
        .expect("cascade");
        assert_eq!(cascade.cascaded_child_ticket_ids.len(), 2);
        assert_eq!(cascade.notifications_queued, 2);

        let closed_children: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM tickets WHERE parent_ticket_id = $1 AND status = 'closed'",
        )
        .bind(parent_id)
        .fetch_one(&pool)
        .await
        .expect("count");
        assert_eq!(closed_children, 2);

        let notif_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM mass_outage_notifications WHERE parent_ticket_id = $1",
        )
        .bind(parent_id)
        .fetch_one(&pool)
        .await
        .expect("notifs");
        assert_eq!(notif_count, 2);
    }
}
