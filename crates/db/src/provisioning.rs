use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::PgPool;
use std::net::IpAddr;
use telcore_core::{
    compute_retry_delay_secs, select_packet_code, NasStrategy, NasVendorProfile,
    ProvisioningEventType, RadiusPacketCode,
};
use uuid::Uuid;

use crate::DbError;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NasCoaConfig {
    pub id: Uuid,
    pub device_id: Option<Uuid>,
    pub nas_ip: String,
    pub coa_port: i32,
    pub vendor_profile: String,
    pub strategy: String,
    pub secret_id: Option<Uuid>,
    pub timeout_ms: i32,
    pub is_active: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UpsertNasCoaConfigInput {
    pub device_id: Option<Uuid>,
    pub nas_ip: String,
    pub coa_port: Option<i32>,
    pub vendor_profile: NasVendorProfile,
    pub strategy: NasStrategy,
    pub secret_id: Option<Uuid>,
    pub timeout_ms: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetworkProvisioningJob {
    pub id: Uuid,
    pub idempotency_key: String,
    pub trace_id: String,
    pub subscription_id: Uuid,
    pub event_type: String,
    pub username: String,
    pub nas_ip: String,
    pub coa_port: i32,
    pub strategy: String,
    pub packet_type: String,
    pub payload: Value,
    pub status: String,
    pub attempts: i32,
    pub max_attempts: i32,
    pub next_attempt_at: DateTime<Utc>,
    pub nas_response_code: Option<String>,
    pub nas_response_message: Option<String>,
    pub last_error: Option<String>,
    pub completed_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct EnqueueProvisioningJobInput {
    pub idempotency_key: String,
    pub trace_id: String,
    pub subscription_id: Uuid,
    pub event_type: ProvisioningEventType,
    pub username: String,
    pub nas_ip: String,
    pub coa_port: Option<i32>,
    pub strategy: Option<NasStrategy>,
    pub payload: Value,
    pub max_attempts: Option<i32>,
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

pub async fn upsert_nas_coa_config(
    pool: &PgPool,
    input: UpsertNasCoaConfigInput,
) -> Result<NasCoaConfig, DbError> {
    let nas_ip: IpAddr = input
        .nas_ip
        .trim()
        .parse()
        .map_err(|_| DbError::Validation(format!("invalid nas_ip: {}", input.nas_ip)))?;
    let coa_port = input.coa_port.unwrap_or(3799);
    if !(1..=65535).contains(&coa_port) {
        return Err(DbError::Validation("coa_port must be 1..=65535".into()));
    }
    let timeout_ms = input.timeout_ms.unwrap_or(3000);
    if timeout_ms <= 0 {
        return Err(DbError::Validation("timeout_ms must be positive".into()));
    }

    sqlx::query_as!(
        NasCoaConfig,
        r#"
        INSERT INTO nas_coa_configs (
            device_id, nas_ip, coa_port, vendor_profile, strategy, secret_id, timeout_ms
        )
        VALUES ($1, $2::text::inet, $3, $4, $5, $6, $7)
        ON CONFLICT (nas_ip) DO UPDATE SET
            device_id = COALESCE(EXCLUDED.device_id, nas_coa_configs.device_id),
            coa_port = EXCLUDED.coa_port,
            vendor_profile = EXCLUDED.vendor_profile,
            strategy = EXCLUDED.strategy,
            secret_id = COALESCE(EXCLUDED.secret_id, nas_coa_configs.secret_id),
            timeout_ms = EXCLUDED.timeout_ms,
            is_active = TRUE,
            updated_at = NOW()
        RETURNING
            id,
            device_id,
            host(nas_ip) AS "nas_ip!",
            coa_port,
            vendor_profile,
            strategy,
            secret_id,
            timeout_ms,
            is_active,
            created_at,
            updated_at
        "#,
        input.device_id,
        nas_ip.to_string(),
        coa_port,
        input.vendor_profile.as_str(),
        input.strategy.as_str(),
        input.secret_id,
        timeout_ms,
    )
    .fetch_one(pool)
    .await
    .map_err(map_pg_err)
}

pub async fn list_nas_coa_configs(pool: &PgPool) -> Result<Vec<NasCoaConfig>, DbError> {
    let rows = sqlx::query_as!(
        NasCoaConfig,
        r#"
        SELECT
            id,
            device_id,
            host(nas_ip) AS "nas_ip!",
            coa_port,
            vendor_profile,
            strategy,
            secret_id,
            timeout_ms,
            is_active,
            created_at,
            updated_at
        FROM nas_coa_configs
        ORDER BY nas_ip ASC
        "#
    )
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

pub async fn get_nas_coa_config_by_ip(
    pool: &PgPool,
    nas_ip: &str,
) -> Result<Option<NasCoaConfig>, DbError> {
    let ip: IpAddr = nas_ip
        .trim()
        .parse()
        .map_err(|_| DbError::Validation(format!("invalid nas_ip: {nas_ip}")))?;
    let row = sqlx::query_as!(
        NasCoaConfig,
        r#"
        SELECT
            id,
            device_id,
            host(nas_ip) AS "nas_ip!",
            coa_port,
            vendor_profile,
            strategy,
            secret_id,
            timeout_ms,
            is_active,
            created_at,
            updated_at
        FROM nas_coa_configs
        WHERE nas_ip = $1::text::inet
        "#,
        ip.to_string(),
    )
    .fetch_optional(pool)
    .await?;
    Ok(row)
}

pub async fn enqueue_provisioning_job(
    pool: &PgPool,
    input: EnqueueProvisioningJobInput,
) -> Result<NetworkProvisioningJob, DbError> {
    let idem = input.idempotency_key.trim();
    if idem.is_empty() || idem.len() > 128 {
        return Err(DbError::Validation("invalid idempotency_key".into()));
    }
    let nas_ip: IpAddr = input
        .nas_ip
        .trim()
        .parse()
        .map_err(|_| DbError::Validation(format!("invalid nas_ip: {}", input.nas_ip)))?;

    let nas_cfg = get_nas_coa_config_by_ip(pool, &nas_ip.to_string()).await?;
    let strategy = match input.strategy {
        Some(s) => s,
        None => match nas_cfg.as_ref().map(|c| c.strategy.as_str()) {
            Some("disconnect") => NasStrategy::Disconnect,
            _ => NasStrategy::Coa,
        },
    };
    let coa_port = input
        .coa_port
        .or_else(|| nas_cfg.as_ref().map(|c| c.coa_port))
        .unwrap_or(3799);
    let max_attempts = input.max_attempts.unwrap_or(5).max(1);

    let packet_code = select_packet_code(strategy, input.event_type);
    let packet_type = match packet_code {
        RadiusPacketCode::CoaRequest => "coa_request",
        _ => "disconnect_request",
    };

    let inserted = sqlx::query_as!(
        NetworkProvisioningJob,
        r#"
        INSERT INTO network_provisioning_jobs (
            idempotency_key, trace_id, subscription_id, event_type, username,
            nas_ip, coa_port, strategy, packet_type, payload, max_attempts
        )
        VALUES ($1, $2, $3, $4, $5, $6::text::inet, $7, $8, $9, $10, $11)
        ON CONFLICT (idempotency_key) DO NOTHING
        RETURNING
            id, idempotency_key, trace_id, subscription_id, event_type, username,
            host(nas_ip) AS "nas_ip!", coa_port, strategy, packet_type, payload,
            status, attempts, max_attempts, next_attempt_at,
            nas_response_code, nas_response_message, last_error, completed_at,
            created_at, updated_at
        "#,
        idem,
        input.trace_id.trim(),
        input.subscription_id,
        input.event_type.as_str(),
        input.username.trim(),
        nas_ip.to_string(),
        coa_port,
        strategy.as_str(),
        packet_type,
        input.payload,
        max_attempts,
    )
    .fetch_optional(pool)
    .await
    .map_err(map_pg_err)?;

    if let Some(job) = inserted {
        return Ok(job);
    }

    sqlx::query_as!(
        NetworkProvisioningJob,
        r#"
        SELECT
            id, idempotency_key, trace_id, subscription_id, event_type, username,
            host(nas_ip) AS "nas_ip!", coa_port, strategy, packet_type, payload,
            status, attempts, max_attempts, next_attempt_at,
            nas_response_code, nas_response_message, last_error, completed_at,
            created_at, updated_at
        FROM network_provisioning_jobs
        WHERE idempotency_key = $1
        "#,
        idem,
    )
    .fetch_one(pool)
    .await
    .map_err(map_pg_err)
}

pub async fn claim_due_provisioning_jobs(
    pool: &PgPool,
    now: DateTime<Utc>,
    limit: i64,
) -> Result<Vec<NetworkProvisioningJob>, DbError> {
    let rows = sqlx::query_as!(
        NetworkProvisioningJob,
        r#"
        WITH due AS (
            SELECT id
            FROM network_provisioning_jobs
            WHERE status IN ('queued', 'retrying') AND next_attempt_at <= $1
            ORDER BY next_attempt_at ASC, created_at ASC
            FOR UPDATE SKIP LOCKED
            LIMIT $2
        )
        UPDATE network_provisioning_jobs j
        SET status = 'running', attempts = j.attempts + 1, updated_at = NOW()
        FROM due
        WHERE j.id = due.id
        RETURNING
            j.id, j.idempotency_key, j.trace_id, j.subscription_id, j.event_type, j.username,
            host(j.nas_ip) AS "nas_ip!", j.coa_port, j.strategy, j.packet_type, j.payload,
            j.status, j.attempts, j.max_attempts, j.next_attempt_at,
            j.nas_response_code, j.nas_response_message, j.last_error, j.completed_at,
            j.created_at, j.updated_at
        "#,
        now,
        limit.max(1),
    )
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

pub async fn mark_provisioning_job_succeeded(
    pool: &PgPool,
    job_id: Uuid,
    nas_response_code: &str,
    nas_response_message: Option<&str>,
) -> Result<NetworkProvisioningJob, DbError> {
    sqlx::query_as!(
        NetworkProvisioningJob,
        r#"
        UPDATE network_provisioning_jobs
        SET
            status = 'succeeded',
            nas_response_code = $2,
            nas_response_message = $3,
            last_error = NULL,
            completed_at = NOW(),
            updated_at = NOW()
        WHERE id = $1
        RETURNING
            id, idempotency_key, trace_id, subscription_id, event_type, username,
            host(nas_ip) AS "nas_ip!", coa_port, strategy, packet_type, payload,
            status, attempts, max_attempts, next_attempt_at,
            nas_response_code, nas_response_message, last_error, completed_at,
            created_at, updated_at
        "#,
        job_id,
        nas_response_code,
        nas_response_message,
    )
    .fetch_one(pool)
    .await
    .map_err(map_pg_err)
}

pub async fn mark_provisioning_job_failure(
    pool: &PgPool,
    job_id: Uuid,
    nas_response_code: Option<&str>,
    nas_response_message: Option<&str>,
    error_message: &str,
    base_backoff_secs: u64,
    max_backoff_secs: u64,
) -> Result<NetworkProvisioningJob, DbError> {
    let meta = sqlx::query!(
        "SELECT attempts, max_attempts FROM network_provisioning_jobs WHERE id = $1",
        job_id
    )
    .fetch_one(pool)
    .await?;

    let (next_status, next_attempt_at) = if meta.attempts < meta.max_attempts {
        let delay = compute_retry_delay_secs(
            u32::try_from(meta.attempts.max(1)).unwrap_or(1),
            base_backoff_secs,
            max_backoff_secs,
        );
        (
            "retrying",
            Utc::now() + Duration::seconds(i64::try_from(delay).unwrap_or(60)),
        )
    } else {
        ("failed", Utc::now())
    };

    sqlx::query_as!(
        NetworkProvisioningJob,
        r#"
        UPDATE network_provisioning_jobs
        SET
            status = $2,
            next_attempt_at = $3,
            nas_response_code = $4,
            nas_response_message = $5,
            last_error = $6,
            updated_at = NOW()
        WHERE id = $1
        RETURNING
            id, idempotency_key, trace_id, subscription_id, event_type, username,
            host(nas_ip) AS "nas_ip!", coa_port, strategy, packet_type, payload,
            status, attempts, max_attempts, next_attempt_at,
            nas_response_code, nas_response_message, last_error, completed_at,
            created_at, updated_at
        "#,
        job_id,
        next_status,
        next_attempt_at,
        nas_response_code,
        nas_response_message,
        error_message,
    )
    .fetch_one(pool)
    .await
    .map_err(map_pg_err)
}

pub async fn manual_retry_provisioning_job(
    pool: &PgPool,
    job_id: Uuid,
) -> Result<NetworkProvisioningJob, DbError> {
    sqlx::query_as!(
        NetworkProvisioningJob,
        r#"
        UPDATE network_provisioning_jobs
        SET
            status = 'queued',
            attempts = 0,
            next_attempt_at = NOW(),
            last_error = NULL,
            completed_at = NULL,
            updated_at = NOW()
        WHERE id = $1 AND status IN ('failed', 'retrying')
        RETURNING
            id, idempotency_key, trace_id, subscription_id, event_type, username,
            host(nas_ip) AS "nas_ip!", coa_port, strategy, packet_type, payload,
            status, attempts, max_attempts, next_attempt_at,
            nas_response_code, nas_response_message, last_error, completed_at,
            created_at, updated_at
        "#,
        job_id,
    )
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| {
        DbError::Validation("retryable provisioning job (failed/retrying) not found".into())
    })
}

pub async fn list_provisioning_jobs(
    pool: &PgPool,
    status_filter: Option<&str>,
) -> Result<Vec<NetworkProvisioningJob>, DbError> {
    let rows = if let Some(st) = status_filter.filter(|s| !s.trim().is_empty()) {
        sqlx::query_as!(
            NetworkProvisioningJob,
            r#"
            SELECT
                id, idempotency_key, trace_id, subscription_id, event_type, username,
                host(nas_ip) AS "nas_ip!", coa_port, strategy, packet_type, payload,
                status, attempts, max_attempts, next_attempt_at,
                nas_response_code, nas_response_message, last_error, completed_at,
                created_at, updated_at
            FROM network_provisioning_jobs
            WHERE status = $1
            ORDER BY created_at DESC
            LIMIT 200
            "#,
            st.trim(),
        )
        .fetch_all(pool)
        .await?
    } else {
        sqlx::query_as!(
            NetworkProvisioningJob,
            r#"
            SELECT
                id, idempotency_key, trace_id, subscription_id, event_type, username,
                host(nas_ip) AS "nas_ip!", coa_port, strategy, packet_type, payload,
                status, attempts, max_attempts, next_attempt_at,
                nas_response_code, nas_response_message, last_error, completed_at,
                created_at, updated_at
            FROM network_provisioning_jobs
            ORDER BY created_at DESC
            LIMIT 200
            "#
        )
        .fetch_all(pool)
        .await?
    };
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn seed_sub(pool: &PgPool) -> Uuid {
        let sfx = &Uuid::new_v4().to_string()[..6];
        let bid: Uuid = sqlx::query_scalar!(
            "INSERT INTO branches (code, name) VALUES ($1, 'JKT') RETURNING id",
            format!("PB-{sfx}")
        )
        .fetch_one(pool)
        .await
        .expect("branch");
        let pid: Uuid = sqlx::query_scalar!(
            "INSERT INTO service_packages (code, name, download_mbps, upload_mbps, currency, otc_amount, mrc_amount, sla_tier, radius_profile)
             VALUES ($1, 'F100', 100, 100, 'IDR', 0, 300000, 'gold', 'prof-100m') RETURNING id",
            format!("PP-{sfx}")
        )
        .fetch_one(pool)
        .await
        .expect("pkg");
        let cid: Uuid = sqlx::query_scalar!(
            "INSERT INTO customers (customer_code, customer_type, full_name, phone, billing_address)
             VALUES ($1, 'residential', 'Prov Cust', '0812121212', 'Jakarta') RETURNING id",
            format!("PC-{sfx}")
        )
        .fetch_one(pool)
        .await
        .expect("cust");
        let lid: Uuid = sqlx::query_scalar!(
            "INSERT INTO customer_service_locations (customer_id, branch_id, site_label, installation_address)
             VALUES ($1, $2, 'Home', 'Jakarta') RETURNING id",
            cid,
            bid
        )
        .fetch_one(pool)
        .await
        .expect("loc");
        sqlx::query_scalar!(
            "INSERT INTO subscriptions (subscription_code, customer_id, service_location_id, package_id, status)
             VALUES ($1, $2, $3, $4, 'active') RETURNING id",
            format!("PS-{sfx}"),
            cid,
            lid,
            pid
        )
        .fetch_one(pool)
        .await
        .expect("sub")
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn provisioning_queue_enforces_idempotency_backoff_and_manual_retry(pool: PgPool) {
        let sub_id = seed_sub(&pool).await;

        upsert_nas_coa_config(
            &pool,
            UpsertNasCoaConfigInput {
                device_id: None,
                nas_ip: "10.250.0.1".into(),
                coa_port: Some(3799),
                vendor_profile: NasVendorProfile::AccelPpp,
                strategy: NasStrategy::Coa,
                secret_id: None,
                timeout_ms: Some(2000),
            },
        )
        .await
        .expect("nas cfg");

        let j1 = enqueue_provisioning_job(
            &pool,
            EnqueueProvisioningJobInput {
                idempotency_key: "idem-plan-change-001".into(),
                trace_id: "trace-001".into(),
                subscription_id: sub_id,
                event_type: ProvisioningEventType::ServicePlanChanged,
                username: "cust1@telcore.id".into(),
                nas_ip: "10.250.0.1".into(),
                coa_port: None,
                strategy: None,
                payload: serde_json::json!({"rate_limit": "50M/100M"}),
                max_attempts: Some(2),
            },
        )
        .await
        .expect("j1");

        // Duplicate idempotency_key returns same job ID without duplicating
        let j1_dup = enqueue_provisioning_job(
            &pool,
            EnqueueProvisioningJobInput {
                idempotency_key: "idem-plan-change-001".into(),
                trace_id: "trace-001".into(),
                subscription_id: sub_id,
                event_type: ProvisioningEventType::ServicePlanChanged,
                username: "cust1@telcore.id".into(),
                nas_ip: "10.250.0.1".into(),
                coa_port: None,
                strategy: None,
                payload: serde_json::json!({"rate_limit": "50M/100M"}),
                max_attempts: Some(2),
            },
        )
        .await
        .expect("j1 dup");
        assert_eq!(j1.id, j1_dup.id);
        assert_eq!(j1.packet_type, "coa_request");

        // Attempt 1 -> claim & fail -> retrying
        let claimed1 = claim_due_provisioning_jobs(&pool, Utc::now(), 10)
            .await
            .expect("claim 1");
        assert_eq!(claimed1.len(), 1);
        assert_eq!(claimed1[0].attempts, 1);

        let f1 = mark_provisioning_job_failure(
            &pool,
            j1.id,
            Some("CoA-NAK"),
            Some("Session Context Not Found"),
            "NAS returned CoA-NAK",
            1,
            30,
        )
        .await
        .expect("f1");
        assert_eq!(f1.status, "retrying");
        assert_eq!(f1.nas_response_code.as_deref(), Some("CoA-NAK"));

        // Attempt 2 -> claim in future & fail -> failed (exhausted max_attempts=2)
        let claimed2 = claim_due_provisioning_jobs(&pool, Utc::now() + Duration::seconds(10), 10)
            .await
            .expect("claim 2");
        assert_eq!(claimed2.len(), 1);
        assert_eq!(claimed2[0].attempts, 2);

        let f2 = mark_provisioning_job_failure(&pool, j1.id, None, None, "UDP timeout", 1, 30)
            .await
            .expect("f2");
        assert_eq!(f2.status, "failed");

        // NOC manual retry resets to queued
        let retried = manual_retry_provisioning_job(&pool, j1.id)
            .await
            .expect("manual retry");
        assert_eq!(retried.status, "queued");
        assert_eq!(retried.attempts, 0);
    }
}
