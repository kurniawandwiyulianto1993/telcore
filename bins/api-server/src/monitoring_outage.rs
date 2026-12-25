use axum::{
    extract::{Extension, Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use chrono::Utc;
use serde::Deserialize;
use serde_json::json;
use telcore_core::{
    parse_prometheus_alertmanager_webhook, parse_zabbix_webhook, AlertTargetKind, AuthContext,
    TraceId,
};
use telcore_db::{
    audit::{AuditRepo, NewAuditLog},
    monitoring_outage::{
        analyze_topology_impact, close_parent_incident_and_cascade, ingest_monitoring_alert,
        link_child_tickets_to_parent, list_monitoring_alerts,
    },
};
use uuid::Uuid;

use crate::{error_response, map_db_error, require_db, AppState};

#[derive(Debug, Deserialize)]
pub(crate) struct ListAlertsQuery {
    pub status: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct TopologyImpactQuery {
    pub target_kind: String,
    pub olt_code: Option<String>,
    pub pon_slot: Option<i16>,
    pub pon_port: Option<i16>,
    pub odp_code: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct LinkChildrenRequest {
    pub child_ticket_ids: Vec<Uuid>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct CloseParentIncidentRequest {
    pub resolution_note: String,
}

#[utoipa::path(
    post,
    path = "/api/v1/webhooks/monitoring/zabbix",
    tag = "Monitoring & Outage",
    responses(
        (status = 200, description = "Zabbix webhook", body = serde_json::Value)
    )
)]
pub(crate) async fn zabbix_webhook_handler(
    State(state): State<AppState>,
    Extension(trace_id): Extension<TraceId>,
    Json(payload): Json<serde_json::Value>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    let now = Utc::now();
    let alert = match parse_zabbix_webhook(&payload, now) {
        Ok(a) => a,
        Err(err) => return error_response(StatusCode::BAD_REQUEST, err.to_string()),
    };

    match ingest_monitoring_alert(pool, &alert, payload, trace_id.as_str(), now).await {
        Ok(res) => (StatusCode::ACCEPTED, Json(res)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/webhooks/monitoring/prometheus",
    tag = "Monitoring & Outage",
    responses(
        (status = 200, description = "Prometheus webhook", body = serde_json::Value)
    )
)]
pub(crate) async fn prometheus_webhook_handler(
    State(state): State<AppState>,
    Extension(trace_id): Extension<TraceId>,
    Json(payload): Json<serde_json::Value>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    let now = Utc::now();
    let alerts = match parse_prometheus_alertmanager_webhook(&payload, now) {
        Ok(a) => a,
        Err(err) => return error_response(StatusCode::BAD_REQUEST, err.to_string()),
    };

    let mut results = Vec::with_capacity(alerts.len());
    for alert in alerts {
        match ingest_monitoring_alert(pool, &alert, payload.clone(), trace_id.as_str(), now).await {
            Ok(res) => results.push(res),
            Err(err) => return map_db_error(err),
        }
    }

    (StatusCode::ACCEPTED, Json(json!({ "ingested": results }))).into_response()
}

#[utoipa::path(
    get,
    path = "/api/v1/monitoring/alerts",
    tag = "Monitoring & Outage",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "List monitoring alerts", body = serde_json::Value)
    )
)]
pub(crate) async fn list_monitoring_alerts_handler(
    State(state): State<AppState>,
    Query(params): Query<ListAlertsQuery>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    match list_monitoring_alerts(pool, params.status.as_deref()).await {
        Ok(alerts) => (StatusCode::OK, Json(alerts)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/monitoring/impact",
    tag = "Monitoring & Outage",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "Get topology impact", body = serde_json::Value)
    )
)]
pub(crate) async fn get_topology_impact_handler(
    State(state): State<AppState>,
    Query(params): Query<TopologyImpactQuery>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    let target_kind = match AlertTargetKind::parse(&params.target_kind) {
        Ok(k) => k,
        Err(err) => return error_response(StatusCode::BAD_REQUEST, err.to_string()),
    };

    match analyze_topology_impact(
        pool,
        target_kind,
        params.olt_code.as_deref(),
        params.pon_slot,
        params.pon_port,
        params.odp_code.as_deref(),
    )
    .await
    {
        Ok(report) => (StatusCode::OK, Json(report)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/ticketing/tickets/{id}/children",
    tag = "Monitoring & Outage",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "id")),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Link child tickets", body = serde_json::Value)
    )
)]
pub(crate) async fn link_child_tickets_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Path(parent_ticket_id): Path<Uuid>,
    Json(payload): Json<LinkChildrenRequest>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    match link_child_tickets_to_parent(pool, parent_ticket_id, &payload.child_ticket_ids).await {
        Ok(linked_count) => {
            let _ = AuditRepo::append(
                pool,
                NewAuditLog {
                    actor_id: Some(auth.user_id),
                    actor_username: Some(auth.username.clone()),
                    branch_id: None,
                    action: "ticketing.mass_outage_children_linked".to_string(),
                    resource_type: "ticket".to_string(),
                    resource_id: parent_ticket_id.to_string(),
                    ip_address: None,
                    request_id: trace_id.as_str().to_string(),
                    before_payload: None,
                    after_payload: Some(json!({
                        "child_ticket_ids": payload.child_ticket_ids,
                        "linked_count": linked_count,
                    })),
                },
            )
            .await;
            (
                StatusCode::OK,
                Json(json!({
                    "parent_ticket_id": parent_ticket_id,
                    "linked_count": linked_count,
                })),
            )
                .into_response()
        }
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/ticketing/tickets/{id}/close-parent",
    tag = "Monitoring & Outage",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "id")),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Close parent incident", body = serde_json::Value)
    )
)]
pub(crate) async fn close_parent_incident_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Path(parent_ticket_id): Path<Uuid>,
    Json(payload): Json<CloseParentIncidentRequest>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    match close_parent_incident_and_cascade(
        pool,
        parent_ticket_id,
        &payload.resolution_note,
        Some(auth.user_id),
        trace_id.as_str(),
        Utc::now(),
    )
    .await
    {
        Ok(result) => {
            let _ = AuditRepo::append(
                pool,
                NewAuditLog {
                    actor_id: Some(auth.user_id),
                    actor_username: Some(auth.username.clone()),
                    branch_id: None,
                    action: "ticketing.mass_outage_parent_closed".to_string(),
                    resource_type: "ticket".to_string(),
                    resource_id: parent_ticket_id.to_string(),
                    ip_address: None,
                    request_id: trace_id.as_str().to_string(),
                    before_payload: None,
                    after_payload: Some(json!({
                        "cascaded_child_ticket_ids": result.cascaded_child_ticket_ids,
                        "notifications_queued": result.notifications_queued,
                        "outbox_event_id": result.outbox_event_id,
                    })),
                },
            )
            .await;
            (StatusCode::OK, Json(result)).into_response()
        }
        Err(err) => map_db_error(err),
    }
}

pub(crate) fn public_router() -> axum::Router<AppState> {
    use axum::routing::post;
    axum::Router::new()
        .route(
            "/api/v1/webhooks/monitoring/zabbix",
            post(zabbix_webhook_handler),
        )
        .route(
            "/api/v1/webhooks/monitoring/prometheus",
            post(prometheus_webhook_handler),
        )
}

pub(crate) fn protected_router(state: &AppState) -> axum::Router<AppState> {
    use crate::rbac::require_permission;
    use axum::routing::{get, post};
    axum::Router::new()
        .route(
            "/api/v1/monitoring/alerts",
            require_permission(
                get(list_monitoring_alerts_handler),
                state,
                "monitoring:read",
            ),
        )
        .route(
            "/api/v1/monitoring/impact",
            require_permission(get(get_topology_impact_handler), state, "monitoring:read"),
        )
        .route(
            "/api/v1/ticketing/tickets/{id}/children",
            require_permission(post(link_child_tickets_handler), state, "ticketing:write"),
        )
        .route(
            "/api/v1/ticketing/tickets/{id}/close-parent",
            require_permission(
                post(close_parent_incident_handler),
                state,
                "ticketing:write",
            ),
        )
}
