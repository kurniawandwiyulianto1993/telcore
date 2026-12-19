use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{PgPool, Postgres, Transaction};
use std::collections::HashMap;
use telcore_core::{
    evaluate_circuit_breaker, evaluate_dunning_candidate, select_packet_code,
    CircuitBreakerDecision, DunningAction, DunningCandidate, DunningPolicyConfig, NasStrategy,
    ProvisioningEventType,
};
use uuid::Uuid;

use crate::{
    audit::{AuditRepo, NewAuditLog},
    outbox::{NewOutboxEvent, OutboxRepo},
    DbError,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DunningPolicyRecord {
    pub id: Uuid,
    pub code: String,
    pub name: String,
    pub reminder_offsets_days: Vec<i32>,
    pub grace_period_days: i32,
    pub late_fee_flat: Decimal,
    pub late_fee_percent: Decimal,
    pub circuit_breaker_max_percent: Decimal,
    pub circuit_breaker_min_active_base: i32,
    pub is_active: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl DunningPolicyRecord {
    pub fn to_config(&self) -> DunningPolicyConfig {
        DunningPolicyConfig {
            reminder_offsets_days: self
                .reminder_offsets_days
                .iter()
                .map(|v| i64::from(*v))
                .collect(),
            grace_period_days: i64::from(self.grace_period_days),
            late_fee_flat: self.late_fee_flat,
            late_fee_percent: self.late_fee_percent,
            circuit_breaker_max_percent: self.circuit_breaker_max_percent,
            circuit_breaker_min_active_base: i64::from(self.circuit_breaker_min_active_base),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct UpsertDunningPolicyInput {
    pub code: String,
    pub name: String,
    pub reminder_offsets_days: Vec<i32>,
    pub grace_period_days: i32,
    pub late_fee_flat: Decimal,
    pub late_fee_percent: Decimal,
    pub circuit_breaker_max_percent: Decimal,
    pub circuit_breaker_min_active_base: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PromiseToPayRecord {
    pub id: Uuid,
    pub subscription_id: Uuid,
    pub invoice_id: Option<Uuid>,
    pub promised_until: NaiveDate,
    pub reason: String,
    pub status: String,
    pub granted_by: Option<Uuid>,
    pub granted_by_username: Option<String>,
    pub request_id: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CreatePromiseToPayInput {
    pub subscription_id: Uuid,
    pub invoice_id: Option<Uuid>,
    pub promised_until: NaiveDate,
    pub reason: String,
    pub granted_by: Option<Uuid>,
    pub granted_by_username: Option<String>,
    pub request_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DunningExecutionRecord {
    pub id: Uuid,
    pub run_date: NaiveDate,
    pub trace_id: String,
    pub policy_code: String,
    pub subscription_id: Option<Uuid>,
    pub invoice_id: Option<Uuid>,
    pub action: String,
    pub stage: Option<String>,
    pub channel: Option<String>,
    pub late_fee_amount: Decimal,
    pub details: Value,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RunDunningCycleInput {
    pub run_date: NaiveDate,
    pub policy_code: Option<String>,
    pub trace_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DunningCycleSummary {
    pub run_date: NaiveDate,
    pub policy_code: String,
    pub active_subscription_count: i64,
    pub reminders_sent: i64,
    pub skipped_by_ptp: i64,
    pub suspended_count: i64,
    pub circuit_breaker_tripped: bool,
    pub circuit_breaker_ratio_percent: Decimal,
    pub suspended_subscription_ids: Vec<Uuid>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AutoResumeOutcome {
    pub subscription_id: Uuid,
    pub resumed: bool,
    pub reason: String,
    pub provisioning_job_id: Option<Uuid>,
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

pub async fn upsert_dunning_policy(
    pool: &PgPool,
    input: UpsertDunningPolicyInput,
) -> Result<DunningPolicyRecord, DbError> {
    let code = input.code.trim();
    if code.is_empty() || code.len() > 64 {
        return Err(DbError::Validation("invalid policy code".into()));
    }
    let name = input.name.trim();
    if name.is_empty() || name.len() > 160 {
        return Err(DbError::Validation("invalid policy name".into()));
    }
    if input.grace_period_days < 0 {
        return Err(DbError::Validation(
            "grace_period_days must be non-negative".into(),
        ));
    }
    if input.late_fee_flat < Decimal::ZERO || input.late_fee_percent < Decimal::ZERO {
        return Err(DbError::Validation("late fee cannot be negative".into()));
    }
    if input.circuit_breaker_max_percent <= Decimal::ZERO
        || input.circuit_breaker_max_percent > Decimal::from(100)
    {
        return Err(DbError::Validation(
            "circuit_breaker_max_percent must be in (0, 100]".into(),
        ));
    }
    if input.circuit_breaker_min_active_base < 0 {
        return Err(DbError::Validation(
            "circuit_breaker_min_active_base must be non-negative".into(),
        ));
    }

    sqlx::query_as!(
        DunningPolicyRecord,
        r#"
        INSERT INTO dunning_policies (
            code,
            name,
            reminder_offsets_days,
            grace_period_days,
            late_fee_flat,
            late_fee_percent,
            circuit_breaker_max_percent,
            circuit_breaker_min_active_base
        )
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
        ON CONFLICT (code) DO UPDATE SET
            name = EXCLUDED.name,
            reminder_offsets_days = EXCLUDED.reminder_offsets_days,
            grace_period_days = EXCLUDED.grace_period_days,
            late_fee_flat = EXCLUDED.late_fee_flat,
            late_fee_percent = EXCLUDED.late_fee_percent,
            circuit_breaker_max_percent = EXCLUDED.circuit_breaker_max_percent,
            circuit_breaker_min_active_base = EXCLUDED.circuit_breaker_min_active_base,
            is_active = TRUE,
            updated_at = NOW()
        RETURNING
            id,
            code,
            name,
            reminder_offsets_days,
            grace_period_days,
            late_fee_flat,
            late_fee_percent,
            circuit_breaker_max_percent,
            circuit_breaker_min_active_base,
            is_active,
            created_at,
            updated_at
        "#,
        code,
        name,
        &input.reminder_offsets_days,
        input.grace_period_days,
        input.late_fee_flat,
        input.late_fee_percent,
        input.circuit_breaker_max_percent,
        input.circuit_breaker_min_active_base,
    )
    .fetch_one(pool)
    .await
    .map_err(map_pg_err)
}

pub async fn get_dunning_policy(pool: &PgPool, code: &str) -> Result<DunningPolicyRecord, DbError> {
    sqlx::query_as!(
        DunningPolicyRecord,
        r#"
        SELECT
            id,
            code,
            name,
            reminder_offsets_days,
            grace_period_days,
            late_fee_flat,
            late_fee_percent,
            circuit_breaker_max_percent,
            circuit_breaker_min_active_base,
            is_active,
            created_at,
            updated_at
        FROM dunning_policies
        WHERE code = $1
        "#,
        code,
    )
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| DbError::Validation(format!("dunning policy '{code}' not found")))
}

pub async fn list_dunning_policies(pool: &PgPool) -> Result<Vec<DunningPolicyRecord>, DbError> {
    let rows = sqlx::query_as!(
        DunningPolicyRecord,
        r#"
        SELECT
            id,
            code,
            name,
            reminder_offsets_days,
            grace_period_days,
            late_fee_flat,
            late_fee_percent,
            circuit_breaker_max_percent,
            circuit_breaker_min_active_base,
            is_active,
            created_at,
            updated_at
        FROM dunning_policies
        ORDER BY code ASC
        "#
    )
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

pub async fn create_promise_to_pay(
    pool: &PgPool,
    input: CreatePromiseToPayInput,
) -> Result<PromiseToPayRecord, DbError> {
    let reason = input.reason.trim();
    if reason.is_empty() {
        return Err(DbError::Validation(
            "promise_to_pay reason is required".into(),
        ));
    }
    let req_id = input.request_id.trim();
    if req_id.is_empty() {
        return Err(DbError::Validation("request_id is required".into()));
    }

    let mut tx = pool.begin().await?;

    let sub_exists: Option<Uuid> = sqlx::query_scalar!(
        r#"SELECT id FROM subscriptions WHERE id = $1 FOR UPDATE"#,
        input.subscription_id
    )
    .fetch_optional(&mut *tx)
    .await?;
    if sub_exists.is_none() {
        return Err(DbError::Validation(format!(
            "subscription {} not found",
            input.subscription_id
        )));
    }

    // Expire any stale active PTP whose promised_until is already strictly before today
    sqlx::query!(
        r#"
        UPDATE promise_to_pay
        SET status = 'expired', updated_at = NOW()
        WHERE subscription_id = $1
          AND status = 'active'
          AND promised_until < CURRENT_DATE
        "#,
        input.subscription_id
    )
    .execute(&mut *tx)
    .await?;

    let record = sqlx::query_as!(
        PromiseToPayRecord,
        r#"
        INSERT INTO promise_to_pay (
            subscription_id,
            invoice_id,
            promised_until,
            reason,
            granted_by,
            granted_by_username,
            request_id
        )
        VALUES ($1, $2, $3, $4, $5, $6, $7)
        RETURNING
            id,
            subscription_id,
            invoice_id,
            promised_until,
            reason,
            status,
            granted_by,
            granted_by_username,
            request_id,
            created_at,
            updated_at
        "#,
        input.subscription_id,
        input.invoice_id,
        input.promised_until,
        reason,
        input.granted_by,
        input.granted_by_username,
        req_id,
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(map_pg_err)?;

    AuditRepo::append_in_tx(
        &mut tx,
        NewAuditLog {
            actor_id: input.granted_by,
            actor_username: input.granted_by_username.clone(),
            branch_id: None,
            action: "promise_to_pay.granted".to_string(),
            resource_type: "promise_to_pay".to_string(),
            resource_id: record.id.to_string(),
            ip_address: None,
            request_id: req_id.to_string(),
            before_payload: None,
            after_payload: Some(json!({
                "subscription_id": record.subscription_id,
                "invoice_id": record.invoice_id,
                "promised_until": record.promised_until,
                "reason": record.reason,
                "status": record.status,
            })),
        },
    )
    .await?;

    tx.commit().await?;
    Ok(record)
}

pub async fn list_promise_to_pay(
    pool: &PgPool,
    subscription_id: Option<Uuid>,
    status: Option<&str>,
) -> Result<Vec<PromiseToPayRecord>, DbError> {
    let rows = sqlx::query_as!(
        PromiseToPayRecord,
        r#"
        SELECT
            id,
            subscription_id,
            invoice_id,
            promised_until,
            reason,
            status,
            granted_by,
            granted_by_username,
            request_id,
            created_at,
            updated_at
        FROM promise_to_pay
        WHERE ($1::uuid IS NULL OR subscription_id = $1)
          AND ($2::text IS NULL OR status = $2)
        ORDER BY created_at DESC
        LIMIT 200
        "#,
        subscription_id,
        status,
    )
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

async fn enqueue_provisioning_job_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    subscription_id: Uuid,
    event_type: ProvisioningEventType,
    trace_id: &str,
    idempotency_key: &str,
) -> Result<Option<Uuid>, DbError> {
    let acct = sqlx::query!(
        r#"
        SELECT
            sra.username,
            sra.isolation_group,
            sp.radius_profile,
            sp.download_mbps,
            sp.upload_mbps
        FROM subscription_radius_accounts sra
        JOIN subscriptions s ON s.id = sra.subscription_id
        JOIN service_packages sp ON sp.id = s.package_id
        WHERE sra.subscription_id = $1
        "#,
        subscription_id
    )
    .fetch_optional(&mut **tx)
    .await?;

    let Some(acct) = acct else {
        return Ok(None);
    };

    let nas = sqlx::query!(
        r#"
        SELECT
            host(nas_ip) AS "nas_ip!",
            coa_port,
            strategy
        FROM nas_coa_configs
        WHERE is_active = TRUE
        ORDER BY created_at ASC
        LIMIT 1
        "#
    )
    .fetch_optional(&mut **tx)
    .await?;

    let Some(nas) = nas else {
        return Ok(None);
    };

    let strategy = match nas.strategy.as_str() {
        "disconnect" => NasStrategy::Disconnect,
        _ => NasStrategy::Coa,
    };
    let packet_code = select_packet_code(strategy, event_type);
    let packet_type = match packet_code {
        telcore_core::RadiusPacketCode::CoaRequest => "coa_request",
        _ => "disconnect_request",
    };

    let payload = match event_type {
        ProvisioningEventType::ServiceSuspended => json!({
            "filter_id": acct.isolation_group,
            "mikrotik_rate_limit": "128k/128k",
        }),
        ProvisioningEventType::ServiceResumed => json!({
            "filter_id": acct.radius_profile,
            "mikrotik_rate_limit": format!("{}M/{}M", acct.upload_mbps, acct.download_mbps),
        }),
        _ => json!({
            "filter_id": acct.radius_profile,
        }),
    };

    let inserted = sqlx::query_scalar!(
        r#"
        INSERT INTO network_provisioning_jobs (
            idempotency_key,
            trace_id,
            subscription_id,
            event_type,
            username,
            nas_ip,
            coa_port,
            strategy,
            packet_type,
            payload,
            max_attempts
        )
        VALUES ($1, $2, $3, $4, $5, $6::text::inet, $7, $8, $9, $10, 5)
        ON CONFLICT (idempotency_key) DO UPDATE SET updated_at = network_provisioning_jobs.updated_at
        RETURNING id
        "#,
        idempotency_key,
        trace_id,
        subscription_id,
        event_type.as_str(),
        acct.username,
        nas.nas_ip,
        nas.coa_port,
        strategy.as_str(),
        packet_type,
        payload,
    )
    .fetch_one(&mut **tx)
    .await
    .map_err(map_pg_err)?;

    Ok(Some(inserted))
}

/// Runs a full Dunning Engine cycle for `run_date`:
/// 1. Expires stale Promise-to-Pay records (`promised_until < run_date`).
/// 2. Evaluates unpaid invoices for active subscriptions (staged reminders H-5/H-1/H+1, PTP skips,
///    and overdue suspension candidates with exact `Decimal` late fees).
/// 3. Enforces the mass-isolation Circuit Breaker before executing any suspension.
/// 4. Suspends approved candidates (`active -> suspended`), emits `service.suspended` outbox
///    events, and enqueues RFC 5176 provisioning jobs when a RADIUS account & NAS exist.
pub async fn run_dunning_cycle(
    pool: &PgPool,
    input: RunDunningCycleInput,
) -> Result<DunningCycleSummary, DbError> {
    let policy_code = input
        .policy_code
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("default")
        .to_string();
    let policy_row = get_dunning_policy(pool, &policy_code).await?;
    let policy_cfg = policy_row.to_config();

    let mut tx = pool.begin().await?;

    // Expire overdue PTPs relative to run_date
    sqlx::query!(
        r#"
        UPDATE promise_to_pay
        SET status = 'expired', updated_at = NOW()
        WHERE status = 'active'
          AND promised_until < $1
        "#,
        input.run_date
    )
    .execute(&mut *tx)
    .await?;

    let active_subscription_count: i64 = sqlx::query_scalar!(
        r#"SELECT COUNT(*)::bigint AS "count!" FROM subscriptions WHERE status = 'active'"#
    )
    .fetch_one(&mut *tx)
    .await?;

    let rows = sqlx::query!(
        r#"
        SELECT
            i.id AS invoice_id,
            i.invoice_number,
            i.subscription_id,
            i.customer_id,
            i.due_date,
            (i.total_amount - i.paid_amount) AS "unpaid_amount!",
            p.promised_until AS "active_ptp_until?"
        FROM invoices i
        JOIN subscriptions s ON s.id = i.subscription_id
        LEFT JOIN promise_to_pay p
            ON p.subscription_id = i.subscription_id
           AND p.status = 'active'
        WHERE s.status = 'active'
          AND i.status IN ('issued', 'partially_paid', 'overdue')
          AND i.total_amount > i.paid_amount
        ORDER BY i.due_date ASC, i.created_at ASC
        "#
    )
    .fetch_all(&mut *tx)
    .await?;

    struct PendingSuspension {
        subscription_id: Uuid,
        invoice_id: Uuid,
        invoice_number: String,
        days_overdue: i64,
        late_fee: Decimal,
    }

    let mut reminders_sent: i64 = 0;
    let mut skipped_by_ptp: i64 = 0;
    let mut suspensions: HashMap<Uuid, PendingSuspension> = HashMap::new();

    for row in rows {
        let candidate = DunningCandidate {
            due_date: row.due_date,
            unpaid_amount: row.unpaid_amount,
            active_ptp_until: row.active_ptp_until,
        };
        let eval = evaluate_dunning_candidate(&policy_cfg, &candidate, input.run_date)
            .map_err(|e| DbError::Validation(e.to_string()))?;

        match eval.action {
            DunningAction::None => {}
            DunningAction::SendReminder {
                stage,
                channels,
                days_offset,
            } => {
                for ch in &channels {
                    sqlx::query!(
                        r#"
                        INSERT INTO dunning_executions (
                            run_date, trace_id, policy_code, subscription_id, invoice_id,
                            action, stage, channel, late_fee_amount, details
                        )
                        VALUES ($1, $2, $3, $4, $5, 'reminder', $6, $7, 0, $8)
                        "#,
                        input.run_date,
                        input.trace_id,
                        policy_code,
                        row.subscription_id,
                        row.invoice_id,
                        stage,
                        ch.as_str(),
                        json!({
                            "invoice_number": row.invoice_number,
                            "days_offset": days_offset,
                            "unpaid_amount": row.unpaid_amount.to_string(),
                        }),
                    )
                    .execute(&mut *tx)
                    .await?;

                    OutboxRepo::enqueue_in_tx(
                        &mut tx,
                        NewOutboxEvent {
                            aggregate_type: "invoice".to_string(),
                            aggregate_id: row.invoice_id.to_string(),
                            event_type: "billing.dunning.reminder".to_string(),
                            subject: "telcore.billing.dunning.reminder".to_string(),
                            trace_id: input.trace_id.clone(),
                            payload: json!({
                                "subscription_id": row.subscription_id,
                                "customer_id": row.customer_id,
                                "invoice_id": row.invoice_id,
                                "invoice_number": row.invoice_number,
                                "stage": stage,
                                "channel": ch.as_str(),
                                "unpaid_amount": row.unpaid_amount.to_string(),
                            }),
                            max_attempts: 5,
                        },
                    )
                    .await?;
                    reminders_sent += 1;
                }
            }
            DunningAction::SkippedByPromiseToPay { promised_until } => {
                sqlx::query!(
                    r#"
                    INSERT INTO dunning_executions (
                        run_date, trace_id, policy_code, subscription_id, invoice_id,
                        action, stage, channel, late_fee_amount, details
                    )
                    VALUES ($1, $2, $3, $4, $5, 'skipped_ptp', 'ptp_active', 'system', 0, $6)
                    "#,
                    input.run_date,
                    input.trace_id,
                    policy_code,
                    row.subscription_id,
                    row.invoice_id,
                    json!({
                        "invoice_number": row.invoice_number,
                        "promised_until": promised_until,
                    }),
                )
                .execute(&mut *tx)
                .await?;
                skipped_by_ptp += 1;
            }
            DunningAction::SuspendService {
                days_overdue,
                late_fee,
            } => {
                suspensions
                    .entry(row.subscription_id)
                    .or_insert(PendingSuspension {
                        subscription_id: row.subscription_id,
                        invoice_id: row.invoice_id,
                        invoice_number: row.invoice_number,
                        days_overdue,
                        late_fee,
                    });
            }
        }
    }

    let candidate_count = suspensions.len() as i64;
    let cb_decision = evaluate_circuit_breaker(
        active_subscription_count,
        candidate_count,
        policy_cfg.circuit_breaker_max_percent,
        policy_cfg.circuit_breaker_min_active_base,
    )
    .map_err(|e| DbError::Validation(e.to_string()))?;

    let mut suspended_subscription_ids = Vec::new();
    let (circuit_breaker_tripped, circuit_breaker_ratio_percent) = match cb_decision {
        CircuitBreakerDecision::Tripped {
            candidate_count,
            active_base,
            ratio_percent,
            threshold_percent,
        } => {
            sqlx::query!(
                r#"
                INSERT INTO dunning_executions (
                    run_date, trace_id, policy_code, subscription_id, invoice_id,
                    action, stage, channel, late_fee_amount, details
                )
                VALUES ($1, $2, $3, NULL, NULL, 'circuit_breaker_tripped', 'circuit_breaker', 'system', 0, $4)
                "#,
                input.run_date,
                input.trace_id,
                policy_code,
                json!({
                    "candidate_count": candidate_count,
                    "active_base": active_base,
                    "ratio_percent": ratio_percent.to_string(),
                    "threshold_percent": threshold_percent.to_string(),
                }),
            )
            .execute(&mut *tx)
            .await?;

            OutboxRepo::enqueue_in_tx(
                &mut tx,
                NewOutboxEvent {
                    aggregate_type: "dunning".to_string(),
                    aggregate_id: format!("{}:{}", policy_code, input.run_date),
                    event_type: "billing.dunning.circuit_breaker_tripped".to_string(),
                    subject: "telcore.billing.dunning.circuit_breaker_tripped".to_string(),
                    trace_id: input.trace_id.clone(),
                    payload: json!({
                        "run_date": input.run_date,
                        "policy_code": policy_code,
                        "candidate_count": candidate_count,
                        "active_base": active_base,
                        "ratio_percent": ratio_percent.to_string(),
                        "threshold_percent": threshold_percent.to_string(),
                    }),
                    max_attempts: 5,
                },
            )
            .await?;

            (true, ratio_percent)
        }
        CircuitBreakerDecision::Allowed { ratio_percent, .. } => {
            for susp in suspensions.values() {
                let updated = sqlx::query!(
                    r#"
                    UPDATE subscriptions
                    SET status = 'suspended', updated_at = NOW()
                    WHERE id = $1 AND status = 'active'
                    "#,
                    susp.subscription_id
                )
                .execute(&mut *tx)
                .await?;

                if updated.rows_affected() == 0 {
                    continue;
                }

                sqlx::query!(
                    r#"
                    UPDATE invoices
                    SET status = 'overdue', updated_at = NOW()
                    WHERE id = $1 AND status = 'issued'
                    "#,
                    susp.invoice_id
                )
                .execute(&mut *tx)
                .await?;

                sqlx::query!(
                    r#"
                    INSERT INTO subscription_status_history (
                        subscription_id, from_status, to_status, effective_date, reason, changed_by, request_id
                    )
                    VALUES ($1, 'active', 'suspended', NOW(), $2, NULL, $3)
                    "#,
                    susp.subscription_id,
                    format!(
                        "Auto-isolir: invoice {} overdue by {} days",
                        susp.invoice_number, susp.days_overdue
                    ),
                    input.trace_id,
                )
                .execute(&mut *tx)
                .await?;

                sqlx::query!(
                    r#"
                    INSERT INTO dunning_executions (
                        run_date, trace_id, policy_code, subscription_id, invoice_id,
                        action, stage, channel, late_fee_amount, details
                    )
                    VALUES ($1, $2, $3, $4, $5, 'suspended', 'overdue', 'system', $6, $7)
                    "#,
                    input.run_date,
                    input.trace_id,
                    policy_code,
                    susp.subscription_id,
                    susp.invoice_id,
                    susp.late_fee,
                    json!({
                        "invoice_number": susp.invoice_number,
                        "days_overdue": susp.days_overdue,
                        "late_fee": susp.late_fee.to_string(),
                    }),
                )
                .execute(&mut *tx)
                .await?;

                OutboxRepo::enqueue_in_tx(
                    &mut tx,
                    NewOutboxEvent {
                        aggregate_type: "subscription".to_string(),
                        aggregate_id: susp.subscription_id.to_string(),
                        event_type: "service.suspended".to_string(),
                        subject: "telcore.network.service.suspended".to_string(),
                        trace_id: input.trace_id.clone(),
                        payload: json!({
                            "subscription_id": susp.subscription_id,
                            "invoice_id": susp.invoice_id,
                            "invoice_number": susp.invoice_number,
                            "days_overdue": susp.days_overdue,
                            "late_fee": susp.late_fee.to_string(),
                        }),
                        max_attempts: 5,
                    },
                )
                .await?;

                let idem_key = format!(
                    "dunning:suspend:{}:{}",
                    susp.subscription_id, input.run_date
                );
                enqueue_provisioning_job_in_tx(
                    &mut tx,
                    susp.subscription_id,
                    ProvisioningEventType::ServiceSuspended,
                    &input.trace_id,
                    &idem_key,
                )
                .await?;

                suspended_subscription_ids.push(susp.subscription_id);
            }
            (false, ratio_percent)
        }
    };

    tx.commit().await?;

    Ok(DunningCycleSummary {
        run_date: input.run_date,
        policy_code,
        active_subscription_count,
        reminders_sent,
        skipped_by_ptp,
        suspended_count: suspended_subscription_ids.len() as i64,
        circuit_breaker_tripped,
        circuit_breaker_ratio_percent,
        suspended_subscription_ids,
    })
}

/// Immediately resumes a suspended subscription inside an active transaction (called automatically
/// upon VA/QRIS payment settlement or manual auto-resume trigger) if it has no remaining unpaid
/// invoices. Emits `service.resumed` into `outbox_events` and enqueues a `network_provisioning_jobs`
/// RFC 5176 CoA/Disconnect job for `< 60s` un-isolation.
pub async fn auto_resume_subscription_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    subscription_id: Uuid,
    trace_id: &str,
    reason: &str,
) -> Result<AutoResumeOutcome, DbError> {
    let sub_status: Option<String> = sqlx::query_scalar!(
        r#"SELECT status FROM subscriptions WHERE id = $1 FOR UPDATE"#,
        subscription_id
    )
    .fetch_optional(&mut **tx)
    .await?;

    let Some(status) = sub_status else {
        return Err(DbError::Validation(format!(
            "subscription {subscription_id} not found"
        )));
    };

    if status != "suspended" {
        return Ok(AutoResumeOutcome {
            subscription_id,
            resumed: false,
            reason: format!("subscription status is '{status}', not suspended"),
            provisioning_job_id: None,
        });
    }

    let remaining_unpaid: i64 = sqlx::query_scalar!(
        r#"
        SELECT COUNT(*)::bigint AS "count!"
        FROM invoices
        WHERE subscription_id = $1
          AND status IN ('issued', 'partially_paid', 'overdue')
          AND total_amount > paid_amount
        "#,
        subscription_id
    )
    .fetch_one(&mut **tx)
    .await?;

    if remaining_unpaid > 0 {
        return Ok(AutoResumeOutcome {
            subscription_id,
            resumed: false,
            reason: format!("subscription still has {remaining_unpaid} unpaid invoice(s)"),
            provisioning_job_id: None,
        });
    }

    sqlx::query!(
        r#"
        UPDATE subscriptions
        SET status = 'active', updated_at = NOW()
        WHERE id = $1 AND status = 'suspended'
        "#,
        subscription_id
    )
    .execute(&mut **tx)
    .await?;

    sqlx::query!(
        r#"
        UPDATE promise_to_pay
        SET status = 'fulfilled', updated_at = NOW()
        WHERE subscription_id = $1 AND status = 'active'
        "#,
        subscription_id
    )
    .execute(&mut **tx)
    .await?;

    sqlx::query!(
        r#"
        INSERT INTO subscription_status_history (
            subscription_id, from_status, to_status, effective_date, reason, changed_by, request_id
        )
        VALUES ($1, 'suspended', 'active', NOW(), $2, NULL, $3)
        "#,
        subscription_id,
        reason,
        trace_id,
    )
    .execute(&mut **tx)
    .await?;

    sqlx::query!(
        r#"
        INSERT INTO dunning_executions (
            run_date, trace_id, policy_code, subscription_id, invoice_id,
            action, stage, channel, late_fee_amount, details
        )
        VALUES (CURRENT_DATE, $1, 'auto_resume', $2, NULL, 'resumed', 'auto_resume', 'system', 0, $3)
        "#,
        trace_id,
        subscription_id,
        json!({ "reason": reason }),
    )
    .execute(&mut **tx)
    .await?;

    OutboxRepo::enqueue_in_tx(
        tx,
        NewOutboxEvent {
            aggregate_type: "subscription".to_string(),
            aggregate_id: subscription_id.to_string(),
            event_type: "service.resumed".to_string(),
            subject: "telcore.network.service.resumed".to_string(),
            trace_id: trace_id.to_string(),
            payload: json!({
                "subscription_id": subscription_id,
                "reason": reason,
            }),
            max_attempts: 5,
        },
    )
    .await?;

    let idem_key = format!("dunning:resume:{subscription_id}:{trace_id}");
    let provisioning_job_id = enqueue_provisioning_job_in_tx(
        tx,
        subscription_id,
        ProvisioningEventType::ServiceResumed,
        trace_id,
        &idem_key,
    )
    .await?;

    Ok(AutoResumeOutcome {
        subscription_id,
        resumed: true,
        reason: reason.to_string(),
        provisioning_job_id,
    })
}

pub async fn trigger_auto_resume_on_payment_settled(
    pool: &PgPool,
    subscription_id: Uuid,
    trace_id: &str,
    reason: &str,
) -> Result<AutoResumeOutcome, DbError> {
    let mut tx = pool.begin().await?;
    let outcome =
        auto_resume_subscription_in_tx(&mut tx, subscription_id, trace_id, reason).await?;
    tx.commit().await?;
    Ok(outcome)
}

pub async fn list_dunning_executions(
    pool: &PgPool,
    subscription_id: Option<Uuid>,
    action: Option<&str>,
    limit: i64,
) -> Result<Vec<DunningExecutionRecord>, DbError> {
    let capped = limit.clamp(1, 500);
    let rows = sqlx::query_as!(
        DunningExecutionRecord,
        r#"
        SELECT
            id,
            run_date,
            trace_id,
            policy_code,
            subscription_id,
            invoice_id,
            action,
            stage,
            channel,
            late_fee_amount,
            details,
            created_at
        FROM dunning_executions
        WHERE ($1::uuid IS NULL OR subscription_id = $1)
          AND ($2::text IS NULL OR action = $2)
        ORDER BY created_at DESC
        LIMIT $3
        "#,
        subscription_id,
        action,
        capped,
    )
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audit::{AuditLogFilter, AuditRepo};
    use std::str::FromStr;

    fn dec(s: &str) -> Decimal {
        Decimal::from_str(s).expect("valid decimal")
    }

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).expect("valid date")
    }

    async fn seed_active_subscription_with_invoice(
        pool: &PgPool,
        suffix: &str,
        due_date: NaiveDate,
        total_amount: Decimal,
    ) -> (Uuid, Uuid) {
        let branch_id: Uuid = sqlx::query_scalar!(
            r#"
            INSERT INTO branches (code, name)
            VALUES ($1, $2)
            ON CONFLICT (code) DO UPDATE SET name = EXCLUDED.name
            RETURNING id
            "#,
            format!("BR-DUN-{suffix}"),
            format!("Branch Dunning {suffix}"),
        )
        .fetch_one(pool)
        .await
        .expect("insert branch");

        let customer_id: Uuid = sqlx::query_scalar!(
            r#"
            INSERT INTO customers (customer_code, customer_type, full_name, phone, email, billing_address)
            VALUES ($1, 'residential', $2, $3, $4, 'Jl. Dunning Test 1')
            RETURNING id
            "#,
            format!("CUST-DUN-{suffix}"),
            format!("Customer Dunning {suffix}"),
            format!("08123456{suffix}"),
            format!("dun-{suffix}@example.com"),
        )
        .fetch_one(pool)
        .await
        .expect("insert customer");

        let loc_id: Uuid = sqlx::query_scalar!(
            r#"
            INSERT INTO customer_service_locations (customer_id, branch_id, site_label, installation_address)
            VALUES ($1, $2, 'Home', 'Jl. Dunning Test 1')
            RETURNING id
            "#,
            customer_id,
            branch_id,
        )
        .fetch_one(pool)
        .await
        .expect("insert loc");

        let pkg_id: Uuid = sqlx::query_scalar!(
            r#"
            INSERT INTO service_packages (
                code, name, download_mbps, upload_mbps, otc_amount, mrc_amount, sla_tier, radius_profile
            )
            VALUES ($1, 'Fiber 50M', 50, 50, 0, $2, 'silver', 'pkg-fiber-50m')
            ON CONFLICT (code) DO UPDATE SET name = EXCLUDED.name
            RETURNING id
            "#,
            format!("PKG-DUN-{suffix}"),
            total_amount,
        )
        .fetch_one(pool)
        .await
        .expect("insert pkg");

        let sub_id: Uuid = sqlx::query_scalar!(
            r#"
            INSERT INTO subscriptions (
                subscription_code, customer_id, service_location_id, package_id, status
            )
            VALUES ($1, $2, $3, $4, 'active')
            RETURNING id
            "#,
            format!("SUB-DUN-{suffix}"),
            customer_id,
            loc_id,
            pkg_id,
        )
        .fetch_one(pool)
        .await
        .expect("insert sub");

        let inv_id: Uuid = sqlx::query_scalar!(
            r#"
            INSERT INTO invoices (
                invoice_number, subscription_id, customer_id, idempotency_key,
                billing_model, billing_cycle_type, period_start, period_end,
                issue_date, due_date, subtotal_amount, discount_amount, total_amount,
                status, billable_days, cycle_days
            )
            VALUES (
                $1, $2, $3, $4,
                'prepaid', 'calendar_first', $5, $6,
                $5, $7, $8, 0, $8,
                'issued', 30, 30
            )
            RETURNING id
            "#,
            format!("INV-DUN-{suffix}"),
            sub_id,
            customer_id,
            format!("idem-dun-{suffix}"),
            d(2026, 12, 1),
            d(2026, 12, 31),
            due_date,
            total_amount,
        )
        .fetch_one(pool)
        .await
        .expect("insert inv");

        (sub_id, inv_id)
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn ptp_skips_dunning_until_expiry_and_records_audit_log(pool: PgPool) {
        let (sub_id, inv_id) =
            seed_active_subscription_with_invoice(&pool, "PTP1", d(2026, 12, 10), dec("300000"))
                .await;

        let ptp = create_promise_to_pay(
            &pool,
            CreatePromiseToPayInput {
                subscription_id: sub_id,
                invoice_id: Some(inv_id),
                promised_until: d(2026, 12, 18),
                reason: "Pelanggan janji bayar setelah gajian".into(),
                granted_by: None,
                granted_by_username: Some("cs_agent".into()),
                request_id: "req-ptp-1".into(),
            },
        )
        .await
        .expect("create ptp");
        assert_eq!(ptp.status, "active");

        // Verify append-only audit log written
        let audits = AuditRepo::list(
            &pool,
            AuditLogFilter {
                request_id: Some("req-ptp-1".into()),
                resource_type: Some("promise_to_pay".into()),
                branch_id: None,
                limit: 10,
            },
        )
        .await
        .expect("list audit");
        assert_eq!(audits.len(), 1);
        assert_eq!(audits[0].action, "promise_to_pay.granted");

        // Run dunning on 2026-12-16 (overdue 6d > grace 3d, but PTP valid until Dec 18) -> skipped!
        let run1 = run_dunning_cycle(
            &pool,
            RunDunningCycleInput {
                run_date: d(2026, 12, 16),
                policy_code: Some("default".into()),
                trace_id: "tr-ptp-skip".into(),
            },
        )
        .await
        .expect("run1");
        assert_eq!(run1.skipped_by_ptp, 1);
        assert_eq!(run1.suspended_count, 0);

        let status_after_run1: String =
            sqlx::query_scalar!("SELECT status FROM subscriptions WHERE id = $1", sub_id)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(status_after_run1, "active");

        // Run dunning on 2026-12-19 (after PTP expired) -> suspended + service.suspended outbox!
        let run2 = run_dunning_cycle(
            &pool,
            RunDunningCycleInput {
                run_date: d(2026, 12, 19),
                policy_code: Some("default".into()),
                trace_id: "tr-ptp-expire".into(),
            },
        )
        .await
        .expect("run2");
        assert_eq!(run2.suspended_count, 1);
        assert_eq!(run2.suspended_subscription_ids, vec![sub_id]);

        let status_after_run2: String =
            sqlx::query_scalar!("SELECT status FROM subscriptions WHERE id = $1", sub_id)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(status_after_run2, "suspended");
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn circuit_breaker_halts_anomalous_mass_isolation_in_db(pool: PgPool) {
        // Configure strict circuit breaker: max 20% with min_active_base = 2
        upsert_dunning_policy(
            &pool,
            UpsertDunningPolicyInput {
                code: "strict_cb".into(),
                name: "Strict Circuit Breaker".into(),
                reminder_offsets_days: vec![-5, -1, 1],
                grace_period_days: 2,
                late_fee_flat: dec("10000"),
                late_fee_percent: dec("2"),
                circuit_breaker_max_percent: dec("20"),
                circuit_breaker_min_active_base: 2,
            },
        )
        .await
        .expect("upsert policy");

        let (sub1, _) =
            seed_active_subscription_with_invoice(&pool, "CB1", d(2026, 12, 10), dec("200000"))
                .await;
        let (sub2, _) =
            seed_active_subscription_with_invoice(&pool, "CB2", d(2026, 12, 10), dec("200000"))
                .await;

        // Both active subscriptions (100% > 20%) are overdue -> circuit breaker trips!
        let summary = run_dunning_cycle(
            &pool,
            RunDunningCycleInput {
                run_date: d(2026, 12, 15),
                policy_code: Some("strict_cb".into()),
                trace_id: "tr-cb-trip".into(),
            },
        )
        .await
        .expect("run cb");

        assert!(summary.circuit_breaker_tripped);
        assert_eq!(summary.suspended_count, 0);
        assert_eq!(summary.circuit_breaker_ratio_percent, dec("100.0000"));

        for sub_id in [sub1, sub2] {
            let status: String =
                sqlx::query_scalar!("SELECT status FROM subscriptions WHERE id = $1", sub_id)
                    .fetch_one(&pool)
                    .await
                    .unwrap();
            assert_eq!(status, "active");
        }
    }
}
