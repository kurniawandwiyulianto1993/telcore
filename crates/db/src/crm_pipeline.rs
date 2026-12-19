use chrono::{DateTime, Datelike, NaiveDate, Utc};
use rust_decimal::prelude::ToPrimitive;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgPool;
use telcore_core::{
    add_contract_months, calculate_early_termination_penalty, days_in_month,
    estimate_drop_cable_meters, haversine_distance_meters, render_baa_pdf, sha256_hex,
    validate_lead_transition, BaaDocument, EarlyTerminationPenalty, LeadChannel, LeadStatus,
    ServiceChangeEffectiveMode, ServiceChangeType,
};
use uuid::Uuid;

use crate::{
    audit::{AuditRepo, NewAuditLog},
    outbox::{NewOutboxEvent, OutboxRepo},
    DbError,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OdpCoverageCandidate {
    pub odp_id: Uuid,
    pub code: String,
    pub name: String,
    pub splitter_ratio: String,
    pub address: Option<String>,
    pub latitude: f64,
    pub longitude: f64,
    pub port_capacity: i32,
    pub used_ports: i64,
    pub available_ports: i64,
    pub straight_line_meters: f64,
    pub estimated_cable_meters: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CrmLeadRecord {
    pub id: Uuid,
    pub lead_code: String,
    pub full_name: String,
    pub company_name: Option<String>,
    pub customer_type: String,
    pub phone: String,
    pub email: Option<String>,
    pub installation_address: String,
    pub latitude: Option<Decimal>,
    pub longitude: Option<Decimal>,
    pub branch_id: Uuid,
    pub desired_package_id: Option<Uuid>,
    pub channel: String,
    pub assigned_sales_id: Option<Uuid>,
    pub status: String,
    pub lost_reason: Option<String>,
    pub nearest_odp_id: Option<Uuid>,
    pub estimated_cable_meters: Option<i32>,
    pub converted_customer_id: Option<Uuid>,
    pub converted_subscription_id: Option<Uuid>,
    pub notes: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CreateLeadInput {
    pub lead_code: Option<String>,
    pub full_name: String,
    pub company_name: Option<String>,
    pub customer_type: Option<String>,
    pub phone: String,
    pub email: Option<String>,
    pub installation_address: String,
    pub latitude: Option<Decimal>,
    pub longitude: Option<Decimal>,
    pub branch_id: Uuid,
    pub desired_package_id: Option<Uuid>,
    pub channel: LeadChannel,
    pub assigned_sales_id: Option<Uuid>,
    pub notes: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TransitionLeadInput {
    pub to_status: LeadStatus,
    pub lost_reason: Option<String>,
    pub assigned_sales_id: Option<Uuid>,
    pub notes: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ConvertLeadInput {
    pub package_id: Option<Uuid>,
    pub lock_in_months: Option<i32>,
    pub contract_start_date: Option<NaiveDate>,
    pub early_termination_penalty_percent: Option<Decimal>,
    pub actor_id: Option<Uuid>,
    pub actor_username: Option<String>,
    pub request_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LeadConversionOutcome {
    pub lead: CrmLeadRecord,
    pub customer_id: Uuid,
    pub service_location_id: Uuid,
    pub subscription_id: Uuid,
    pub subscription_status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServiceChangeRecord {
    pub id: Uuid,
    pub subscription_id: Uuid,
    pub change_type: String,
    pub effective_mode: String,
    pub from_package_id: Option<Uuid>,
    pub to_package_id: Option<Uuid>,
    pub prorata_delta_amount: Decimal,
    pub new_address: Option<String>,
    pub new_latitude: Option<Decimal>,
    pub new_longitude: Option<Decimal>,
    pub suspend_start_date: Option<NaiveDate>,
    pub suspend_end_date: Option<NaiveDate>,
    pub status: String,
    pub reason: Option<String>,
    pub requested_by: Option<Uuid>,
    pub request_id: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SubmitServiceChangeInput {
    pub subscription_id: Uuid,
    pub change_type: ServiceChangeType,
    pub effective_mode: Option<ServiceChangeEffectiveMode>,
    pub target_package_id: Option<Uuid>,
    pub effective_date: Option<NaiveDate>,
    pub new_address: Option<String>,
    pub new_latitude: Option<Decimal>,
    pub new_longitude: Option<Decimal>,
    pub suspend_start_date: Option<NaiveDate>,
    pub suspend_end_date: Option<NaiveDate>,
    pub reason: Option<String>,
    pub requested_by: Option<Uuid>,
    pub request_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActivationCertificateRecord {
    pub id: Uuid,
    pub baa_number: String,
    pub subscription_id: Uuid,
    pub activation_date: NaiveDate,
    pub technician_name: String,
    pub customer_signer_name: String,
    pub odp_code: Option<String>,
    pub odp_port: Option<i32>,
    pub lock_in_months: i32,
    pub pdf_size_bytes: i32,
    pub pdf_sha256: String,
    pub created_by: Option<Uuid>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct GenerateBaaInput {
    pub subscription_id: Uuid,
    pub activation_date: NaiveDate,
    pub technician_name: String,
    pub customer_signer_name: String,
    pub lock_in_months: Option<i32>,
    pub created_by: Option<Uuid>,
    pub actor_username: Option<String>,
    pub request_id: String,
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

/// Searches nearest ODP boxes from candidate GPS coordinates, returning accurate remaining ports
/// and estimated drop cable length sorted by straight-line distance ascending.
pub async fn check_odp_coverage(
    pool: &PgPool,
    latitude: f64,
    longitude: f64,
    max_radius_meters: f64,
    limit: usize,
) -> Result<Vec<OdpCoverageCandidate>, DbError> {
    if !latitude.is_finite()
        || !longitude.is_finite()
        || !(-90.0..=90.0).contains(&latitude)
        || !(-180.0..=180.0).contains(&longitude)
    {
        return Err(DbError::Validation(format!(
            "invalid GPS coordinates: ({latitude}, {longitude})"
        )));
    }
    if !max_radius_meters.is_finite() || max_radius_meters <= 0.0 {
        return Err(DbError::Validation(
            "max_radius_meters must be positive".into(),
        ));
    }

    let rows = sqlx::query!(
        r#"
        SELECT
            o.id,
            o.code,
            o.name,
            o.splitter_ratio,
            o.address,
            o.latitude AS "latitude!",
            o.longitude AS "longitude!",
            o.port_capacity,
            COUNT(a.id) FILTER (WHERE a.status = 'active')::bigint AS "used_ports!"
        FROM odp_boxes o
        LEFT JOIN subscription_odp_assignments a ON a.odp_id = o.id
        WHERE o.latitude IS NOT NULL AND o.longitude IS NOT NULL
        GROUP BY o.id
        "#
    )
    .fetch_all(pool)
    .await?;

    let mut candidates = Vec::new();
    for r in rows {
        let Some(odp_lat) = r.latitude.to_f64() else {
            continue;
        };
        let Some(odp_lon) = r.longitude.to_f64() else {
            continue;
        };
        let dist = haversine_distance_meters(latitude, longitude, odp_lat, odp_lon)
            .map_err(|e| DbError::Validation(e.to_string()))?;
        if dist <= max_radius_meters {
            let available = (i64::from(r.port_capacity) - r.used_ports).max(0);
            candidates.push(OdpCoverageCandidate {
                odp_id: r.id,
                code: r.code,
                name: r.name,
                splitter_ratio: r.splitter_ratio,
                address: r.address,
                latitude: odp_lat,
                longitude: odp_lon,
                port_capacity: r.port_capacity,
                used_ports: r.used_ports,
                available_ports: available,
                straight_line_meters: (dist * 100.0).round() / 100.0,
                estimated_cable_meters: estimate_drop_cable_meters(dist),
            });
        }
    }

    candidates.sort_by(|a, b| {
        a.straight_line_meters
            .total_cmp(&b.straight_line_meters)
            .then_with(|| a.code.cmp(&b.code))
    });
    candidates.truncate(limit.clamp(1, 50));
    Ok(candidates)
}

pub async fn create_lead(pool: &PgPool, input: CreateLeadInput) -> Result<CrmLeadRecord, DbError> {
    let full_name = input.full_name.trim();
    if full_name.is_empty() {
        return Err(DbError::Validation("full_name is required".into()));
    }
    let phone = input.phone.trim();
    if phone.is_empty() {
        return Err(DbError::Validation("phone is required".into()));
    }
    let addr = input.installation_address.trim();
    if addr.is_empty() {
        return Err(DbError::Validation(
            "installation_address is required".into(),
        ));
    }
    let customer_type = input
        .customer_type
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("residential");
    let lead_code = input
        .lead_code
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| {
            format!(
                "LD-{}",
                Uuid::new_v4().simple().to_string()[..8].to_uppercase()
            )
        });

    let (nearest_odp_id, estimated_cable_meters) =
        if let (Some(lat_d), Some(lon_d)) = (input.latitude, input.longitude) {
            if let (Some(lat), Some(lon)) = (lat_d.to_f64(), lon_d.to_f64()) {
                let hits = check_odp_coverage(pool, lat, lon, 2000.0, 1).await?;
                if let Some(best) = hits.first() {
                    (Some(best.odp_id), Some(best.estimated_cable_meters as i32))
                } else {
                    (None, None)
                }
            } else {
                (None, None)
            }
        } else {
            (None, None)
        };

    sqlx::query_as!(
        CrmLeadRecord,
        r#"
        INSERT INTO crm_leads (
            lead_code, full_name, company_name, customer_type, phone, email,
            installation_address, latitude, longitude, branch_id, desired_package_id,
            channel, assigned_sales_id, nearest_odp_id, estimated_cable_meters, notes
        )
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16)
        RETURNING
            id, lead_code, full_name, company_name, customer_type, phone, email,
            installation_address, latitude, longitude, branch_id, desired_package_id,
            channel, assigned_sales_id, status, lost_reason, nearest_odp_id,
            estimated_cable_meters, converted_customer_id, converted_subscription_id,
            notes, created_at, updated_at
        "#,
        lead_code,
        full_name,
        input.company_name,
        customer_type,
        phone,
        input.email,
        addr,
        input.latitude,
        input.longitude,
        input.branch_id,
        input.desired_package_id,
        input.channel.as_str(),
        input.assigned_sales_id,
        nearest_odp_id,
        estimated_cable_meters,
        input.notes,
    )
    .fetch_one(pool)
    .await
    .map_err(map_pg_err)
}

pub async fn list_leads(
    pool: &PgPool,
    status: Option<&str>,
    assigned_sales_id: Option<Uuid>,
) -> Result<Vec<CrmLeadRecord>, DbError> {
    let rows = sqlx::query_as!(
        CrmLeadRecord,
        r#"
        SELECT
            id, lead_code, full_name, company_name, customer_type, phone, email,
            installation_address, latitude, longitude, branch_id, desired_package_id,
            channel, assigned_sales_id, status, lost_reason, nearest_odp_id,
            estimated_cable_meters, converted_customer_id, converted_subscription_id,
            notes, created_at, updated_at
        FROM crm_leads
        WHERE ($1::text IS NULL OR status = $1)
          AND ($2::uuid IS NULL OR assigned_sales_id = $2)
        ORDER BY created_at DESC
        LIMIT 200
        "#,
        status,
        assigned_sales_id,
    )
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

pub async fn transition_lead(
    pool: &PgPool,
    lead_id: Uuid,
    input: TransitionLeadInput,
) -> Result<CrmLeadRecord, DbError> {
    if input.to_status == LeadStatus::Converted {
        return Err(DbError::Validation(
            "use convert_lead_to_subscription to convert a qualified lead".into(),
        ));
    }

    let mut tx = pool.begin().await?;
    let current_status_raw: Option<String> = sqlx::query_scalar!(
        r#"SELECT status FROM crm_leads WHERE id = $1 FOR UPDATE"#,
        lead_id
    )
    .fetch_optional(&mut *tx)
    .await?;

    let Some(current_raw) = current_status_raw else {
        return Err(DbError::Validation(format!("lead {lead_id} not found")));
    };
    let current =
        LeadStatus::parse(&current_raw).map_err(|e| DbError::Validation(e.to_string()))?;
    validate_lead_transition(current, input.to_status, input.lost_reason.as_deref())
        .map_err(|e| DbError::Validation(e.to_string()))?;

    let updated = sqlx::query_as!(
        CrmLeadRecord,
        r#"
        UPDATE crm_leads
        SET status = $2,
            lost_reason = COALESCE($3, lost_reason),
            assigned_sales_id = COALESCE($4, assigned_sales_id),
            notes = COALESCE($5, notes),
            updated_at = NOW()
        WHERE id = $1
        RETURNING
            id, lead_code, full_name, company_name, customer_type, phone, email,
            installation_address, latitude, longitude, branch_id, desired_package_id,
            channel, assigned_sales_id, status, lost_reason, nearest_odp_id,
            estimated_cable_meters, converted_customer_id, converted_subscription_id,
            notes, created_at, updated_at
        "#,
        lead_id,
        input.to_status.as_str(),
        input.lost_reason,
        input.assigned_sales_id,
        input.notes,
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(map_pg_err)?;

    tx.commit().await?;
    Ok(updated)
}

/// Converts a `qualified` CRM lead into a Customer, Service Location, and Subscription in
/// `pending_install` status atomically.
pub async fn convert_lead_to_subscription(
    pool: &PgPool,
    lead_id: Uuid,
    input: ConvertLeadInput,
) -> Result<LeadConversionOutcome, DbError> {
    let req_id = input.request_id.trim();
    if req_id.is_empty() {
        return Err(DbError::Validation("request_id is required".into()));
    }

    let mut tx = pool.begin().await?;

    let lead = sqlx::query_as!(
        CrmLeadRecord,
        r#"
        SELECT
            id, lead_code, full_name, company_name, customer_type, phone, email,
            installation_address, latitude, longitude, branch_id, desired_package_id,
            channel, assigned_sales_id, status, lost_reason, nearest_odp_id,
            estimated_cable_meters, converted_customer_id, converted_subscription_id,
            notes, created_at, updated_at
        FROM crm_leads
        WHERE id = $1
        FOR UPDATE
        "#,
        lead_id
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| DbError::Validation(format!("lead {lead_id} not found")))?;

    let current =
        LeadStatus::parse(&lead.status).map_err(|e| DbError::Validation(e.to_string()))?;
    validate_lead_transition(current, LeadStatus::Converted, None)
        .map_err(|e| DbError::Validation(e.to_string()))?;

    let package_id = input
        .package_id
        .or(lead.desired_package_id)
        .ok_or_else(|| DbError::Validation("package_id is required to convert lead".into()))?;

    let lock_in_months = input.lock_in_months.unwrap_or(0);
    if lock_in_months < 0 {
        return Err(DbError::Validation(
            "lock_in_months must be non-negative".into(),
        ));
    }
    let contract_start = input
        .contract_start_date
        .unwrap_or_else(|| Utc::now().date_naive());
    let contract_end = if lock_in_months > 0 {
        Some(add_contract_months(contract_start, lock_in_months as u32))
    } else {
        None
    };
    let penalty_pct = input
        .early_termination_penalty_percent
        .unwrap_or_else(|| Decimal::from(100));

    let short_uid = Uuid::new_v4().simple().to_string()[..8].to_uppercase();
    let customer_code = format!("CUST-{short_uid}");
    let subscription_code = format!("SUB-{short_uid}");

    let customer_id: Uuid = sqlx::query_scalar!(
        r#"
        INSERT INTO customers (
            customer_code, customer_type, full_name, company_name, phone, email, billing_address
        )
        VALUES ($1, $2, $3, $4, $5, $6, $7)
        RETURNING id
        "#,
        customer_code,
        lead.customer_type,
        lead.full_name,
        lead.company_name,
        lead.phone,
        lead.email,
        lead.installation_address,
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(map_pg_err)?;

    let service_location_id: Uuid = sqlx::query_scalar!(
        r#"
        INSERT INTO customer_service_locations (
            customer_id, branch_id, site_label, installation_address
        )
        VALUES ($1, $2, 'Primary Site', $3)
        RETURNING id
        "#,
        customer_id,
        lead.branch_id,
        lead.installation_address,
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(map_pg_err)?;

    let subscription_id: Uuid = sqlx::query_scalar!(
        r#"
        INSERT INTO subscriptions (
            subscription_code, customer_id, service_location_id, package_id, status,
            lock_in_months, contract_start_date, contract_end_date, early_termination_penalty_percent
        )
        VALUES ($1, $2, $3, $4, 'pending_install', $5, $6, $7, $8)
        RETURNING id
        "#,
        subscription_code,
        customer_id,
        service_location_id,
        package_id,
        lock_in_months,
        contract_start,
        contract_end,
        penalty_pct,
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(map_pg_err)?;

    sqlx::query!(
        r#"
        INSERT INTO subscription_status_history (
            subscription_id, from_status, to_status, effective_date, reason, changed_by, request_id
        )
        VALUES ($1, NULL, 'pending_install', NOW(), $2, $3, $4)
        "#,
        subscription_id,
        format!("Auto-created from converted lead {}", lead.lead_code),
        input.actor_id,
        req_id,
    )
    .execute(&mut *tx)
    .await?;

    let updated_lead = sqlx::query_as!(
        CrmLeadRecord,
        r#"
        UPDATE crm_leads
        SET status = 'converted',
            converted_customer_id = $2,
            converted_subscription_id = $3,
            updated_at = NOW()
        WHERE id = $1
        RETURNING
            id, lead_code, full_name, company_name, customer_type, phone, email,
            installation_address, latitude, longitude, branch_id, desired_package_id,
            channel, assigned_sales_id, status, lost_reason, nearest_odp_id,
            estimated_cable_meters, converted_customer_id, converted_subscription_id,
            notes, created_at, updated_at
        "#,
        lead_id,
        customer_id,
        subscription_id,
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(map_pg_err)?;

    OutboxRepo::enqueue_in_tx(
        &mut tx,
        NewOutboxEvent {
            aggregate_type: "lead".to_string(),
            aggregate_id: lead_id.to_string(),
            event_type: "crm.lead.converted".to_string(),
            subject: "telcore.crm.lead.converted".to_string(),
            trace_id: req_id.to_string(),
            payload: json!({
                "lead_id": lead_id,
                "lead_code": updated_lead.lead_code,
                "customer_id": customer_id,
                "subscription_id": subscription_id,
                "subscription_status": "pending_install",
            }),
            max_attempts: 5,
        },
    )
    .await?;

    AuditRepo::append_in_tx(
        &mut tx,
        NewAuditLog {
            actor_id: input.actor_id,
            actor_username: input.actor_username,
            branch_id: Some(lead.branch_id),
            action: "crm_lead.converted".to_string(),
            resource_type: "crm_lead".to_string(),
            resource_id: lead_id.to_string(),
            ip_address: None,
            request_id: req_id.to_string(),
            before_payload: Some(json!({ "status": lead.status })),
            after_payload: Some(json!({
                "status": "converted",
                "customer_id": customer_id,
                "subscription_id": subscription_id,
                "subscription_status": "pending_install",
            })),
        },
    )
    .await?;

    tx.commit().await?;

    Ok(LeadConversionOutcome {
        lead: updated_lead,
        customer_id,
        service_location_id,
        subscription_id,
        subscription_status: "pending_install".to_string(),
    })
}

pub async fn submit_service_change(
    pool: &PgPool,
    input: SubmitServiceChangeInput,
) -> Result<ServiceChangeRecord, DbError> {
    let req_id = input.request_id.trim();
    if req_id.is_empty() {
        return Err(DbError::Validation("request_id is required".into()));
    }

    let mut tx = pool.begin().await?;
    let sub = sqlx::query!(
        r#"
        SELECT s.id, s.status, s.package_id, sp.mrc_amount AS current_mrc
        FROM subscriptions s
        JOIN service_packages sp ON sp.id = s.package_id
        WHERE s.id = $1
        FOR UPDATE OF s
        "#,
        input.subscription_id
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| {
        DbError::Validation(format!("subscription {} not found", input.subscription_id))
    })?;

    let effective_mode = input
        .effective_mode
        .unwrap_or(ServiceChangeEffectiveMode::ImmediateProrata);
    let mut from_package_id = Some(sub.package_id);
    let mut to_package_id = input.target_package_id;
    let mut prorata_delta = Decimal::ZERO;
    let status: &str;

    match input.change_type {
        ServiceChangeType::Upgrade | ServiceChangeType::Downgrade => {
            let target_pkg_id = input.target_package_id.ok_or_else(|| {
                DbError::Validation("target_package_id is required for upgrade/downgrade".into())
            })?;
            if target_pkg_id == sub.package_id {
                return Err(DbError::Validation(
                    "target_package_id must differ from current package".into(),
                ));
            }
            let target_mrc: Option<Decimal> = sqlx::query_scalar!(
                r#"SELECT mrc_amount FROM service_packages WHERE id = $1"#,
                target_pkg_id
            )
            .fetch_optional(&mut *tx)
            .await?;
            let Some(target_mrc) = target_mrc else {
                return Err(DbError::Validation(format!(
                    "target package {target_pkg_id} not found"
                )));
            };

            if effective_mode == ServiceChangeEffectiveMode::ImmediateProrata {
                let eff_date = input
                    .effective_date
                    .unwrap_or_else(|| Utc::now().date_naive());
                let cycle_days = days_in_month(eff_date.year(), eff_date.month())
                    .map_err(|e| DbError::Validation(e.to_string()))?;
                let remaining_days = (cycle_days - eff_date.day() + 1).max(1);
                prorata_delta = ((target_mrc - sub.current_mrc) * Decimal::from(remaining_days)
                    / Decimal::from(cycle_days))
                .round_dp(4);

                sqlx::query!(
                    r#"UPDATE subscriptions SET package_id = $2, updated_at = NOW() WHERE id = $1"#,
                    sub.id,
                    target_pkg_id,
                )
                .execute(&mut *tx)
                .await?;

                OutboxRepo::enqueue_in_tx(
                    &mut tx,
                    NewOutboxEvent {
                        aggregate_type: "subscription".to_string(),
                        aggregate_id: sub.id.to_string(),
                        event_type: "service.plan_changed".to_string(),
                        subject: "telcore.network.service.plan_changed".to_string(),
                        trace_id: req_id.to_string(),
                        payload: json!({
                            "subscription_id": sub.id,
                            "from_package_id": sub.package_id,
                            "to_package_id": target_pkg_id,
                            "prorata_delta_amount": prorata_delta.to_string(),
                        }),
                        max_attempts: 5,
                    },
                )
                .await?;
                status = "applied";
            } else {
                status = "scheduled";
            }
        }
        ServiceChangeType::Relocation => {
            from_package_id = None;
            to_package_id = None;
            let new_addr = input
                .new_address
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    DbError::Validation("new_address is required for relocation".into())
                })?;
            OutboxRepo::enqueue_in_tx(
                &mut tx,
                NewOutboxEvent {
                    aggregate_type: "subscription".to_string(),
                    aggregate_id: sub.id.to_string(),
                    event_type: "work_order.relocation_requested".to_string(),
                    subject: "telcore.fsm.work_order.relocation_requested".to_string(),
                    trace_id: req_id.to_string(),
                    payload: json!({
                        "subscription_id": sub.id,
                        "new_address": new_addr,
                        "new_latitude": input.new_latitude,
                        "new_longitude": input.new_longitude,
                        "reason": input.reason,
                    }),
                    max_attempts: 5,
                },
            )
            .await?;
            status = "work_order_triggered";
        }
        ServiceChangeType::TemporarySuspend => {
            from_package_id = None;
            to_package_id = None;
            let start = input.suspend_start_date.ok_or_else(|| {
                DbError::Validation("suspend_start_date is required for temporary_suspend".into())
            })?;
            let end = input.suspend_end_date.ok_or_else(|| {
                DbError::Validation("suspend_end_date is required for temporary_suspend".into())
            })?;
            if end < start {
                return Err(DbError::Validation(
                    "suspend_end_date must be >= suspend_start_date".into(),
                ));
            }
            if sub.status != "active" {
                return Err(DbError::Validation(format!(
                    "temporary_suspend requires active subscription, got '{}'",
                    sub.status
                )));
            }

            sqlx::query!(
                r#"UPDATE subscriptions SET status = 'suspended', updated_at = NOW() WHERE id = $1"#,
                sub.id
            )
            .execute(&mut *tx)
            .await?;

            sqlx::query!(
                r#"
                INSERT INTO subscription_status_history (
                    subscription_id, from_status, to_status, effective_date, reason, changed_by, request_id
                )
                VALUES ($1, 'active', 'suspended', NOW(), $2, $3, $4)
                "#,
                sub.id,
                format!("Temporary suspend ({start}..{end})"),
                input.requested_by,
                req_id,
            )
            .execute(&mut *tx)
            .await?;

            OutboxRepo::enqueue_in_tx(
                &mut tx,
                NewOutboxEvent {
                    aggregate_type: "subscription".to_string(),
                    aggregate_id: sub.id.to_string(),
                    event_type: "service.suspended".to_string(),
                    subject: "telcore.network.service.suspended".to_string(),
                    trace_id: req_id.to_string(),
                    payload: json!({
                        "subscription_id": sub.id,
                        "reason": "temporary_suspend",
                        "suspend_start_date": start,
                        "suspend_end_date": end,
                    }),
                    max_attempts: 5,
                },
            )
            .await?;
            status = "applied";
        }
    }

    let rec = sqlx::query_as!(
        ServiceChangeRecord,
        r#"
        INSERT INTO service_change_requests (
            subscription_id, change_type, effective_mode, from_package_id, to_package_id,
            prorata_delta_amount, new_address, new_latitude, new_longitude,
            suspend_start_date, suspend_end_date, status, reason, requested_by, request_id
        )
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15)
        RETURNING
            id, subscription_id, change_type, effective_mode, from_package_id, to_package_id,
            prorata_delta_amount, new_address, new_latitude, new_longitude,
            suspend_start_date, suspend_end_date, status, reason, requested_by, request_id,
            created_at, updated_at
        "#,
        sub.id,
        input.change_type.as_str(),
        effective_mode.as_str(),
        from_package_id,
        to_package_id,
        prorata_delta,
        input.new_address,
        input.new_latitude,
        input.new_longitude,
        input.suspend_start_date,
        input.suspend_end_date,
        status,
        input.reason,
        input.requested_by,
        req_id,
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(map_pg_err)?;

    tx.commit().await?;
    Ok(rec)
}

pub async fn list_service_changes(
    pool: &PgPool,
    subscription_id: Option<Uuid>,
) -> Result<Vec<ServiceChangeRecord>, DbError> {
    let rows = sqlx::query_as!(
        ServiceChangeRecord,
        r#"
        SELECT
            id, subscription_id, change_type, effective_mode, from_package_id, to_package_id,
            prorata_delta_amount, new_address, new_latitude, new_longitude,
            suspend_start_date, suspend_end_date, status, reason, requested_by, request_id,
            created_at, updated_at
        FROM service_change_requests
        WHERE ($1::uuid IS NULL OR subscription_id = $1)
        ORDER BY created_at DESC
        LIMIT 200
        "#,
        subscription_id,
    )
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

pub async fn calculate_subscription_early_termination(
    pool: &PgPool,
    subscription_id: Uuid,
    termination_date: NaiveDate,
) -> Result<EarlyTerminationPenalty, DbError> {
    let row = sqlx::query!(
        r#"
        SELECT
            s.lock_in_months,
            s.contract_start_date,
            s.early_termination_penalty_percent,
            sp.mrc_amount
        FROM subscriptions s
        JOIN service_packages sp ON sp.id = s.package_id
        WHERE s.id = $1
        "#,
        subscription_id
    )
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| DbError::Validation(format!("subscription {subscription_id} not found")))?;

    let start = row.contract_start_date.unwrap_or(termination_date);
    calculate_early_termination_penalty(
        row.mrc_amount,
        start,
        row.lock_in_months as u32,
        termination_date,
        row.early_termination_penalty_percent,
    )
    .map_err(|e| DbError::Validation(e.to_string()))
}

pub async fn generate_baa_certificate(
    pool: &PgPool,
    input: GenerateBaaInput,
) -> Result<(ActivationCertificateRecord, Vec<u8>), DbError> {
    let tech = input.technician_name.trim();
    if tech.is_empty() {
        return Err(DbError::Validation("technician_name is required".into()));
    }
    let signer = input.customer_signer_name.trim();
    if signer.is_empty() {
        return Err(DbError::Validation(
            "customer_signer_name is required".into(),
        ));
    }

    let mut tx = pool.begin().await?;
    let info = sqlx::query!(
        r#"
        SELECT
            s.id AS subscription_id,
            s.subscription_code,
            s.lock_in_months,
            c.customer_code,
            c.full_name AS customer_name,
            l.installation_address,
            sp.name AS package_name,
            sp.download_mbps,
            sp.upload_mbps,
            o.code AS "odp_code?",
            a.port_number AS "odp_port?"
        FROM subscriptions s
        JOIN customers c ON c.id = s.customer_id
        JOIN customer_service_locations l ON l.id = s.service_location_id
        JOIN service_packages sp ON sp.id = s.package_id
        LEFT JOIN subscription_odp_assignments a
            ON a.subscription_id = s.id AND a.status = 'active'
        LEFT JOIN odp_boxes o ON o.id = a.odp_id
        WHERE s.id = $1
        "#,
        input.subscription_id
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| {
        DbError::Validation(format!("subscription {} not found", input.subscription_id))
    })?;

    let lock_in = input.lock_in_months.unwrap_or(info.lock_in_months).max(0);
    if input.lock_in_months.is_some() {
        let end_date = if lock_in > 0 {
            Some(add_contract_months(input.activation_date, lock_in as u32))
        } else {
            None
        };
        sqlx::query!(
            r#"
            UPDATE subscriptions
            SET lock_in_months = $2,
                contract_start_date = $3,
                contract_end_date = $4,
                updated_at = NOW()
            WHERE id = $1
            "#,
            info.subscription_id,
            lock_in,
            input.activation_date,
            end_date,
        )
        .execute(&mut *tx)
        .await?;
    }

    let baa_number = format!(
        "BAA/{:04}/{:02}/{}",
        input.activation_date.year(),
        input.activation_date.month(),
        Uuid::new_v4().simple().to_string()[..6].to_uppercase()
    );

    let doc = BaaDocument {
        baa_number: baa_number.clone(),
        activation_date: input.activation_date,
        customer_code: info.customer_code,
        customer_name: info.customer_name,
        subscription_code: info.subscription_code,
        installation_address: info.installation_address,
        package_name: info.package_name,
        bandwidth_label: format!("{}/{} Mbps", info.download_mbps, info.upload_mbps),
        odp_code: info.odp_code.clone(),
        odp_port: info.odp_port,
        lock_in_months: lock_in as u32,
        technician_name: tech.to_string(),
        customer_signer_name: signer.to_string(),
    };
    let pdf_bytes = render_baa_pdf(&doc);
    let pdf_sha256 = sha256_hex(&pdf_bytes);

    let record = sqlx::query_as!(
        ActivationCertificateRecord,
        r#"
        INSERT INTO activation_certificates (
            baa_number, subscription_id, activation_date, technician_name,
            customer_signer_name, odp_code, odp_port, lock_in_months,
            pdf_size_bytes, pdf_sha256, created_by
        )
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)
        RETURNING
            id, baa_number, subscription_id, activation_date, technician_name,
            customer_signer_name, odp_code, odp_port, lock_in_months,
            pdf_size_bytes, pdf_sha256, created_by, created_at
        "#,
        baa_number,
        info.subscription_id,
        input.activation_date,
        tech,
        signer,
        info.odp_code,
        info.odp_port,
        lock_in,
        pdf_bytes.len() as i32,
        pdf_sha256,
        input.created_by,
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(map_pg_err)?;

    AuditRepo::append_in_tx(
        &mut tx,
        NewAuditLog {
            actor_id: input.created_by,
            actor_username: input.actor_username,
            branch_id: None,
            action: "baa.generated".to_string(),
            resource_type: "activation_certificate".to_string(),
            resource_id: record.id.to_string(),
            ip_address: None,
            request_id: input.request_id,
            before_payload: None,
            after_payload: Some(json!({
                "baa_number": record.baa_number,
                "subscription_id": record.subscription_id,
                "lock_in_months": record.lock_in_months,
                "pdf_sha256": record.pdf_sha256,
            })),
        },
    )
    .await?;

    tx.commit().await?;
    Ok((record, pdf_bytes))
}

pub async fn list_baa_certificates(
    pool: &PgPool,
    subscription_id: Option<Uuid>,
) -> Result<Vec<ActivationCertificateRecord>, DbError> {
    let rows = sqlx::query_as!(
        ActivationCertificateRecord,
        r#"
        SELECT
            id, baa_number, subscription_id, activation_date, technician_name,
            customer_signer_name, odp_code, odp_port, lock_in_months,
            pdf_size_bytes, pdf_sha256, created_by, created_at
        FROM activation_certificates
        WHERE ($1::uuid IS NULL OR subscription_id = $1)
        ORDER BY created_at DESC
        LIMIT 200
        "#,
        subscription_id,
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

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).expect("valid date")
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn odp_gps_coverage_returns_nearest_odps_with_accurate_available_ports(pool: PgPool) {
        let branch_id: Uuid = sqlx::query_scalar!(
            "INSERT INTO branches (code, name) VALUES ('CRM-MDN', 'Medan') RETURNING id"
        )
        .fetch_one(&pool)
        .await
        .expect("branch");

        let pop_id: Uuid = sqlx::query_scalar!(
            "INSERT INTO network_pops (branch_id, code, name) VALUES ($1, 'POP-MDN-1', 'POP Medan') RETURNING id",
            branch_id
        )
        .fetch_one(&pool)
        .await
        .expect("pop");

        let dev_id: Uuid = sqlx::query_scalar!(
            "INSERT INTO network_devices (pop_id, code, name, role, vendor, management_ip)
             VALUES ($1, 'OLT-MDN-1', 'OLT 1', 'olt', 'Huawei', '10.10.0.1'::inet) RETURNING id",
            pop_id
        )
        .fetch_one(&pool)
        .await
        .expect("dev");

        let pon_id: Uuid = sqlx::query_scalar!(
            "INSERT INTO olt_pon_ports (olt_device_id, slot_number, port_number, label)
             VALUES ($1, 1, 1, 'gpon-1/1') RETURNING id",
            dev_id
        )
        .fetch_one(&pool)
        .await
        .expect("pon");

        let odc_id: Uuid = sqlx::query_scalar!(
            "INSERT INTO odc_cabinets (pop_id, olt_pon_port_id, code, name, splitter_ratio)
             VALUES ($1, $2, 'ODC-MDN-1', 'ODC 1', '1:4') RETURNING id",
            pop_id,
            pon_id
        )
        .fetch_one(&pool)
        .await
        .expect("odc");

        // ODP-NEAR (~111m away, capacity 8, 1 active port -> 7 available)
        let odp_near: Uuid = sqlx::query_scalar!(
            "INSERT INTO odp_boxes (odc_id, code, name, splitter_ratio, port_capacity, latitude, longitude, address)
             VALUES ($1, 'ODP-NEAR', 'ODP Dekat', '1:8', 8, 3.596200, 98.672200, 'Jl. Dekat') RETURNING id",
            odc_id
        )
        .fetch_one(&pool)
        .await
        .expect("odp near");

        // ODP-FAR (~444m away, capacity 8, 0 used -> 8 available)
        let _odp_far: Uuid = sqlx::query_scalar!(
            "INSERT INTO odp_boxes (odc_id, code, name, splitter_ratio, port_capacity, latitude, longitude, address)
             VALUES ($1, 'ODP-FAR', 'ODP Jauh', '1:8', 8, 3.599200, 98.672200, 'Jl. Jauh') RETURNING id",
            odc_id
        )
        .fetch_one(&pool)
        .await
        .expect("odp far");

        // Assign 1 active subscription to ODP-NEAR port 1
        let pkg_id: Uuid = sqlx::query_scalar!(
            "INSERT INTO service_packages (code, name, download_mbps, upload_mbps, otc_amount, mrc_amount, sla_tier, radius_profile)
             VALUES ('CRM-P1', 'Fiber 50', 50, 50, 0, 250000, 'silver', 'prof-50') RETURNING id"
        )
        .fetch_one(&pool)
        .await
        .expect("pkg");
        let cust_id: Uuid = sqlx::query_scalar!(
            "INSERT INTO customers (customer_code, customer_type, full_name, phone, billing_address)
             VALUES ('CRM-C1', 'residential', 'Existing User', '0812000111', 'Medan') RETURNING id"
        )
        .fetch_one(&pool)
        .await
        .expect("cust");
        let loc_id: Uuid = sqlx::query_scalar!(
            "INSERT INTO customer_service_locations (customer_id, branch_id, site_label, installation_address)
             VALUES ($1, $2, 'Home', 'Medan') RETURNING id",
            cust_id,
            branch_id
        )
        .fetch_one(&pool)
        .await
        .expect("loc");
        let sub_id: Uuid = sqlx::query_scalar!(
            "INSERT INTO subscriptions (subscription_code, customer_id, service_location_id, package_id, status)
             VALUES ('CRM-S1', $1, $2, $3, 'active') RETURNING id",
            cust_id,
            loc_id,
            pkg_id
        )
        .fetch_one(&pool)
        .await
        .expect("sub");
        sqlx::query!(
            "INSERT INTO subscription_odp_assignments (subscription_id, odp_id, port_number, status)
             VALUES ($1, $2, 1, 'active')",
            sub_id,
            odp_near
        )
        .execute(&pool)
        .await
        .expect("assign odp");

        // Check coverage from (3.595200, 98.672200) within 1000m
        let results = check_odp_coverage(&pool, 3.595200, 98.672200, 1000.0, 5)
            .await
            .expect("check coverage");
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].code, "ODP-NEAR");
        assert_eq!(results[0].used_ports, 1);
        assert_eq!(results[0].available_ports, 7);
        assert!(results[0].straight_line_meters < results[1].straight_line_meters);
        assert_eq!(results[1].code, "ODP-FAR");
        assert_eq!(results[1].available_ports, 8);
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn lead_conversion_creates_pending_install_subscription_and_supports_changes_and_baa(
        pool: PgPool,
    ) {
        let branch_id: Uuid = sqlx::query_scalar!(
            "INSERT INTO branches (code, name) VALUES ('CRM-B2', 'Medan Barat') RETURNING id"
        )
        .fetch_one(&pool)
        .await
        .expect("branch");

        let pkg50: Uuid = sqlx::query_scalar!(
            "INSERT INTO service_packages (code, name, download_mbps, upload_mbps, otc_amount, mrc_amount, sla_tier, radius_profile)
             VALUES ('CRM-50', 'Fiber 50', 50, 50, 0, 300000, 'silver', 'prof-50') RETURNING id"
        )
        .fetch_one(&pool)
        .await
        .expect("pkg50");

        let pkg100: Uuid = sqlx::query_scalar!(
            "INSERT INTO service_packages (code, name, download_mbps, upload_mbps, otc_amount, mrc_amount, sla_tier, radius_profile)
             VALUES ('CRM-100', 'Fiber 100', 100, 100, 0, 450000, 'gold', 'prof-100') RETURNING id"
        )
        .fetch_one(&pool)
        .await
        .expect("pkg100");

        let lead = create_lead(
            &pool,
            CreateLeadInput {
                lead_code: Some("LD-TEST-01".into()),
                full_name: "Rina Kusuma".into(),
                company_name: None,
                customer_type: Some("residential".into()),
                phone: "081377778888".into(),
                email: Some("rina@example.com".into()),
                installation_address: "Jl. Iskandar Muda No. 5, Medan".into(),
                latitude: Some(dec("3.589000")),
                longitude: Some(dec("98.660000")),
                branch_id,
                desired_package_id: Some(pkg50),
                channel: LeadChannel::Whatsapp,
                assigned_sales_id: None,
                notes: Some("Tertarik paket 50Mbps".into()),
            },
        )
        .await
        .expect("create lead");
        assert_eq!(lead.status, "new");

        // Transition New -> Survey -> Qualified
        let lead = transition_lead(
            &pool,
            lead.id,
            TransitionLeadInput {
                to_status: LeadStatus::Survey,
                lost_reason: None,
                assigned_sales_id: None,
                notes: None,
            },
        )
        .await
        .expect("to survey");
        assert_eq!(lead.status, "survey");

        let lead = transition_lead(
            &pool,
            lead.id,
            TransitionLeadInput {
                to_status: LeadStatus::Qualified,
                lost_reason: None,
                assigned_sales_id: None,
                notes: None,
            },
        )
        .await
        .expect("to qualified");
        assert_eq!(lead.status, "qualified");

        // Convert Qualified -> Converted => automatically creates Pending Install subscription!
        let conv = convert_lead_to_subscription(
            &pool,
            lead.id,
            ConvertLeadInput {
                package_id: None,
                lock_in_months: Some(12),
                contract_start_date: Some(d(2026, 12, 1)),
                early_termination_penalty_percent: Some(dec("100")),
                actor_id: None,
                actor_username: Some("sales_1".into()),
                request_id: "req-conv-1".into(),
            },
        )
        .await
        .expect("convert lead");
        assert_eq!(conv.lead.status, "converted");
        assert_eq!(conv.subscription_status, "pending_install");

        let db_sub_status: String = sqlx::query_scalar!(
            "SELECT status FROM subscriptions WHERE id = $1",
            conv.subscription_id
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(db_sub_status, "pending_install");

        // Activate subscription, then test immediate prorata upgrade, relocation WO, and BAA PDF
        sqlx::query!(
            "UPDATE subscriptions SET status = 'active' WHERE id = $1",
            conv.subscription_id
        )
        .execute(&pool)
        .await
        .unwrap();

        let upgrade = submit_service_change(
            &pool,
            SubmitServiceChangeInput {
                subscription_id: conv.subscription_id,
                change_type: ServiceChangeType::Upgrade,
                effective_mode: Some(ServiceChangeEffectiveMode::ImmediateProrata),
                target_package_id: Some(pkg100),
                effective_date: Some(d(2026, 12, 16)),
                new_address: None,
                new_latitude: None,
                new_longitude: None,
                suspend_start_date: None,
                suspend_end_date: None,
                reason: Some("Butuh bandwidth lebih besar".into()),
                requested_by: None,
                request_id: "req-chg-1".into(),
            },
        )
        .await
        .expect("upgrade");
        assert_eq!(upgrade.status, "applied");
        assert!(upgrade.prorata_delta_amount > Decimal::ZERO);

        let reloc = submit_service_change(
            &pool,
            SubmitServiceChangeInput {
                subscription_id: conv.subscription_id,
                change_type: ServiceChangeType::Relocation,
                effective_mode: None,
                target_package_id: None,
                effective_date: None,
                new_address: Some("Jl. Sisingamangaraja No. 99, Medan".into()),
                new_latitude: Some(dec("3.570000")),
                new_longitude: Some(dec("98.690000")),
                suspend_start_date: None,
                suspend_end_date: None,
                reason: Some("Pindah rumah".into()),
                requested_by: None,
                request_id: "req-reloc-1".into(),
            },
        )
        .await
        .expect("relocation");
        assert_eq!(reloc.status, "work_order_triggered");

        // Early termination penalty (6 months remaining on 450,000 MRC after upgrade)
        let penalty =
            calculate_subscription_early_termination(&pool, conv.subscription_id, d(2027, 6, 1))
                .await
                .expect("penalty");
        assert_eq!(penalty.remaining_months, 6);
        assert_eq!(penalty.penalty_amount, dec("2700000.0000"));

        // Generate digital BAA PDF
        let (baa, pdf) = generate_baa_certificate(
            &pool,
            GenerateBaaInput {
                subscription_id: conv.subscription_id,
                activation_date: d(2026, 12, 20),
                technician_name: "Teknisi Andi".into(),
                customer_signer_name: "Rina Kusuma".into(),
                lock_in_months: Some(12),
                created_by: None,
                actor_username: Some("tech_1".into()),
                request_id: "req-baa-1".into(),
            },
        )
        .await
        .expect("baa");
        assert!(baa.baa_number.starts_with("BAA/2026/12/"));
        assert!(pdf.starts_with(b"%PDF-1.4\n"));
        assert_eq!(baa.pdf_size_bytes as usize, pdf.len());
    }
}
