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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::oss::network::{
        allocate_ipam, create_ipam_prefix, AllocateIpamInput, CreateIpamPrefixInput,
    };
    use telcore_core::{AllocationKind, IpamPurpose};

    async fn create_isolated_radius_db() -> (String, PgPool) {
        let base_url = std::env::var("DATABASE_URL")
            .unwrap_or_else(|_| "postgres://telcore:telcore@127.0.0.1:5432/telcore".to_string());
        let (prefix, _) = base_url
            .rsplit_once('/')
            .expect("DATABASE_URL must contain /dbname");
        let admin_url = format!("{prefix}/postgres");
        let admin_pool = PgPoolOptions::new()
            .max_connections(2)
            .connect(&admin_url)
            .await
            .expect("connect postgres admin db");

        let db_name = format!("radius_iso_{}", Uuid::new_v4().simple());
        sqlx::query(&format!("CREATE DATABASE {db_name}"))
            .execute(&admin_pool)
            .await
            .expect("create isolated radius test database");
        admin_pool.close().await;

        let radius_url = format!("{prefix}/{db_name}");
        let radius_pool = PgPoolOptions::new()
            .max_connections(5)
            .connect(&radius_url)
            .await
            .expect("connect isolated radius db");
        run_radius_migrations(&radius_pool)
            .await
            .expect("run radius migrations");
        (db_name, radius_pool)
    }

    async fn drop_isolated_radius_db(db_name: &str, radius_pool: PgPool) {
        radius_pool.close().await;
        let base_url = std::env::var("DATABASE_URL")
            .unwrap_or_else(|_| "postgres://telcore:telcore@127.0.0.1:5432/telcore".to_string());
        let (prefix, _) = base_url
            .rsplit_once('/')
            .expect("DATABASE_URL must contain /dbname");
        let admin_pool = PgPoolOptions::new()
            .max_connections(2)
            .connect(&format!("{prefix}/postgres"))
            .await
            .expect("connect postgres admin db");
        let _ = sqlx::query(&format!("DROP DATABASE IF EXISTS {db_name} WITH (FORCE)"))
            .execute(&admin_pool)
            .await;
        admin_pool.close().await;
    }

    async fn seed_subscription(erp_pool: &PgPool) -> (Uuid, Uuid, Uuid, Uuid) {
        let suffix = &Uuid::new_v4().to_string()[..6];
        let branch_id: Uuid = sqlx::query_scalar!(
            r#"INSERT INTO branches (code, name) VALUES ($1, 'Cabang Radius') RETURNING id"#,
            format!("RBR-{suffix}")
        )
        .fetch_one(erp_pool)
        .await
        .expect("branch");

        let pkg_50_id: Uuid = sqlx::query_scalar!(
            r#"INSERT INTO service_packages (code, name, download_mbps, upload_mbps, currency, otc_amount, mrc_amount, sla_tier, radius_profile)
               VALUES ($1, 'Fiber 50M', 50, 25, 'IDR', 100000, 250000, 'gold', 'prof-50m') RETURNING id"#,
            format!("RPKG50-{suffix}")
        )
        .fetch_one(erp_pool)
        .await
        .expect("pkg50");

        let pkg_100_id: Uuid = sqlx::query_scalar!(
            r#"INSERT INTO service_packages (code, name, download_mbps, upload_mbps, currency, otc_amount, mrc_amount, sla_tier, radius_profile)
               VALUES ($1, 'Fiber 100M', 100, 50, 'IDR', 100000, 400000, 'gold', 'prof-100m') RETURNING id"#,
            format!("RPKG100-{suffix}")
        )
        .fetch_one(erp_pool)
        .await
        .expect("pkg100");

        let cust_id: Uuid = sqlx::query_scalar!(
            r#"INSERT INTO customers (customer_code, customer_type, full_name, phone, billing_address)
               VALUES ($1, 'residential', 'Budi AAA', '08123456789', 'Jakarta') RETURNING id"#,
            format!("RCUST-{suffix}")
        )
        .fetch_one(erp_pool)
        .await
        .expect("cust");

        let loc_id: Uuid = sqlx::query_scalar!(
            r#"INSERT INTO customer_service_locations (customer_id, branch_id, site_label, installation_address)
               VALUES ($1, $2, 'Home', 'Jakarta') RETURNING id"#,
            cust_id,
            branch_id
        )
        .fetch_one(erp_pool)
        .await
        .expect("loc");

        let sub_id: Uuid = sqlx::query_scalar!(
            r#"INSERT INTO subscriptions (subscription_code, customer_id, service_location_id, package_id, status)
               VALUES ($1, $2, $3, $4, 'active') RETURNING id"#,
            format!("RSUB-{suffix}"),
            cust_id,
            loc_id,
            pkg_50_id
        )
        .fetch_one(erp_pool)
        .await
        .expect("sub");

        (branch_id, sub_id, pkg_50_id, pkg_100_id)
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn freeradius_auth_and_active_sessions_survive_erp_db_shutdown(erp_pool: PgPool) {
        let (radius_db_name, radius_pool) = create_isolated_radius_db().await;
        let (branch_id, sub_id, _, _) = seed_subscription(&erp_pool).await;

        let pfx = create_ipam_prefix(
            &erp_pool,
            CreateIpamPrefixInput {
                branch_id,
                pop_id: None,
                parent_prefix_id: None,
                name: "Radius Static v4".into(),
                prefix: "103.55.10.0/24".into(),
                purpose: IpamPurpose::StaticIpv4,
                pool_name: Some("POOL-STATIC".into()),
                gateway: Some("103.55.10.1".into()),
                vlan_id: Some(100),
            },
        )
        .await
        .expect("prefix");

        allocate_ipam(
            &erp_pool,
            AllocateIpamInput {
                prefix_id: pfx.id,
                subscription_id: sub_id,
                allocated_cidr: "103.55.10.42/32".into(),
                allocation_kind: AllocationKind::StaticIpv4,
            },
        )
        .await
        .expect("alloc");

        upsert_subscription_radius_account(
            &erp_pool,
            UpsertRadiusAccountInput {
                subscription_id: sub_id,
                username: "budi.aaa@telcore.id".into(),
                access_method: AccessMethod::Pppoe,
                password_secret_id: None,
                isolation_group: Some("isolir-group".into()),
            },
        )
        .await
        .expect("radius account");

        sync_subscription_to_radius(&erp_pool, &radius_pool, sub_id, Some("Ppp0e!Pass"))
            .await
            .expect("sync");

        // Record an active PPPoE session in isolated radacct
        record_radacct_session(
            &radius_pool,
            RecordRadacctInput {
                acctsessionid: "sess-001".into(),
                acctuniqueid: "uniq-001".into(),
                username: "budi.aaa@telcore.id".into(),
                nasipaddress: "10.0.0.1".into(),
                nasportid: Some("ether1-vlan100".into()),
                acctsessiontime: 1800,
                acctinputoctets: 500_000,
                acctoutputoctets: 2_500_000,
                framedipaddress: Some("103.55.10.42".into()),
                framedipv6prefix: None,
                callingstationid: Some("AA:BB:CC:11:22:33".into()),
                is_stopped: false,
            },
        )
        .await
        .expect("radacct");

        // Simulate complete ERP / api-server / billing-worker outage by closing ERP pool
        erp_pool.close().await;
        assert!(erp_pool.is_closed());

        // New PPPoE authentication MUST still succeed against the isolated FreeRADIUS DB
        let auth =
            verify_pppoe_auth_against_radius_db(&radius_pool, "budi.aaa@telcore.id", "Ppp0e!Pass")
                .await
                .expect("auth must succeed while ERP is down");
        assert!(auth.accepted);
        assert_eq!(auth.groups, vec!["prof-50m".to_string()]);
        assert!(auth
            .replies
            .iter()
            .any(|r| r.attribute == "Framed-IP-Address" && r.value == "103.55.10.42"));

        // Active radacct sessions & quota usage remain fully operational
        let active = list_active_radacct_sessions(&radius_pool, Some("budi.aaa@telcore.id"))
            .await
            .expect("active sessions");
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].framedipaddress.as_deref(), Some("103.55.10.42"));

        let usage = get_username_quota_usage(&radius_pool, "budi.aaa@telcore.id")
            .await
            .expect("quota usage");
        assert_eq!(usage.total_bytes, 3_000_000);
        assert_eq!(usage.active_sessions, 1);

        drop_isolated_radius_db(&radius_db_name, radius_pool).await;
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn package_upgrade_static_ip_change_isolation_and_termination_sync_consistently(
        erp_pool: PgPool,
    ) {
        let (radius_db_name, radius_pool) = create_isolated_radius_db().await;
        let (branch_id, sub_id, _, pkg_100_id) = seed_subscription(&erp_pool).await;

        upsert_subscription_radius_account(
            &erp_pool,
            UpsertRadiusAccountInput {
                subscription_id: sub_id,
                username: "sync.user@telcore.id".into(),
                access_method: AccessMethod::Pppoe,
                password_secret_id: None,
                isolation_group: Some("isolir-group".into()),
            },
        )
        .await
        .expect("account");

        // 1. Initial 50M active sync
        sync_subscription_to_radius(&erp_pool, &radius_pool, sub_id, Some("InitPass1"))
            .await
            .expect("sync 1");
        let auth1 =
            verify_pppoe_auth_against_radius_db(&radius_pool, "sync.user@telcore.id", "InitPass1")
                .await
                .expect("auth 1");
        assert!(auth1.accepted);
        assert!(auth1
            .replies
            .iter()
            .any(|r| r.attribute == "Mikrotik-Rate-Limit" && r.value == "25M/50M"));

        // 2. Upgrade package to 100M + allocate static IPv4 & IPv6 PD
        sqlx::query!(
            "UPDATE subscriptions SET package_id = $1 WHERE id = $2",
            pkg_100_id,
            sub_id
        )
        .execute(&erp_pool)
        .await
        .expect("upgrade pkg");

        let v4_pfx = create_ipam_prefix(
            &erp_pool,
            CreateIpamPrefixInput {
                branch_id,
                pop_id: None,
                parent_prefix_id: None,
                name: "V4 Pool".into(),
                prefix: "103.66.10.0/24".into(),
                purpose: IpamPurpose::StaticIpv4,
                pool_name: None,
                gateway: None,
                vlan_id: None,
            },
        )
        .await
        .expect("v4 pfx");
        allocate_ipam(
            &erp_pool,
            AllocateIpamInput {
                prefix_id: v4_pfx.id,
                subscription_id: sub_id,
                allocated_cidr: "103.66.10.77/32".into(),
                allocation_kind: AllocationKind::StaticIpv4,
            },
        )
        .await
        .expect("v4 alloc");

        let v6_pfx = create_ipam_prefix(
            &erp_pool,
            CreateIpamPrefixInput {
                branch_id,
                pop_id: None,
                parent_prefix_id: None,
                name: "V6 PD Pool".into(),
                prefix: "2001:db8:cafe::/48".into(),
                purpose: IpamPurpose::Ipv6Pd,
                pool_name: None,
                gateway: None,
                vlan_id: None,
            },
        )
        .await
        .expect("v6 pfx");
        allocate_ipam(
            &erp_pool,
            AllocateIpamInput {
                prefix_id: v6_pfx.id,
                subscription_id: sub_id,
                allocated_cidr: "2001:db8:cafe:0200::/56".into(),
                allocation_kind: AllocationKind::Ipv6Pd,
            },
        )
        .await
        .expect("v6 alloc");

        sync_subscription_to_radius(&erp_pool, &radius_pool, sub_id, Some("InitPass1"))
            .await
            .expect("sync 2");
        let auth2 =
            verify_pppoe_auth_against_radius_db(&radius_pool, "sync.user@telcore.id", "InitPass1")
                .await
                .expect("auth 2");
        assert!(auth2.accepted);
        assert_eq!(auth2.groups, vec!["prof-100m".to_string()]);
        assert!(auth2
            .replies
            .iter()
            .any(|r| r.attribute == "Mikrotik-Rate-Limit" && r.value == "50M/100M"));
        assert!(auth2
            .replies
            .iter()
            .any(|r| r.attribute == "Framed-IP-Address" && r.value == "103.66.10.77"));
        assert!(
            auth2
                .replies
                .iter()
                .any(|r| r.attribute == "Delegated-IPv6-Prefix"
                    && r.value == "2001:db8:cafe:200::/56")
        );

        // 3. Suspend subscription -> Isolated (isolir-group, pool-isolir, no static IP)
        sqlx::query!(
            "UPDATE subscriptions SET status = 'suspended' WHERE id = $1",
            sub_id
        )
        .execute(&erp_pool)
        .await
        .expect("suspend");
        sync_subscription_to_radius(&erp_pool, &radius_pool, sub_id, Some("InitPass1"))
            .await
            .expect("sync 3");
        let auth3 =
            verify_pppoe_auth_against_radius_db(&radius_pool, "sync.user@telcore.id", "InitPass1")
                .await
                .expect("auth 3");
        assert!(auth3.accepted);
        assert_eq!(auth3.groups, vec!["isolir-group".to_string()]);
        assert!(auth3
            .replies
            .iter()
            .any(|r| r.attribute == "Framed-Pool" && r.value == "pool-isolir"));
        assert!(!auth3
            .replies
            .iter()
            .any(|r| r.attribute == "Framed-IP-Address"));

        // 4. Terminate subscription -> Auth-Type := Reject
        sqlx::query!(
            "UPDATE subscriptions SET status = 'terminated' WHERE id = $1",
            sub_id
        )
        .execute(&erp_pool)
        .await
        .expect("terminate");
        sync_subscription_to_radius(&erp_pool, &radius_pool, sub_id, Some("InitPass1"))
            .await
            .expect("sync 4");
        let auth4 =
            verify_pppoe_auth_against_radius_db(&radius_pool, "sync.user@telcore.id", "InitPass1")
                .await
                .expect("auth 4");
        assert!(!auth4.accepted);

        drop_isolated_radius_db(&radius_db_name, radius_pool).await;
    }
}
