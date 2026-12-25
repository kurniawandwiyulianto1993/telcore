pub mod kb_csat;
pub use kb_csat::*;

use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgPool;
use telcore_core::{
    compute_priority, evaluate_sla_status, should_dispatch_customer_notification,
    validate_attachment_key, validate_ticket_category, validate_ticket_transition,
    CommentVisibility, ImpactLevel, SlaCalendar, SlaClockSnapshot, SlaEscalationLevel,
    SlaPauseInterval, TicketStatus, TicketType, UrgencyLevel,
};
use uuid::Uuid;

use crate::DbError;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SlaPolicyRecord {
    pub id: Uuid,
    pub code: String,
    pub name: String,
    pub sla_tier: String,
    pub priority: String,
    pub calendar_mode: String,
    pub response_target_minutes: i32,
    pub resolution_target_minutes: i32,
    pub tz_offset_minutes: i32,
    pub work_start_hour: i32,
    pub work_end_hour: i32,
    pub is_active: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UpsertSlaPolicyInput {
    pub code: String,
    pub name: String,
    pub sla_tier: String,
    pub priority: String,
    pub calendar_mode: String,
    pub response_target_minutes: i32,
    pub resolution_target_minutes: i32,
    pub tz_offset_minutes: Option<i32>,
    pub work_start_hour: Option<i32>,
    pub work_end_hour: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SlaHolidayRecord {
    pub holiday_date: NaiveDate,
    pub description: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct TicketRecord {
    pub id: Uuid,
    pub ticket_number: String,
    pub ticket_type: String,
    pub category: String,
    pub subject: String,
    pub description: String,
    pub status: String,
    pub impact: String,
    pub urgency: String,
    pub priority: String,
    pub branch_id: Option<Uuid>,
    pub customer_id: Option<Uuid>,
    pub subscription_id: Option<Uuid>,
    pub serialized_device_id: Option<Uuid>,
    pub sla_policy_id: Option<Uuid>,
    pub calendar_mode: String,
    pub response_target_minutes: i32,
    pub resolution_target_minutes: i32,
    pub tz_offset_minutes: i32,
    pub work_start_hour: i32,
    pub work_end_hour: i32,
    pub first_response_at: Option<DateTime<Utc>>,
    pub resolved_at: Option<DateTime<Utc>>,
    pub closed_at: Option<DateTime<Utc>>,
    pub escalation_75_notified_at: Option<DateTime<Utc>>,
    pub escalation_90_notified_at: Option<DateTime<Utc>>,
    pub assigned_to: Option<Uuid>,
    pub created_by: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CreateTicketInput {
    pub ticket_type: TicketType,
    pub category: String,
    pub subject: String,
    pub description: String,
    pub impact: ImpactLevel,
    pub urgency: UrgencyLevel,
    pub branch_id: Option<Uuid>,
    pub customer_id: Option<Uuid>,
    pub subscription_id: Option<Uuid>,
    pub serialized_device_id: Option<Uuid>,
    pub sla_policy_code: Option<String>,
    pub assigned_to: Option<Uuid>,
    pub created_by: Option<Uuid>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TransitionTicketInput {
    pub to_status: TicketStatus,
    pub assigned_to: Option<Uuid>,
    pub pause_reason: Option<String>,
    pub actor_id: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct TicketCommentRecord {
    pub id: Uuid,
    pub ticket_id: Uuid,
    pub visibility: String,
    pub body: String,
    pub author_id: Option<Uuid>,
    pub customer_notified: bool,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AddTicketCommentInput {
    pub visibility: CommentVisibility,
    pub body: String,
    pub author_id: Option<Uuid>,
    pub trace_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TicketAttachmentRecord {
    pub id: Uuid,
    pub ticket_id: Uuid,
    pub comment_id: Option<Uuid>,
    pub file_name: String,
    pub content_type: String,
    pub storage_key: String,
    pub size_bytes: i64,
    pub uploaded_by: Option<Uuid>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AddTicketAttachmentInput {
    pub comment_id: Option<Uuid>,
    pub file_name: String,
    pub content_type: String,
    pub storage_key: String,
    pub size_bytes: i64,
    pub uploaded_by: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct TicketSlaEvaluation {
    pub ticket_id: Uuid,
    pub ticket_number: String,
    pub priority: String,
    pub status: String,
    pub response_sla: SlaClockSnapshot,
    pub resolution_sla: SlaClockSnapshot,
    pub escalation_75_triggered_now: bool,
    pub escalation_90_triggered_now: bool,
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

pub async fn list_sla_policies(pool: &PgPool) -> Result<Vec<SlaPolicyRecord>, DbError> {
    sqlx::query_as!(
        SlaPolicyRecord,
        r#"
        SELECT
            id, code, name, sla_tier, priority, calendar_mode,
            response_target_minutes, resolution_target_minutes,
            tz_offset_minutes, work_start_hour, work_end_hour,
            is_active, created_at, updated_at
        FROM sla_policies
        ORDER BY priority ASC, code ASC
        "#
    )
    .fetch_all(pool)
    .await
    .map_err(DbError::from)
}

pub async fn upsert_sla_policy(
    pool: &PgPool,
    input: UpsertSlaPolicyInput,
) -> Result<SlaPolicyRecord, DbError> {
    let code = input.code.trim().to_ascii_uppercase();
    if code.is_empty() {
        return Err(DbError::Validation("policy code is required".into()));
    }
    let tz = input.tz_offset_minutes.unwrap_or(420);
    let start_h = input.work_start_hour.unwrap_or(8);
    let end_h = input.work_end_hour.unwrap_or(17);

    sqlx::query_as!(
        SlaPolicyRecord,
        r#"
        INSERT INTO sla_policies (
            code, name, sla_tier, priority, calendar_mode,
            response_target_minutes, resolution_target_minutes,
            tz_offset_minutes, work_start_hour, work_end_hour
        )
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
        ON CONFLICT (code) DO UPDATE SET
            name = EXCLUDED.name,
            sla_tier = EXCLUDED.sla_tier,
            priority = EXCLUDED.priority,
            calendar_mode = EXCLUDED.calendar_mode,
            response_target_minutes = EXCLUDED.response_target_minutes,
            resolution_target_minutes = EXCLUDED.resolution_target_minutes,
            tz_offset_minutes = EXCLUDED.tz_offset_minutes,
            work_start_hour = EXCLUDED.work_start_hour,
            work_end_hour = EXCLUDED.work_end_hour,
            updated_at = NOW()
        RETURNING
            id, code, name, sla_tier, priority, calendar_mode,
            response_target_minutes, resolution_target_minutes,
            tz_offset_minutes, work_start_hour, work_end_hour,
            is_active, created_at, updated_at
        "#,
        code,
        input.name.trim(),
        input.sla_tier.trim().to_ascii_lowercase(),
        input.priority.trim().to_ascii_lowercase(),
        input.calendar_mode.trim().to_ascii_lowercase(),
        input.response_target_minutes,
        input.resolution_target_minutes,
        tz,
        start_h,
        end_h,
    )
    .fetch_one(pool)
    .await
    .map_err(map_pg_err)
}

pub async fn upsert_sla_holiday(
    pool: &PgPool,
    holiday_date: NaiveDate,
    description: &str,
) -> Result<SlaHolidayRecord, DbError> {
    let desc = description.trim();
    if desc.is_empty() {
        return Err(DbError::Validation(
            "holiday description is required".into(),
        ));
    }
    sqlx::query_as!(
        SlaHolidayRecord,
        r#"
        INSERT INTO sla_holidays (holiday_date, description)
        VALUES ($1, $2)
        ON CONFLICT (holiday_date) DO UPDATE SET description = EXCLUDED.description
        RETURNING holiday_date, description, created_at
        "#,
        holiday_date,
        desc,
    )
    .fetch_one(pool)
    .await
    .map_err(map_pg_err)
}

pub async fn create_ticket(
    pool: &PgPool,
    input: CreateTicketInput,
) -> Result<TicketRecord, DbError> {
    validate_ticket_category(input.ticket_type, &input.category)
        .map_err(|e| DbError::Validation(e.to_string()))?;
    let subject = input.subject.trim();
    if subject.is_empty() {
        return Err(DbError::Validation("ticket subject is required".into()));
    }
    let description = input.description.trim();
    if description.is_empty() {
        return Err(DbError::Validation("ticket description is required".into()));
    }

    let priority = compute_priority(input.impact, input.urgency);

    // Resolve SLA policy: explicit code -> subscription package sla_tier + priority -> default priority policy
    let policy = if let Some(code) = input.sla_policy_code.as_deref() {
        sqlx::query_as!(
            SlaPolicyRecord,
            r#"
            SELECT
                id, code, name, sla_tier, priority, calendar_mode,
                response_target_minutes, resolution_target_minutes,
                tz_offset_minutes, work_start_hour, work_end_hour,
                is_active, created_at, updated_at
            FROM sla_policies
            WHERE code = $1 AND is_active = TRUE
            "#,
            code.trim().to_ascii_uppercase()
        )
        .fetch_optional(pool)
        .await?
        .ok_or_else(|| DbError::Validation(format!("SLA policy not found: {code}")))?
    } else {
        let mut tier_opt: Option<String> = None;
        if let Some(sub_id) = input.subscription_id {
            tier_opt = sqlx::query_scalar!(
                r#"
                SELECT p.sla_tier
                FROM subscriptions s
                JOIN service_packages p ON p.id = s.package_id
                WHERE s.id = $1
                "#,
                sub_id
            )
            .fetch_optional(pool)
            .await?;
        }

        let matched = if let Some(tier) = tier_opt {
            sqlx::query_as!(
                SlaPolicyRecord,
                r#"
                SELECT
                    id, code, name, sla_tier, priority, calendar_mode,
                    response_target_minutes, resolution_target_minutes,
                    tz_offset_minutes, work_start_hour, work_end_hour,
                    is_active, created_at, updated_at
                FROM sla_policies
                WHERE sla_tier = $1 AND priority = $2 AND is_active = TRUE
                ORDER BY created_at ASC
                LIMIT 1
                "#,
                tier,
                priority.as_str(),
            )
            .fetch_optional(pool)
            .await?
        } else {
            None
        };

        match matched {
            Some(p) => p,
            None => {
                sqlx::query_as!(
                    SlaPolicyRecord,
                    r#"
                SELECT
                    id, code, name, sla_tier, priority, calendar_mode,
                    response_target_minutes, resolution_target_minutes,
                    tz_offset_minutes, work_start_hour, work_end_hour,
                    is_active, created_at, updated_at
                FROM sla_policies
                WHERE priority = $1 AND is_active = TRUE
                ORDER BY (sla_tier = 'standard') DESC, created_at ASC
                LIMIT 1
                "#,
                    priority.as_str(),
                )
                .fetch_one(pool)
                .await?
            }
        }
    };

    let prefix = match input.ticket_type {
        TicketType::Incident => "INC",
        TicketType::ServiceRequest => "SR",
    };
    let ticket_number = format!(
        "{prefix}-{}-{}",
        Utc::now().format("%Y%m%d"),
        Uuid::new_v4().simple().to_string()[..8].to_ascii_uppercase()
    );
    let initial_status = if input.assigned_to.is_some() {
        "assigned"
    } else {
        "new"
    };

    sqlx::query_as!(
        TicketRecord,
        r#"
        INSERT INTO tickets (
            ticket_number, ticket_type, category, subject, description, status,
            impact, urgency, priority, branch_id, customer_id, subscription_id,
            serialized_device_id, sla_policy_id, calendar_mode,
            response_target_minutes, resolution_target_minutes,
            tz_offset_minutes, work_start_hour, work_end_hour,
            assigned_to, created_by
        )
        VALUES (
            $1, $2, $3, $4, $5, $6,
            $7, $8, $9, $10, $11, $12,
            $13, $14, $15,
            $16, $17,
            $18, $19, $20,
            $21, $22
        )
        RETURNING
            id, ticket_number, ticket_type, category, subject, description, status,
            impact, urgency, priority, branch_id, customer_id, subscription_id,
            serialized_device_id, sla_policy_id, calendar_mode,
            response_target_minutes, resolution_target_minutes,
            tz_offset_minutes, work_start_hour, work_end_hour,
            first_response_at, resolved_at, closed_at,
            escalation_75_notified_at, escalation_90_notified_at,
            assigned_to, created_by, created_at, updated_at
        "#,
        ticket_number,
        input.ticket_type.as_str(),
        input.category.trim().to_ascii_lowercase(),
        subject,
        description,
        initial_status,
        input.impact.as_str(),
        input.urgency.as_str(),
        priority.as_str(),
        input.branch_id,
        input.customer_id,
        input.subscription_id,
        input.serialized_device_id,
        policy.id,
        policy.calendar_mode,
        policy.response_target_minutes,
        policy.resolution_target_minutes,
        policy.tz_offset_minutes,
        policy.work_start_hour,
        policy.work_end_hour,
        input.assigned_to,
        input.created_by,
    )
    .fetch_one(pool)
    .await
    .map_err(map_pg_err)
}

pub async fn get_ticket(pool: &PgPool, ticket_id: Uuid) -> Result<Option<TicketRecord>, DbError> {
    sqlx::query_as!(
        TicketRecord,
        r#"
        SELECT
            id, ticket_number, ticket_type, category, subject, description, status,
            impact, urgency, priority, branch_id, customer_id, subscription_id,
            serialized_device_id, sla_policy_id, calendar_mode,
            response_target_minutes, resolution_target_minutes,
            tz_offset_minutes, work_start_hour, work_end_hour,
            first_response_at, resolved_at, closed_at,
            escalation_75_notified_at, escalation_90_notified_at,
            assigned_to, created_by, created_at, updated_at
        FROM tickets
        WHERE id = $1
        "#,
        ticket_id
    )
    .fetch_optional(pool)
    .await
    .map_err(DbError::from)
}

pub async fn list_tickets(
    pool: &PgPool,
    ticket_type: Option<&str>,
    status: Option<&str>,
    priority: Option<&str>,
    subscription_id: Option<Uuid>,
) -> Result<Vec<TicketRecord>, DbError> {
    sqlx::query_as!(
        TicketRecord,
        r#"
        SELECT
            id, ticket_number, ticket_type, category, subject, description, status,
            impact, urgency, priority, branch_id, customer_id, subscription_id,
            serialized_device_id, sla_policy_id, calendar_mode,
            response_target_minutes, resolution_target_minutes,
            tz_offset_minutes, work_start_hour, work_end_hour,
            first_response_at, resolved_at, closed_at,
            escalation_75_notified_at, escalation_90_notified_at,
            assigned_to, created_by, created_at, updated_at
        FROM tickets
        WHERE ($1::text IS NULL OR ticket_type = $1)
          AND ($2::text IS NULL OR status = $2)
          AND ($3::text IS NULL OR priority = $3)
          AND ($4::uuid IS NULL OR subscription_id = $4)
        ORDER BY created_at DESC
        "#,
        ticket_type,
        status,
        priority,
        subscription_id,
    )
    .fetch_all(pool)
    .await
    .map_err(DbError::from)
}

pub async fn transition_ticket(
    pool: &PgPool,
    ticket_id: Uuid,
    input: TransitionTicketInput,
) -> Result<TicketRecord, DbError> {
    let mut tx = pool.begin().await?;
    let cur = sqlx::query_as!(
        TicketRecord,
        r#"
        SELECT
            id, ticket_number, ticket_type, category, subject, description, status,
            impact, urgency, priority, branch_id, customer_id, subscription_id,
            serialized_device_id, sla_policy_id, calendar_mode,
            response_target_minutes, resolution_target_minutes,
            tz_offset_minutes, work_start_hour, work_end_hour,
            first_response_at, resolved_at, closed_at,
            escalation_75_notified_at, escalation_90_notified_at,
            assigned_to, created_by, created_at, updated_at
        FROM tickets
        WHERE id = $1
        FOR UPDATE
        "#,
        ticket_id
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| DbError::Validation("ticket not found".into()))?;

    let from_status =
        TicketStatus::parse(&cur.status).map_err(|e| DbError::Validation(e.to_string()))?;
    validate_ticket_transition(from_status, input.to_status)
        .map_err(|e| DbError::Validation(e.to_string()))?;

    let now = Utc::now();

    // Handle SLA pause / resume on PendingCustomer
    if input.to_status == TicketStatus::PendingCustomer
        && from_status != TicketStatus::PendingCustomer
    {
        sqlx::query!(
            r#"
            INSERT INTO ticket_sla_pauses (ticket_id, paused_at, reason)
            VALUES ($1, $2, $3)
            "#,
            ticket_id,
            now,
            input.pause_reason,
        )
        .execute(&mut *tx)
        .await
        .map_err(map_pg_err)?;
    } else if from_status == TicketStatus::PendingCustomer
        && input.to_status != TicketStatus::PendingCustomer
    {
        sqlx::query!(
            r#"
            UPDATE ticket_sla_pauses
            SET resumed_at = $2
            WHERE ticket_id = $1 AND resumed_at IS NULL
            "#,
            ticket_id,
            now,
        )
        .execute(&mut *tx)
        .await
        .map_err(map_pg_err)?;
    }

    let first_response_at = if cur.first_response_at.is_none()
        && matches!(
            input.to_status,
            TicketStatus::InProgress | TicketStatus::PendingCustomer | TicketStatus::Resolved
        ) {
        Some(now)
    } else {
        cur.first_response_at
    };
    let resolved_at = if input.to_status == TicketStatus::Resolved {
        Some(now)
    } else if input.to_status == TicketStatus::InProgress {
        None
    } else {
        cur.resolved_at
    };
    let closed_at = if input.to_status == TicketStatus::Closed {
        Some(now)
    } else {
        cur.closed_at
    };
    let assigned_to = input.assigned_to.or(cur.assigned_to).or(input.actor_id);

    let updated = sqlx::query_as!(
        TicketRecord,
        r#"
        UPDATE tickets
        SET status = $2,
            assigned_to = $3,
            first_response_at = $4,
            resolved_at = $5,
            closed_at = $6,
            updated_at = NOW()
        WHERE id = $1
        RETURNING
            id, ticket_number, ticket_type, category, subject, description, status,
            impact, urgency, priority, branch_id, customer_id, subscription_id,
            serialized_device_id, sla_policy_id, calendar_mode,
            response_target_minutes, resolution_target_minutes,
            tz_offset_minutes, work_start_hour, work_end_hour,
            first_response_at, resolved_at, closed_at,
            escalation_75_notified_at, escalation_90_notified_at,
            assigned_to, created_by, created_at, updated_at
        "#,
        ticket_id,
        input.to_status.as_str(),
        assigned_to,
        first_response_at,
        resolved_at,
        closed_at,
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(map_pg_err)?;

    tx.commit().await?;
    Ok(updated)
}

pub async fn evaluate_and_record_ticket_sla(
    pool: &PgPool,
    ticket_id: Uuid,
    as_of: Option<DateTime<Utc>>,
    trace_id: &str,
) -> Result<TicketSlaEvaluation, DbError> {
    let mut tx = pool.begin().await?;
    let ticket = sqlx::query_as!(
        TicketRecord,
        r#"
        SELECT
            id, ticket_number, ticket_type, category, subject, description, status,
            impact, urgency, priority, branch_id, customer_id, subscription_id,
            serialized_device_id, sla_policy_id, calendar_mode,
            response_target_minutes, resolution_target_minutes,
            tz_offset_minutes, work_start_hour, work_end_hour,
            first_response_at, resolved_at, closed_at,
            escalation_75_notified_at, escalation_90_notified_at,
            assigned_to, created_by, created_at, updated_at
        FROM tickets
        WHERE id = $1
        FOR UPDATE
        "#,
        ticket_id
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| DbError::Validation("ticket not found".into()))?;

    let holiday_rows = sqlx::query_scalar!(r#"SELECT holiday_date FROM sla_holidays"#)
        .fetch_all(&mut *tx)
        .await?;

    let calendar = if ticket.calendar_mode == "business_hours" {
        SlaCalendar::BusinessHours {
            tz_offset_minutes: ticket.tz_offset_minutes,
            work_start_hour: ticket.work_start_hour as u32,
            work_end_hour: ticket.work_end_hour as u32,
            holidays: holiday_rows,
        }
    } else {
        SlaCalendar::Always24x7
    };

    let pause_rows = sqlx::query!(
        r#"
        SELECT paused_at, resumed_at
        FROM ticket_sla_pauses
        WHERE ticket_id = $1
        ORDER BY paused_at ASC
        "#,
        ticket_id
    )
    .fetch_all(&mut *tx)
    .await?;

    let pauses: Vec<SlaPauseInterval> = pause_rows
        .into_iter()
        .map(|r| SlaPauseInterval {
            paused_at: r.paused_at,
            resumed_at: r.resumed_at,
        })
        .collect();

    let eval_time = as_of.unwrap_or_else(Utc::now);
    let response_end = ticket.first_response_at.unwrap_or(eval_time);
    let resolution_end = ticket.resolved_at.unwrap_or(eval_time);

    let response_sla = evaluate_sla_status(
        ticket.created_at,
        response_end,
        i64::from(ticket.response_target_minutes),
        &calendar,
        &pauses,
    );
    let resolution_sla = evaluate_sla_status(
        ticket.created_at,
        resolution_end,
        i64::from(ticket.resolution_target_minutes),
        &calendar,
        &pauses,
    );

    let mut triggered_75 = false;
    let mut triggered_90 = false;

    let reached_75 = matches!(
        resolution_sla.escalation_level,
        SlaEscalationLevel::Warning75
            | SlaEscalationLevel::Critical90
            | SlaEscalationLevel::Breached
    );
    let reached_90 = matches!(
        resolution_sla.escalation_level,
        SlaEscalationLevel::Critical90 | SlaEscalationLevel::Breached
    );

    if reached_75 && ticket.escalation_75_notified_at.is_none() {
        triggered_75 = true;
        sqlx::query!(
            r#"UPDATE tickets SET escalation_75_notified_at = $2, updated_at = NOW() WHERE id = $1"#,
            ticket_id,
            eval_time,
        )
        .execute(&mut *tx)
        .await?;

        let payload = json!({
            "ticket_id": ticket.id,
            "ticket_number": ticket.ticket_number,
            "priority": ticket.priority,
            "threshold_percent": 75,
            "percent_consumed": resolution_sla.percent_consumed,
        });
        sqlx::query!(
            r#"
            INSERT INTO outbox_events (aggregate_type, aggregate_id, event_type, subject, trace_id, payload)
            VALUES ('ticket', $1, 'ticket.sla_escalation_75', 'telcore.ticketing.sla_escalation', $2, $3)
            "#,
            ticket.id.to_string(),
            trace_id,
            payload,
        )
        .execute(&mut *tx)
        .await?;
    }

    if reached_90 && ticket.escalation_90_notified_at.is_none() {
        triggered_90 = true;
        sqlx::query!(
            r#"UPDATE tickets SET escalation_90_notified_at = $2, updated_at = NOW() WHERE id = $1"#,
            ticket_id,
            eval_time,
        )
        .execute(&mut *tx)
        .await?;

        let payload = json!({
            "ticket_id": ticket.id,
            "ticket_number": ticket.ticket_number,
            "priority": ticket.priority,
            "threshold_percent": 90,
            "percent_consumed": resolution_sla.percent_consumed,
        });
        sqlx::query!(
            r#"
            INSERT INTO outbox_events (aggregate_type, aggregate_id, event_type, subject, trace_id, payload)
            VALUES ('ticket', $1, 'ticket.sla_escalation_90', 'telcore.ticketing.sla_escalation', $2, $3)
            "#,
            ticket.id.to_string(),
            trace_id,
            payload,
        )
        .execute(&mut *tx)
        .await?;
    }

    tx.commit().await?;

    Ok(TicketSlaEvaluation {
        ticket_id: ticket.id,
        ticket_number: ticket.ticket_number,
        priority: ticket.priority,
        status: ticket.status,
        response_sla,
        resolution_sla,
        escalation_75_triggered_now: triggered_75,
        escalation_90_triggered_now: triggered_90,
    })
}

pub async fn add_ticket_comment(
    pool: &PgPool,
    ticket_id: Uuid,
    input: AddTicketCommentInput,
) -> Result<TicketCommentRecord, DbError> {
    let body = input.body.trim();
    if body.is_empty() {
        return Err(DbError::Validation("comment body is required".into()));
    }

    let mut tx = pool.begin().await?;
    let ticket = sqlx::query!(
        r#"SELECT id, ticket_number, customer_id, first_response_at FROM tickets WHERE id = $1 FOR UPDATE"#,
        ticket_id
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| DbError::Validation("ticket not found".into()))?;

    let dispatch_customer = should_dispatch_customer_notification(input.visibility);

    let comment = sqlx::query_as!(
        TicketCommentRecord,
        r#"
        INSERT INTO ticket_comments (ticket_id, visibility, body, author_id, customer_notified)
        VALUES ($1, $2, $3, $4, $5)
        RETURNING id, ticket_id, visibility, body, author_id, customer_notified, created_at
        "#,
        ticket_id,
        input.visibility.as_str(),
        body,
        input.author_id,
        dispatch_customer,
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(map_pg_err)?;

    // Strictly dispatch Email/WA customer notification ONLY for public comments — NEVER internal notes!
    if dispatch_customer {
        if ticket.first_response_at.is_none() {
            sqlx::query!(
                r#"UPDATE tickets SET first_response_at = NOW(), updated_at = NOW() WHERE id = $1"#,
                ticket_id
            )
            .execute(&mut *tx)
            .await?;
        }
        let payload = json!({
            "ticket_id": ticket.id,
            "ticket_number": ticket.ticket_number,
            "comment_id": comment.id,
            "customer_id": ticket.customer_id,
            "visibility": "public",
            "body": comment.body,
            "channels": ["email", "whatsapp"],
        });
        sqlx::query!(
            r#"
            INSERT INTO outbox_events (aggregate_type, aggregate_id, event_type, subject, trace_id, payload)
            VALUES ('ticket', $1, 'ticket.public_comment_created', 'telcore.ticketing.customer_notification', $2, $3)
            "#,
            ticket.id.to_string(),
            input.trace_id,
            payload,
        )
        .execute(&mut *tx)
        .await?;
    }

    tx.commit().await?;
    Ok(comment)
}

pub async fn list_ticket_comments(
    pool: &PgPool,
    ticket_id: Uuid,
    include_internal: bool,
) -> Result<Vec<TicketCommentRecord>, DbError> {
    sqlx::query_as!(
        TicketCommentRecord,
        r#"
        SELECT id, ticket_id, visibility, body, author_id, customer_notified, created_at
        FROM ticket_comments
        WHERE ticket_id = $1
          AND ($2::bool OR visibility = 'public')
        ORDER BY created_at ASC
        "#,
        ticket_id,
        include_internal,
    )
    .fetch_all(pool)
    .await
    .map_err(DbError::from)
}

pub async fn add_ticket_attachment(
    pool: &PgPool,
    ticket_id: Uuid,
    input: AddTicketAttachmentInput,
) -> Result<TicketAttachmentRecord, DbError> {
    let file_name = input.file_name.trim();
    if file_name.is_empty() {
        return Err(DbError::Validation("file_name is required".into()));
    }
    let storage_key = validate_attachment_key(&input.storage_key)
        .map_err(|e| DbError::Validation(e.to_string()))?;
    if input.size_bytes < 0 {
        return Err(DbError::Validation("size_bytes cannot be negative".into()));
    }

    sqlx::query_as!(
        TicketAttachmentRecord,
        r#"
        INSERT INTO ticket_attachments (
            ticket_id, comment_id, file_name, content_type,
            storage_key, size_bytes, uploaded_by
        )
        VALUES ($1, $2, $3, $4, $5, $6, $7)
        RETURNING
            id, ticket_id, comment_id, file_name, content_type,
            storage_key, size_bytes, uploaded_by, created_at
        "#,
        ticket_id,
        input.comment_id,
        file_name,
        input.content_type.trim(),
        storage_key,
        input.size_bytes,
        input.uploaded_by,
    )
    .fetch_one(pool)
    .await
    .map_err(map_pg_err)
}

pub async fn list_ticket_attachments(
    pool: &PgPool,
    ticket_id: Uuid,
) -> Result<Vec<TicketAttachmentRecord>, DbError> {
    sqlx::query_as!(
        TicketAttachmentRecord,
        r#"
        SELECT
            id, ticket_id, comment_id, file_name, content_type,
            storage_key, size_bytes, uploaded_by, created_at
        FROM ticket_attachments
        WHERE ticket_id = $1
        ORDER BY created_at ASC
        "#,
        ticket_id
    )
    .fetch_all(pool)
    .await
    .map_err(DbError::from)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    #[sqlx::test(migrations = "./migrations")]
    async fn ticketing_sla_pause_escalation_and_internal_note_isolation(pool: PgPool) {
        // Create P1 Incident (High x High -> P1 -> 24x7, 240 min resolution)
        let inc = create_ticket(
            &pool,
            CreateTicketInput {
                ticket_type: TicketType::Incident,
                category: "fiber_cut".into(),
                subject: "Putus kabel feeder ODC-01".into(),
                description: "LOS merah pada ONT pelanggan".into(),
                impact: ImpactLevel::High,
                urgency: UrgencyLevel::High,
                branch_id: None,
                customer_id: None,
                subscription_id: None,
                serialized_device_id: None,
                sla_policy_code: None,
                assigned_to: None,
                created_by: None,
            },
        )
        .await
        .expect("incident");
        assert_eq!(inc.priority, "p1");
        assert_eq!(inc.resolution_target_minutes, 240);
        assert!(inc.ticket_number.starts_with("INC-"));

        // Reject cross-type category (ServiceRequest using fiber_cut)
        let bad_sr = create_ticket(
            &pool,
            CreateTicketInput {
                ticket_type: TicketType::ServiceRequest,
                category: "fiber_cut".into(),
                subject: "Salah kategori".into(),
                description: "Harus ditolak".into(),
                impact: ImpactLevel::Low,
                urgency: UrgencyLevel::Low,
                branch_id: None,
                customer_id: None,
                subscription_id: None,
                serialized_device_id: None,
                sla_policy_code: None,
                assigned_to: None,
                created_by: None,
            },
        )
        .await;
        assert!(matches!(bad_sr, Err(DbError::Validation(_))));

        // Add INTERNAL note -> MUST NOT enqueue customer notification outbox event!
        let internal = add_ticket_comment(
            &pool,
            inc.id,
            AddTicketCommentInput {
                visibility: CommentVisibility::Internal,
                body: "Internal NOC: OTDR menunjukkan putus di 420m, jangan info vendor dulu"
                    .into(),
                author_id: None,
                trace_id: "trace-internal-1".into(),
            },
        )
        .await
        .expect("internal note");
        assert!(!internal.customer_notified);

        let notif_count_after_internal: i64 = sqlx::query_scalar!(
            r#"
            SELECT COUNT(*)::bigint AS "cnt!"
            FROM outbox_events
            WHERE aggregate_id = $1 AND subject = 'telcore.ticketing.customer_notification'
            "#,
            inc.id.to_string()
        )
        .fetch_one(&pool)
        .await
        .expect("count");
        assert_eq!(notif_count_after_internal, 0);

        // Add PUBLIC comment -> MUST enqueue customer notification outbox event
        let public = add_ticket_comment(
            &pool,
            inc.id,
            AddTicketCommentInput {
                visibility: CommentVisibility::Public,
                body: "Tim teknisi sedang menuju lokasi untuk penyambungan kabel.".into(),
                author_id: None,
                trace_id: "trace-public-1".into(),
            },
        )
        .await
        .expect("public comment");
        assert!(public.customer_notified);

        let notif_count_after_public: i64 = sqlx::query_scalar!(
            r#"
            SELECT COUNT(*)::bigint AS "cnt!"
            FROM outbox_events
            WHERE aggregate_id = $1 AND subject = 'telcore.ticketing.customer_notification'
            "#,
            inc.id.to_string()
        )
        .fetch_one(&pool)
        .await
        .expect("count");
        assert_eq!(notif_count_after_public, 1);

        // Customer-facing comment list excludes internal notes
        let public_only = list_ticket_comments(&pool, inc.id, false)
            .await
            .expect("public only");
        assert_eq!(public_only.len(), 1);
        assert_eq!(public_only[0].visibility, "public");

        // Transition to InProgress -> PendingCustomer (pauses SLA) -> InProgress (resumes SLA)
        transition_ticket(
            &pool,
            inc.id,
            TransitionTicketInput {
                to_status: TicketStatus::InProgress,
                assigned_to: None,
                pause_reason: None,
                actor_id: None,
            },
        )
        .await
        .expect("in_progress");
        transition_ticket(
            &pool,
            inc.id,
            TransitionTicketInput {
                to_status: TicketStatus::PendingCustomer,
                assigned_to: None,
                pause_reason: Some("Menunggu akses masuk ke rumah pelanggan".into()),
                actor_id: None,
            },
        )
        .await
        .expect("pending_customer");
        transition_ticket(
            &pool,
            inc.id,
            TransitionTicketInput {
                to_status: TicketStatus::InProgress,
                assigned_to: None,
                pause_reason: None,
                actor_id: None,
            },
        )
        .await
        .expect("resume");

        // Evaluate SLA at +190 minutes (190/240 = 79.17% -> triggers 75% escalation once)
        let eval75 = evaluate_and_record_ticket_sla(
            &pool,
            inc.id,
            Some(inc.created_at + Duration::minutes(190)),
            "trace-sla-75",
        )
        .await
        .expect("eval75");
        assert_eq!(
            eval75.resolution_sla.escalation_level,
            SlaEscalationLevel::Warning75
        );
        assert!(eval75.escalation_75_triggered_now);
        assert!(!eval75.escalation_90_triggered_now);

        // Evaluate SLA at +220 minutes (220/240 = 91.67% -> triggers 90% escalation once, 75% not duplicated)
        let eval90 = evaluate_and_record_ticket_sla(
            &pool,
            inc.id,
            Some(inc.created_at + Duration::minutes(220)),
            "trace-sla-90",
        )
        .await
        .expect("eval90");
        assert_eq!(
            eval90.resolution_sla.escalation_level,
            SlaEscalationLevel::Critical90
        );
        assert!(!eval90.escalation_75_triggered_now);
        assert!(eval90.escalation_90_triggered_now);

        // Attachment upload
        let att = add_ticket_attachment(
            &pool,
            inc.id,
            AddTicketAttachmentInput {
                comment_id: Some(public.id),
                file_name: "otdr-trace.png".into(),
                content_type: "image/png".into(),
                storage_key: "tickets/2026/otdr-trace.png".into(),
                size_bytes: 24576,
                uploaded_by: None,
            },
        )
        .await
        .expect("attachment");
        assert_eq!(att.file_name, "otdr-trace.png");
    }
}
