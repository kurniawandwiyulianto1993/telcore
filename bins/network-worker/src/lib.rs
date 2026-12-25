pub mod coa_client;

use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use telcore_core::{
    NasStrategy, ProvisioningEventType, RadiusPacketCode, RadiusSyncPlan, Rfc5176Request, TraceId,
};
use telcore_db::{
    oss::provisioning::{
        enqueue_provisioning_job, mark_provisioning_job_failure, mark_provisioning_job_succeeded,
        EnqueueProvisioningJobInput, NetworkProvisioningJob,
    },
    oss::radius::sync_subscription_to_radius,
};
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServiceProvisioningEvent {
    pub subscription_id: Uuid,
    pub event_type: ProvisioningEventType,
    pub username: String,
    pub nas_ip: String,
    pub coa_port: Option<i32>,
    pub strategy: Option<NasStrategy>,
    pub acct_session_id: Option<String>,
    pub framed_ip: Option<String>,
    pub filter_id: Option<String>,
    pub mikrotik_rate_limit: Option<String>,
    pub max_attempts: Option<i32>,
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

/// Consumes a `RadiusSyncEvent` and synchronizes the subscription's AAA state into the isolated
/// FreeRADIUS database.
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

/// Idempotently enqueues a NATS JetStream service lifecycle event (`service.activated`,
/// `service.suspended`, `service.resumed`, `service.plan_changed`, `service.terminated`) into the
/// persistent `network_provisioning_jobs` queue.
pub async fn enqueue_service_event(
    erp_pool: &PgPool,
    envelope: &EventEnvelope<ServiceProvisioningEvent>,
) -> Result<NetworkProvisioningJob, anyhow::Error> {
    let _trace = process_event_with_trace(envelope);
    let p = &envelope.payload;
    let payload_json = serde_json::json!({
        "acct_session_id": p.acct_session_id,
        "framed_ip": p.framed_ip,
        "filter_id": p.filter_id,
        "mikrotik_rate_limit": p.mikrotik_rate_limit,
    });
    let job = enqueue_provisioning_job(
        erp_pool,
        EnqueueProvisioningJobInput {
            idempotency_key: envelope.idempotency_key.as_str().to_string(),
            trace_id: envelope.trace_id.as_str().to_string(),
            subscription_id: p.subscription_id,
            event_type: p.event_type,
            username: p.username.clone(),
            nas_ip: p.nas_ip.clone(),
            coa_port: p.coa_port,
            strategy: p.strategy,
            payload: payload_json,
            max_attempts: p.max_attempts,
        },
    )
    .await?;
    Ok(job)
}

/// Executes a claimed `NetworkProvisioningJob` by sending an RFC 5176 CoA-Request or
/// Disconnect-Request UDP packet to the target BRAS/NAS, recording the NAS response and updating
/// status (`succeeded`, `retrying`, or `failed`).
pub async fn execute_provisioning_job(
    erp_pool: &PgPool,
    job: &NetworkProvisioningJob,
    shared_secret: &[u8],
    timeout_ms: u64,
    base_backoff_secs: u64,
    max_backoff_secs: u64,
) -> Result<NetworkProvisioningJob, anyhow::Error> {
    let ip: IpAddr = job.nas_ip.parse()?;
    let port = u16::try_from(job.coa_port)?;
    let target = SocketAddr::new(ip, port);

    let code = match job.packet_type.as_str() {
        "coa_request" => RadiusPacketCode::CoaRequest,
        _ => RadiusPacketCode::DisconnectRequest,
    };

    let framed_ip = job
        .payload
        .get("framed_ip")
        .and_then(|v| v.as_str())
        .and_then(|s| s.parse::<Ipv4Addr>().ok());
    let acct_session_id = job
        .payload
        .get("acct_session_id")
        .and_then(|v| v.as_str())
        .map(ToString::to_string);
    let filter_id = job
        .payload
        .get("filter_id")
        .and_then(|v| v.as_str())
        .map(ToString::to_string);
    let mikrotik_rate_limit = job
        .payload
        .get("mikrotik_rate_limit")
        .and_then(|v| v.as_str())
        .map(ToString::to_string);

    let identifier = (job.attempts as u8).wrapping_add(1);
    let req = Rfc5176Request {
        code,
        identifier,
        username: job.username.clone(),
        acct_session_id,
        framed_ip,
        filter_id,
        mikrotik_rate_limit,
    };

    match coa_client::send_rfc5176_udp(target, &req, shared_secret, timeout_ms).await {
        Ok(resp) if resp.code.is_ack() => {
            let msg = resp.reply_message.as_deref();
            let updated =
                mark_provisioning_job_succeeded(erp_pool, job.id, resp.code.as_str(), msg).await?;
            Ok(updated)
        }
        Ok(resp) => {
            let msg = resp
                .reply_message
                .clone()
                .or_else(|| resp.error_cause.map(|c| format!("Error-Cause={c}")));
            let err_str = format!("NAS rejected request with {}", resp.code.as_str());
            let updated = mark_provisioning_job_failure(
                erp_pool,
                job.id,
                Some(resp.code.as_str()),
                msg.as_deref(),
                &err_str,
                base_backoff_secs,
                max_backoff_secs,
            )
            .await?;
            Ok(updated)
        }
        Err(err) => {
            let err_str = err.to_string();
            let updated = mark_provisioning_job_failure(
                erp_pool,
                job.id,
                None,
                None,
                &err_str,
                base_backoff_secs,
                max_backoff_secs,
            )
            .await?;
            Ok(updated)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use telcore_core::IdempotencyKey;

    #[test]
    fn network_worker_correlates_event_trace_id() {
        let trace_id = TraceId::parse("trace-network-coa-001").expect("trace");
        let idem = IdempotencyKey::parse("coa-idem-001").expect("idem");
        let env = EventEnvelope::new("network.coa.disconnect", trace_id.clone(), idem, "ok");

        let correlated = process_event_with_trace(&env);
        assert_eq!(correlated, trace_id);
    }
}
