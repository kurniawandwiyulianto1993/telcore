use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use telcore_core::{RadiusSyncPlan, TraceId};
use telcore_db::radius::sync_subscription_to_radius;
use telcore_events::EventEnvelope;
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct NetworkWorkerConfig {
    pub nats_url: String,
    pub stream_name: String,
    pub durable_name: String,
}

impl NetworkWorkerConfig {
    pub fn from_env() -> Result<Self, anyhow::Error> {
        let nats_url =
            std::env::var("NATS_URL").unwrap_or_else(|_| "nats://127.0.0.1:4222".to_string());
        let stream_name =
            std::env::var("NETWORK_NATS_STREAM").unwrap_or_else(|_| "TELCORE_NETWORK".to_string());
        let durable_name =
            std::env::var("NETWORK_NATS_DURABLE").unwrap_or_else(|_| "network_worker".to_string());

        Ok(Self {
            nats_url,
            stream_name,
            durable_name,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RadiusSyncEvent {
    pub subscription_id: Uuid,
    pub password_plaintext: Option<String>,
    pub reason: String,
}

/// Processes a network provisioning event within a tracing span correlated to its `trace_id`.
pub fn process_event_with_trace<T>(envelope: &EventEnvelope<T>) -> TraceId {
    let span = tracing::info_span!(
        "network_worker_event",
        trace_id = %envelope.trace_id,
        event_id = %envelope.event_id,
        event_type = %envelope.event_type,
        idempotency_key = %envelope.idempotency_key,
    );
    let _guard = span.enter();
    metrics::counter!(
        "telcore_network_worker_events_total",
        "event_type" => envelope.event_type.clone()
    )
    .increment(1);
    tracing::info!("network-worker correlated event");
    envelope.trace_id.clone()
}

/// Consumes a `RadiusSyncEvent` (triggered by package change, static IP allocation, suspension, or
/// termination) and synchronizes the subscription's AAA state into the isolated FreeRADIUS DB.
pub async fn handle_radius_sync_event(
    erp_pool: &PgPool,
    radius_write_pool: &PgPool,
    envelope: &EventEnvelope<RadiusSyncEvent>,
) -> Result<RadiusSyncPlan, anyhow::Error> {
    let _trace = process_event_with_trace(envelope);
    let plan = sync_subscription_to_radius(
        erp_pool,
        radius_write_pool,
        envelope.payload.subscription_id,
        envelope.payload.password_plaintext.as_deref(),
    )
    .await?;
    metrics::counter!(
        "telcore_network_worker_radius_sync_total",
        "reason" => envelope.payload.reason.clone()
    )
    .increment(1);
    Ok(plan)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::postgres::PgPoolOptions;
    use telcore_core::{AccessMethod, IdempotencyKey};
    use telcore_db::radius::{
        run_radius_migrations, upsert_subscription_radius_account,
        verify_pppoe_auth_against_radius_db, UpsertRadiusAccountInput,
    };

    #[test]
    fn network_worker_correlates_event_trace_id() {
        let trace_id = TraceId::parse("trace-network-coa-001").expect("trace");
        let idem = IdempotencyKey::parse("coa-idem-001").expect("idem");
        let env = EventEnvelope::new("network.coa.disconnect", trace_id.clone(), idem, "ok");

        let correlated = process_event_with_trace(&env);
        assert_eq!(correlated, trace_id);
    }

    #[sqlx::test(migrations = "../../crates/db/migrations")]
    async fn network_worker_syncs_radius_event_to_isolated_database(erp_pool: PgPool) {
        let base_url = std::env::var("DATABASE_URL")
            .unwrap_or_else(|_| "postgres://telcore:telcore@127.0.0.1:5432/telcore".to_string());
        let (prefix, _) = base_url.rsplit_once('/').expect("DATABASE_URL");
        let admin_pool = PgPoolOptions::new()
            .max_connections(2)
            .connect(&format!("{prefix}/postgres"))
            .await
            .expect("admin");
        let radius_db = format!("nw_rad_{}", Uuid::new_v4().simple());
        sqlx::query(&format!("CREATE DATABASE {radius_db}"))
            .execute(&admin_pool)
            .await
            .expect("create radius db");

        let radius_pool = PgPoolOptions::new()
            .max_connections(5)
            .connect(&format!("{prefix}/{radius_db}"))
            .await
            .expect("connect radius db");
        run_radius_migrations(&radius_pool)
            .await
            .expect("radius migrations");

        // Seed ERP subscription
        let branch_id: Uuid = sqlx::query_scalar!(
            "INSERT INTO branches (code, name) VALUES ('NW-JKT', 'Jakarta') RETURNING id"
        )
        .fetch_one(&erp_pool)
        .await
        .expect("branch");
        let pkg_id: Uuid = sqlx::query_scalar!(
            "INSERT INTO service_packages (code, name, download_mbps, upload_mbps, currency, otc_amount, mrc_amount, sla_tier, radius_profile)
             VALUES ('NW-100', 'Fiber 100', 100, 100, 'IDR', 100000, 350000, 'gold', 'prof-100m') RETURNING id"
        )
        .fetch_one(&erp_pool)
        .await
        .expect("pkg");
        let cust_id: Uuid = sqlx::query_scalar!(
            "INSERT INTO customers (customer_code, customer_type, full_name, phone, billing_address)
             VALUES ('NW-C1', 'residential', 'Worker Test', '08120000001', 'Jakarta') RETURNING id"
        )
        .fetch_one(&erp_pool)
        .await
        .expect("cust");
        let loc_id: Uuid = sqlx::query_scalar!(
            "INSERT INTO customer_service_locations (customer_id, branch_id, site_label, installation_address)
             VALUES ($1, $2, 'Home', 'Jakarta') RETURNING id",
            cust_id,
            branch_id
        )
        .fetch_one(&erp_pool)
        .await
        .expect("loc");
        let sub_id: Uuid = sqlx::query_scalar!(
            "INSERT INTO subscriptions (subscription_code, customer_id, service_location_id, package_id, status)
             VALUES ('NW-S1', $1, $2, $3, 'active') RETURNING id",
            cust_id,
            loc_id,
            pkg_id
        )
        .fetch_one(&erp_pool)
        .await
        .expect("sub");

        upsert_subscription_radius_account(
            &erp_pool,
            UpsertRadiusAccountInput {
                subscription_id: sub_id,
                username: "worker.sync@telcore.id".into(),
                access_method: AccessMethod::Pppoe,
                password_secret_id: None,
                isolation_group: None,
            },
        )
        .await
        .expect("radius account");

        let env = EventEnvelope::new(
            "network.radius.sync",
            TraceId::parse("trace-radius-sync-001").expect("trace"),
            IdempotencyKey::parse("radius-sync-001").expect("idem"),
            RadiusSyncEvent {
                subscription_id: sub_id,
                password_plaintext: Some("WorkerPpp0e!".into()),
                reason: "package_activated".into(),
            },
        );

        let plan = handle_radius_sync_event(&erp_pool, &radius_pool, &env)
            .await
            .expect("sync event");
        assert_eq!(plan.username, "worker.sync@telcore.id");

        let auth = verify_pppoe_auth_against_radius_db(
            &radius_pool,
            "worker.sync@telcore.id",
            "WorkerPpp0e!",
        )
        .await
        .expect("auth");
        assert!(auth.accepted);
        assert_eq!(auth.groups, vec!["prof-100m".to_string()]);

        radius_pool.close().await;
        let _ = sqlx::query(&format!("DROP DATABASE IF EXISTS {radius_db} WITH (FORCE)"))
            .execute(&admin_pool)
            .await;
        admin_pool.close().await;
    }
}
