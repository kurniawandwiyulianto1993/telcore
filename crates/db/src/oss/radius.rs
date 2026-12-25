use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{migrate::Migrator, postgres::PgPoolOptions, FromRow, PgPool};
use std::net::IpAddr;
use telcore_core::{
    aggregate_quota_usage, build_radius_sync_plan, validate_radius_username, AccessMethod,
    QuotaUsageSummary, RadacctSample, RadiusAccountSpec, RadiusAvPair, RadiusServiceState,
    RadiusSyncPlan,
};
use uuid::Uuid;

use crate::DbError;

pub static RADIUS_MIGRATOR: Migrator = sqlx::migrate!("./radius_migrations");

#[derive(Debug, Clone)]
pub struct RadiusDbConfig {
    pub write_url: String,
    pub read_url: String,
    pub max_connections: u32,
}

impl RadiusDbConfig {
    pub fn from_env() -> Result<Self, DbError> {
        let write_url = std::env::var("RADIUS_DATABASE_URL")
            .map_err(|_| DbError::MissingEnv("RADIUS_DATABASE_URL"))?;
        let read_url = std::env::var("RADIUS_READ_DATABASE_URL")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| write_url.clone());
        let max_connections = match std::env::var("RADIUS_DATABASE_MAX_CONNECTIONS") {
            Ok(raw) => raw.parse::<u32>().map_err(|_| DbError::InvalidConfig {
                key: "RADIUS_DATABASE_MAX_CONNECTIONS",
                value: raw,
            })?,
            Err(_) => 10,
        };
        Ok(Self {
            write_url,
            read_url,
            max_connections,
        })
    }
}

#[derive(Debug, Clone)]
pub struct RadiusPools {
    pub write: PgPool,
    pub read: PgPool,
}

impl RadiusPools {
    pub async fn connect(config: &RadiusDbConfig) -> Result<Self, DbError> {
        let write = PgPoolOptions::new()
            .max_connections(config.max_connections)
            .connect(&config.write_url)
            .await?;
        let read = if config.read_url == config.write_url {
            write.clone()
        } else {
            PgPoolOptions::new()
                .max_connections(config.max_connections)
                .connect(&config.read_url)
                .await?
        };
        Ok(Self { write, read })
    }

    pub fn from_single_pool(pool: PgPool) -> Self {
        Self {
            write: pool.clone(),
            read: pool,
        }
    }
}

pub async fn run_radius_migrations(radius_write_pool: &PgPool) -> Result<(), DbError> {
    RADIUS_MIGRATOR.run(radius_write_pool).await?;
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubscriptionRadiusAccount {
    pub id: Uuid,
    pub subscription_id: Uuid,
    pub username: String,
    pub access_method: String,
    pub password_secret_id: Option<Uuid>,
    pub isolation_group: String,
    pub sync_status: String,
    pub last_synced_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UpsertRadiusAccountInput {
    pub subscription_id: Uuid,
    pub username: String,
    pub access_method: AccessMethod,
    pub password_secret_id: Option<Uuid>,
    pub isolation_group: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct RadacctSession {
    pub radacctid: i64,
    pub acctsessionid: String,
    pub acctuniqueid: String,
    pub username: String,
    pub nasipaddress: String,
    pub nasportid: Option<String>,
    pub acctstarttime: Option<DateTime<Utc>>,
    pub acctupdatetime: Option<DateTime<Utc>>,
    pub acctstoptime: Option<DateTime<Utc>>,
    pub acctsessiontime: i64,
    pub acctinputoctets: i64,
    pub acctoutputoctets: i64,
    pub framedipaddress: Option<String>,
    pub framedipv6prefix: Option<String>,
    pub callingstationid: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RecordRadacctInput {
    pub acctsessionid: String,
    pub acctuniqueid: String,
    pub username: String,
    pub nasipaddress: String,
    pub nasportid: Option<String>,
    pub acctsessiontime: i64,
    pub acctinputoctets: i64,
    pub acctoutputoctets: i64,
    pub framedipaddress: Option<String>,
    pub framedipv6prefix: Option<String>,
    pub callingstationid: Option<String>,
    pub is_stopped: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PppoeAuthResult {
    pub accepted: bool,
    pub replies: Vec<RadiusAvPair>,
    pub groups: Vec<String>,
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

pub async fn upsert_subscription_radius_account(
    erp_pool: &PgPool,
    input: UpsertRadiusAccountInput,
) -> Result<SubscriptionRadiusAccount, DbError> {
    let username = validate_radius_username(&input.username)
        .map_err(|e| DbError::Validation(e.to_string()))?;
    let isolation_group = input
        .isolation_group
        .unwrap_or_else(|| "isolir-group".to_string());
    if isolation_group.trim().is_empty() {
        return Err(DbError::Validation(
            "isolation_group must not be empty".into(),
        ));
    }

    sqlx::query_as!(
        SubscriptionRadiusAccount,
        r#"
        INSERT INTO subscription_radius_accounts (
            subscription_id, username, access_method, password_secret_id, isolation_group, sync_status
        )
        VALUES ($1, $2, $3, $4, $5, 'pending')
        ON CONFLICT (subscription_id) DO UPDATE SET
            username = EXCLUDED.username,
            access_method = EXCLUDED.access_method,
            password_secret_id = EXCLUDED.password_secret_id,
            isolation_group = EXCLUDED.isolation_group,
            sync_status = 'pending',
            updated_at = NOW()
        RETURNING
            id, subscription_id, username, access_method, password_secret_id,
            isolation_group, sync_status, last_synced_at, created_at, updated_at
        "#,
        input.subscription_id,
        username,
        input.access_method.as_str(),
        input.password_secret_id,
        isolation_group.trim(),
    )
    .fetch_one(erp_pool)
    .await
    .map_err(map_pg_err)
}

pub async fn list_subscription_radius_accounts(
    erp_pool: &PgPool,
) -> Result<Vec<SubscriptionRadiusAccount>, DbError> {
    let rows = sqlx::query_as!(
        SubscriptionRadiusAccount,
        r#"
        SELECT
            id, subscription_id, username, access_method, password_secret_id,
            isolation_group, sync_status, last_synced_at, created_at, updated_at
        FROM subscription_radius_accounts
        ORDER BY username ASC
        "#
    )
    .fetch_all(erp_pool)
    .await?;
    Ok(rows)
}

/// Atomically replaces `radcheck`, `radreply`, and `radusergroup` entries for `plan.username`
/// inside the isolated FreeRADIUS database.
///
/// Runtime `sqlx::query` calls against `radcheck`/`radreply`/`radusergroup`/`radacct` in this
/// module are intentional: those tables live in the separate FreeRADIUS schema
/// (`crates/db/radius_migrations/`), not in the primary ERP `DATABASE_URL` checked by
/// `cargo sqlx prepare`.
pub async fn sync_radius_plan(
    radius_write_pool: &PgPool,
    plan: &RadiusSyncPlan,
) -> Result<(), DbError> {
    let mut tx = radius_write_pool.begin().await?;

    sqlx::query("DELETE FROM radcheck WHERE username = $1")
        .bind(&plan.username)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM radreply WHERE username = $1")
        .bind(&plan.username)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM radusergroup WHERE username = $1")
        .bind(&plan.username)
        .execute(&mut *tx)
        .await?;

    for row in &plan.radcheck {
        sqlx::query(
            "INSERT INTO radcheck (username, attribute, op, value) VALUES ($1, $2, $3, $4)",
        )
        .bind(&plan.username)
        .bind(&row.attribute)
        .bind(&row.op)
        .bind(&row.value)
        .execute(&mut *tx)
        .await?;
    }

    for row in &plan.radreply {
        sqlx::query(
            "INSERT INTO radreply (username, attribute, op, value) VALUES ($1, $2, $3, $4)",
        )
        .bind(&plan.username)
        .bind(&row.attribute)
        .bind(&row.op)
        .bind(&row.value)
        .execute(&mut *tx)
        .await?;
    }

    for grp in &plan.radusergroup {
        sqlx::query("INSERT INTO radusergroup (username, groupname, priority) VALUES ($1, $2, $3)")
            .bind(&plan.username)
            .bind(&grp.groupname)
            .bind(grp.priority)
            .execute(&mut *tx)
            .await?;
    }

    tx.commit().await?;
    Ok(())
}

/// Synchronizes a subscription's latest package, IPAM static IPv4 / IPv6 PD, and service status
/// from the ERP database into the isolated FreeRADIUS database.
pub async fn sync_subscription_to_radius(
    erp_pool: &PgPool,
    radius_write_pool: &PgPool,
    subscription_id: Uuid,
    password_plaintext: Option<&str>,
) -> Result<RadiusSyncPlan, DbError> {
    let rec = sqlx::query!(
        r#"
        SELECT
            a.username,
            a.access_method,
            a.isolation_group,
            s.status AS subscription_status,
            p.download_mbps,
            p.upload_mbps,
            p.radius_profile
        FROM subscription_radius_accounts a
        JOIN subscriptions s ON s.id = a.subscription_id
        JOIN service_packages p ON p.id = s.package_id
        WHERE a.subscription_id = $1
        "#,
        subscription_id
    )
    .fetch_optional(erp_pool)
    .await?
    .ok_or_else(|| DbError::Validation("subscription RADIUS account not found".into()))?;

    let allocs = sqlx::query!(
        r#"
        SELECT allocated_cidr::text AS "allocated_cidr!", allocation_kind
        FROM ipam_allocations
        WHERE subscription_id = $1 AND status = 'active'
        ORDER BY allocated_at DESC
        "#,
        subscription_id
    )
    .fetch_all(erp_pool)
    .await?;

    let mut static_ipv4 = None;
    let mut ipv6_pd = None;
    for a in allocs {
        match a.allocation_kind.as_str() {
            "static_ipv4" if static_ipv4.is_none() => static_ipv4 = Some(a.allocated_cidr),
            "ipv6_pd" if ipv6_pd.is_none() => ipv6_pd = Some(a.allocated_cidr),
            _ => {}
        }
    }

    let access_method = match rec.access_method.as_str() {
        "ipoe" => AccessMethod::Ipoe,
        _ => AccessMethod::Pppoe,
    };

    let state = match rec.subscription_status.as_str() {
        "active" => RadiusServiceState::Active,
        "terminated" => RadiusServiceState::Terminated,
        _ => RadiusServiceState::Isolated,
    };

    let spec = RadiusAccountSpec {
        username: rec.username,
        password: password_plaintext.map(ToString::to_string),
        access_method,
        state,
        download_mbps: u32::try_from(rec.download_mbps).unwrap_or(0),
        upload_mbps: u32::try_from(rec.upload_mbps).unwrap_or(0),
        radius_profile: rec.radius_profile,
        static_ipv4,
        ipv6_pd,
        isolation_group: rec.isolation_group,
    };

    let plan = build_radius_sync_plan(&spec).map_err(|e| DbError::Validation(e.to_string()))?;

    if let Err(err) = sync_radius_plan(radius_write_pool, &plan).await {
        let _ = sqlx::query!(
            r#"UPDATE subscription_radius_accounts SET sync_status = 'failed', updated_at = NOW() WHERE subscription_id = $1"#,
            subscription_id
        )
        .execute(erp_pool)
        .await;
        return Err(err);
    }

    sqlx::query!(
        r#"
        UPDATE subscription_radius_accounts
        SET sync_status = 'synced', last_synced_at = NOW(), updated_at = NOW()
        WHERE subscription_id = $1
        "#,
        subscription_id
    )
    .execute(erp_pool)
    .await?;

    Ok(plan)
}

/// Evaluates PPPoE/IPoE authentication directly against the isolated FreeRADIUS database,
/// matching FreeRADIUS `rlm_sql` behavior with zero dependency on the ERP database.
pub async fn verify_pppoe_auth_against_radius_db(
    radius_read_pool: &PgPool,
    username: &str,
    password: &str,
) -> Result<PppoeAuthResult, DbError> {
    let checks: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT attribute, TRIM(op), value FROM radcheck WHERE username = $1 ORDER BY id ASC",
    )
    .bind(username)
    .fetch_all(radius_read_pool)
    .await?;

    if checks.is_empty() {
        return Ok(PppoeAuthResult {
            accepted: false,
            replies: Vec::new(),
            groups: Vec::new(),
        });
    }

    let mut accepted = false;
    for (attr, _op, val) in &checks {
        if attr == "Auth-Type" && val == "Reject" {
            return Ok(PppoeAuthResult {
                accepted: false,
                replies: Vec::new(),
                groups: Vec::new(),
            });
        }
        if attr == "Auth-Type" && val == "Accept" {
            accepted = true;
        }
        if attr == "Cleartext-Password" && val == password {
            accepted = true;
        }
    }

    if !accepted {
        return Ok(PppoeAuthResult {
            accepted: false,
            replies: Vec::new(),
            groups: Vec::new(),
        });
    }

    let reply_rows: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT attribute, TRIM(op), value FROM radreply WHERE username = $1 ORDER BY id ASC",
    )
    .bind(username)
    .fetch_all(radius_read_pool)
    .await?;

    let replies = reply_rows
        .into_iter()
        .map(|(attribute, op, value)| RadiusAvPair {
            attribute,
            op,
            value,
        })
        .collect();

    let groups: Vec<String> = sqlx::query_scalar(
        "SELECT groupname FROM radusergroup WHERE username = $1 ORDER BY priority ASC, id ASC",
    )
    .bind(username)
    .fetch_all(radius_read_pool)
    .await?;

    Ok(PppoeAuthResult {
        accepted: true,
        replies,
        groups,
    })
}

pub async fn record_radacct_session(
    radius_write_pool: &PgPool,
    input: RecordRadacctInput,
) -> Result<RadacctSession, DbError> {
    let nas_ip: IpAddr = input.nasipaddress.trim().parse().map_err(|_| {
        DbError::Validation(format!("invalid nasipaddress: {}", input.nasipaddress))
    })?;

    let framed_ip = match input.framedipaddress {
        Some(ref raw) if !raw.trim().is_empty() => {
            let ip: IpAddr = raw
                .trim()
                .parse()
                .map_err(|_| DbError::Validation(format!("invalid framedipaddress: {raw}")))?;
            Some(ip.to_string())
        }
        _ => None,
    };

    let row = sqlx::query_as::<_, RadacctSession>(
        r#"
        INSERT INTO radacct (
            acctsessionid, acctuniqueid, username, nasipaddress, nasportid,
            acctstarttime, acctupdatetime, acctstoptime,
            acctsessiontime, acctinputoctets, acctoutputoctets,
            framedipaddress, framedipv6prefix, callingstationid
        )
        VALUES (
            $1, $2, $3, $4::text::inet, $5,
            NOW(), NOW(), CASE WHEN $12 THEN NOW() ELSE NULL END,
            $6, $7, $8,
            $9::text::inet, $10::text::cidr, $11
        )
        ON CONFLICT (acctuniqueid) DO UPDATE SET
            acctupdatetime = NOW(),
            acctstoptime = CASE WHEN $12 THEN NOW() ELSE radacct.acctstoptime END,
            acctsessiontime = EXCLUDED.acctsessiontime,
            acctinputoctets = EXCLUDED.acctinputoctets,
            acctoutputoctets = EXCLUDED.acctoutputoctets,
            framedipaddress = COALESCE(EXCLUDED.framedipaddress, radacct.framedipaddress),
            framedipv6prefix = COALESCE(EXCLUDED.framedipv6prefix, radacct.framedipv6prefix)
        RETURNING
            radacctid,
            acctsessionid,
            acctuniqueid,
            username,
            host(nasipaddress) AS nasipaddress,
            nasportid,
            acctstarttime,
            acctupdatetime,
            acctstoptime,
            acctsessiontime,
            acctinputoctets,
            acctoutputoctets,
            host(framedipaddress) AS framedipaddress,
            framedipv6prefix::text AS framedipv6prefix,
            callingstationid
        "#,
    )
    .bind(&input.acctsessionid)
    .bind(&input.acctuniqueid)
    .bind(&input.username)
    .bind(nas_ip.to_string())
    .bind(&input.nasportid)
    .bind(input.acctsessiontime)
    .bind(input.acctinputoctets)
    .bind(input.acctoutputoctets)
    .bind(framed_ip)
    .bind(&input.framedipv6prefix)
    .bind(&input.callingstationid)
    .bind(input.is_stopped)
    .fetch_one(radius_write_pool)
    .await
    .map_err(map_pg_err)?;

    Ok(row)
}

pub async fn list_active_radacct_sessions(
    radius_read_pool: &PgPool,
    username_filter: Option<&str>,
) -> Result<Vec<RadacctSession>, DbError> {
    let rows = if let Some(u) = username_filter.filter(|s| !s.trim().is_empty()) {
        sqlx::query_as::<_, RadacctSession>(
            r#"
            SELECT
                radacctid, acctsessionid, acctuniqueid, username,
                host(nasipaddress) AS nasipaddress, nasportid,
                acctstarttime, acctupdatetime, acctstoptime,
                acctsessiontime, acctinputoctets, acctoutputoctets,
                host(framedipaddress) AS framedipaddress,
                framedipv6prefix::text AS framedipv6prefix,
                callingstationid
            FROM radacct
            WHERE acctstoptime IS NULL AND username = $1
            ORDER BY acctstarttime DESC
            "#,
        )
        .bind(u.trim())
        .fetch_all(radius_read_pool)
        .await?
    } else {
        sqlx::query_as::<_, RadacctSession>(
            r#"
            SELECT
                radacctid, acctsessionid, acctuniqueid, username,
                host(nasipaddress) AS nasipaddress, nasportid,
                acctstarttime, acctupdatetime, acctstoptime,
                acctsessiontime, acctinputoctets, acctoutputoctets,
                host(framedipaddress) AS framedipaddress,
                framedipv6prefix::text AS framedipv6prefix,
                callingstationid
            FROM radacct
            WHERE acctstoptime IS NULL
            ORDER BY acctstarttime DESC
            "#,
        )
        .fetch_all(radius_read_pool)
        .await?
    };
    Ok(rows)
}

pub async fn get_username_quota_usage(
    radius_read_pool: &PgPool,
    username: &str,
) -> Result<QuotaUsageSummary, DbError> {
    let rows: Vec<(i64, i64, i64, bool)> = sqlx::query_as(
        r#"
        SELECT acctinputoctets, acctoutputoctets, acctsessiontime, (acctstoptime IS NULL)
        FROM radacct
        WHERE username = $1
        "#,
    )
    .bind(username.trim())
    .fetch_all(radius_read_pool)
    .await?;

    let samples: Vec<RadacctSample> = rows
        .into_iter()
        .map(|(inp, out, secs, is_active)| RadacctSample {
            input_octets: u64::try_from(inp.max(0)).unwrap_or(0),
            output_octets: u64::try_from(out.max(0)).unwrap_or(0),
            session_seconds: u64::try_from(secs.max(0)).unwrap_or(0),
            is_active,
        })
        .collect();

    Ok(aggregate_quota_usage(&samples))
}
