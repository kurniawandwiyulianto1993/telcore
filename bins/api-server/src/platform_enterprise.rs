use axum::{
    extract::{Extension, Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use rust_decimal::Decimal;
use serde::Deserialize;
use serde::Serialize;
use serde_json::json;
use telcore_core::{ApprovalRuleStep, AuthContext, TraceId};
use telcore_db::{
    audit::{AuditRepo, NewAuditLog},
    platform_enterprise::{
        allocate_entity_invoice_number, assign_branch_to_entity, create_approval_workflow,
        create_legal_entity, create_public_api_key, create_webhook_subscription,
        decide_approval_request, enqueue_webhook_event, entity_tax_report_summary,
        list_approval_workflows, list_legal_entities, list_webhook_deliveries,
        list_webhook_subscriptions, record_webhook_delivery_attempt, revoke_public_api_key,
        submit_approval_request, verify_public_api_key, CreateApprovalWorkflowInput,
        CreateLegalEntityInput, CreatePublicApiKeyInput, CreateWebhookSubscriptionInput,
        DecideApprovalInput, SubmitApprovalRequestInput,
    },
};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{error_response, map_db_error, require_db, AppState};

#[derive(Debug, Deserialize, ToSchema)]
pub(crate) struct CreateLegalEntityRequest {
    pub code: String,
    pub name: String,
    pub entity_kind: String,
    pub parent_entity_id: Option<Uuid>,
    pub npwp: String,
    pub tax_address: String,
    pub invoice_prefix: String,
}

#[derive(Debug, Deserialize)]
pub(crate) struct AssignBranchRequest {
    pub branch_id: Uuid,
}

#[derive(Debug, Deserialize)]
pub(crate) struct AllocateInvoiceNumberRequest {
    pub period_ym: String,
}

#[derive(utoipa::ToSchema, Debug, Deserialize)]
pub(crate) struct CreateApprovalWorkflowRequest {
    pub legal_entity_id: Option<Uuid>,
    pub name: String,
    pub resource_type: String,
    #[schema(value_type = Vec<Object>)]
    pub steps: Vec<ApprovalRuleStep>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct SubmitApprovalRequestPayload {
    pub legal_entity_id: Option<Uuid>,
    pub workflow_id: Uuid,
    pub resource_id: Uuid,
    pub metric_value: Decimal,
}

#[derive(Debug, Deserialize)]
pub(crate) struct DecideApprovalPayload {
    pub approve: bool,
    pub actor_role: String,
    pub notes: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub(crate) struct CreatePublicApiKeyPayload {
    pub legal_entity_id: Uuid,
    pub name: String,
    #[serde(default)]
    pub scopes: Vec<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub(crate) struct CreateWebhookSubscriptionPayload {
    pub legal_entity_id: Uuid,
    pub name: String,
    pub target_url: String,
    pub event_types: Vec<String>,
    pub signing_secret: String,
    pub max_attempts: Option<i32>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub(crate) struct DispatchWebhookEventPayload {
    pub legal_entity_id: Uuid,
    pub event_type: String,
    pub payload: serde_json::Value,
}

#[derive(Debug, Deserialize, ToSchema)]
pub(crate) struct RecordWebhookAttemptPayload {
    pub http_status: Option<i32>,
    pub error_message: Option<String>,
}

#[utoipa::path(
    get,
    path = "/api/v1/platform/entities",
    tag = "Platform Enterprise",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "List legal entities", body = serde_json::Value)
    )
)]
pub(crate) async fn list_legal_entities_handler(State(state): State<AppState>) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match list_legal_entities(pool).await {
        Ok(items) => (StatusCode::OK, Json(items)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/platform/entities",
    tag = "Platform Enterprise",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "Create legal entity", body = serde_json::Value)
    )
)]
pub(crate) async fn create_legal_entity_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Json(payload): Json<CreateLegalEntityRequest>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match create_legal_entity(
        pool,
        CreateLegalEntityInput {
            code: payload.code,
            name: payload.name,
            entity_kind: payload.entity_kind,
            parent_entity_id: payload.parent_entity_id,
            npwp: payload.npwp,
            tax_address: payload.tax_address,
            invoice_prefix: payload.invoice_prefix,
        },
    )
    .await
    {
        Ok(record) => {
            let _ = AuditRepo::append(
                pool,
                NewAuditLog {
                    actor_id: Some(auth.user_id),
                    actor_username: Some(auth.username),
                    branch_id: None,
                    action: "platform.legal_entity_created".into(),
                    resource_type: "legal_entity".into(),
                    resource_id: record.id.to_string(),
                    ip_address: None,
                    request_id: trace_id.as_str().to_string(),
                    before_payload: None,
                    after_payload: Some(json!({
                        "code": record.code,
                        "npwp": record.npwp,
                        "invoice_prefix": record.invoice_prefix,
                    })),
                },
            )
            .await;
            (StatusCode::CREATED, Json(record)).into_response()
        }
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/platform/entities/{id}/branches",
    tag = "Platform Enterprise",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "id")),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Assign branch to entity", body = serde_json::Value)
    )
)]
pub(crate) async fn assign_branch_to_entity_handler(
    State(state): State<AppState>,
    Path(entity_id): Path<Uuid>,
    Json(payload): Json<AssignBranchRequest>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match assign_branch_to_entity(pool, entity_id, payload.branch_id).await {
        Ok(()) => (
            StatusCode::OK,
            Json(json!({ "legal_entity_id": entity_id, "branch_id": payload.branch_id })),
        )
            .into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/platform/entities/{id}/invoice-number",
    tag = "Platform Enterprise",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "id")),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Allocate entity invoice number", body = serde_json::Value)
    )
)]
pub(crate) async fn allocate_entity_invoice_number_handler(
    State(state): State<AppState>,
    Path(entity_id): Path<Uuid>,
    Json(payload): Json<AllocateInvoiceNumberRequest>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match allocate_entity_invoice_number(pool, entity_id, &payload.period_ym).await {
        Ok(invoice_number) => (
            StatusCode::CREATED,
            Json(json!({ "legal_entity_id": entity_id, "invoice_number": invoice_number })),
        )
            .into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/platform/entities/{id}/tax-report",
    tag = "Platform Enterprise",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "id")),
    responses(
        (status = 200, description = "Entity tax report", body = serde_json::Value)
    )
)]
pub(crate) async fn entity_tax_report_handler(
    State(state): State<AppState>,
    Path(entity_id): Path<Uuid>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match entity_tax_report_summary(pool, entity_id).await {
        Ok(summary) => (StatusCode::OK, Json(summary)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/platform/approval-workflows",
    tag = "Platform Enterprise",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "List approval workflows", body = serde_json::Value)
    )
)]
pub(crate) async fn list_approval_workflows_handler(State(state): State<AppState>) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match list_approval_workflows(pool).await {
        Ok(items) => (StatusCode::OK, Json(items)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/platform/approval-workflows",
    tag = "Platform Enterprise",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "Create approval workflow", body = serde_json::Value)
    )
)]
pub(crate) async fn create_approval_workflow_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Json(payload): Json<CreateApprovalWorkflowRequest>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match create_approval_workflow(
        pool,
        CreateApprovalWorkflowInput {
            legal_entity_id: payload.legal_entity_id,
            name: payload.name,
            resource_type: payload.resource_type,
            steps: payload.steps,
        },
    )
    .await
    {
        Ok(record) => {
            let _ = AuditRepo::append(
                pool,
                NewAuditLog {
                    actor_id: Some(auth.user_id),
                    actor_username: Some(auth.username),
                    branch_id: None,
                    action: "platform.approval_workflow_created".into(),
                    resource_type: "approval_workflow".into(),
                    resource_id: record.id.to_string(),
                    ip_address: None,
                    request_id: trace_id.as_str().to_string(),
                    before_payload: None,
                    after_payload: Some(json!({
                        "name": record.name,
                        "resource_type": record.resource_type,
                        "step_count": record.steps.len(),
                    })),
                },
            )
            .await;
            (StatusCode::CREATED, Json(record)).into_response()
        }
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/platform/approval-requests",
    tag = "Platform Enterprise",
    security(("BearerAuth" = [])),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Submit approval request", body = serde_json::Value)
    )
)]
pub(crate) async fn submit_approval_request_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Json(payload): Json<SubmitApprovalRequestPayload>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match submit_approval_request(
        pool,
        SubmitApprovalRequestInput {
            legal_entity_id: payload.legal_entity_id,
            workflow_id: payload.workflow_id,
            resource_id: payload.resource_id,
            metric_value: payload.metric_value,
            requested_by: Some(auth.user_id),
        },
    )
    .await
    {
        Ok(record) => (StatusCode::CREATED, Json(record)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/platform/approval-requests/{id}/decide",
    tag = "Platform Enterprise",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "id")),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Decide approval request", body = serde_json::Value)
    )
)]
pub(crate) async fn decide_approval_request_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Path(request_id): Path<Uuid>,
    Json(payload): Json<DecideApprovalPayload>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match decide_approval_request(
        pool,
        request_id,
        DecideApprovalInput {
            approve: payload.approve,
            actor_id: Some(auth.user_id),
            actor_role: payload.actor_role,
            notes: payload.notes,
        },
    )
    .await
    {
        Ok(record) => (StatusCode::OK, Json(record)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/platform/api-keys",
    tag = "Platform Enterprise",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "Create public API key", body = serde_json::Value)
    )
)]
pub(crate) async fn create_public_api_key_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Json(payload): Json<CreatePublicApiKeyPayload>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match create_public_api_key(
        pool,
        CreatePublicApiKeyInput {
            legal_entity_id: payload.legal_entity_id,
            name: payload.name,
            scopes: payload.scopes,
            created_by: Some(auth.user_id),
        },
    )
    .await
    {
        Ok(record) => {
            let _ = AuditRepo::append(
                pool,
                NewAuditLog {
                    actor_id: Some(auth.user_id),
                    actor_username: Some(auth.username),
                    branch_id: None,
                    action: "platform.api_key_created".into(),
                    resource_type: "public_api_key".into(),
                    resource_id: record.id.to_string(),
                    ip_address: None,
                    request_id: trace_id.as_str().to_string(),
                    before_payload: None,
                    after_payload: Some(json!({
                        "legal_entity_id": record.legal_entity_id,
                        "key_prefix": record.key_prefix,
                    })),
                },
            )
            .await;
            (StatusCode::CREATED, Json(record)).into_response()
        }
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/platform/api-keys/{id}/revoke",
    tag = "Platform Enterprise",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "API key UUID")),
    responses(
        (status = 200, description = "Revoke public API key", body = serde_json::Value)
    )
)]
pub(crate) async fn revoke_public_api_key_handler(
    State(state): State<AppState>,
    Path(key_id): Path<Uuid>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match revoke_public_api_key(pool, key_id).await {
        Ok(()) => (
            StatusCode::OK,
            Json(json!({ "id": key_id, "revoked": true })),
        )
            .into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/platform/webhooks",
    tag = "Platform Enterprise",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "List webhook subscriptions", body = serde_json::Value)
    )
)]
pub(crate) async fn list_webhook_subscriptions_handler(State(state): State<AppState>) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match list_webhook_subscriptions(pool).await {
        Ok(items) => (StatusCode::OK, Json(items)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/platform/webhooks",
    tag = "Platform Enterprise",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "Create webhook subscription", body = serde_json::Value)
    )
)]
pub(crate) async fn create_webhook_subscription_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Json(payload): Json<CreateWebhookSubscriptionPayload>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match create_webhook_subscription(
        pool,
        &state.master_key,
        CreateWebhookSubscriptionInput {
            legal_entity_id: payload.legal_entity_id,
            name: payload.name,
            target_url: payload.target_url,
            event_types: payload.event_types,
            signing_secret: payload.signing_secret,
            max_attempts: payload.max_attempts,
            created_by: Some(auth.user_id),
        },
    )
    .await
    {
        Ok(record) => (StatusCode::CREATED, Json(record)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/platform/webhooks/dispatch-event",
    tag = "Platform Enterprise",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "Dispatch webhook event", body = serde_json::Value)
    )
)]
pub(crate) async fn dispatch_webhook_event_handler(
    State(state): State<AppState>,
    Json(payload): Json<DispatchWebhookEventPayload>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match enqueue_webhook_event(
        pool,
        &state.master_key,
        payload.legal_entity_id,
        &payload.event_type,
        payload.payload,
    )
    .await
    {
        Ok(deliveries) => (StatusCode::CREATED, Json(deliveries)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/platform/webhooks/{id}/deliveries",
    tag = "Platform Enterprise",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "id")),
    responses(
        (status = 200, description = "List webhook deliveries", body = serde_json::Value)
    )
)]
pub(crate) async fn list_webhook_deliveries_handler(
    State(state): State<AppState>,
    Path(subscription_id): Path<Uuid>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match list_webhook_deliveries(pool, subscription_id).await {
        Ok(deliveries) => (StatusCode::OK, Json(deliveries)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/platform/webhooks/deliveries/{id}/attempt",
    tag = "Platform Enterprise",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "id")),
    responses(
        (status = 200, description = "Record webhook delivery attempt", body = serde_json::Value)
    )
)]
pub(crate) async fn record_webhook_delivery_attempt_handler(
    State(state): State<AppState>,
    Path(delivery_id): Path<Uuid>,
    Json(payload): Json<RecordWebhookAttemptPayload>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match record_webhook_delivery_attempt(
        pool,
        delivery_id,
        payload.http_status,
        payload.error_message.as_deref(),
    )
    .await
    {
        Ok(record) => (StatusCode::OK, Json(record)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct PublicApiStatusResponse {
    pub status: String,
    pub api_key_id: Uuid,
    pub legal_entity_id: Uuid,
    pub entity_code: String,
    pub name: String,
    pub scopes: Vec<String>,
}

#[utoipa::path(
    get,
    path = "/api/public/v1/openapi.json",
    tag = "Public API",
    responses(
        (status = 200, description = "OpenAPI 3.1 JSON specification", body = serde_json::Value)
    )
)]
pub(crate) async fn public_openapi_handler() -> Response {
    (StatusCode::OK, Json(crate::openapi::openapi_spec())).into_response()
}

#[utoipa::path(
    get,
    path = "/api/public/v1/status",
    tag = "Public API",
    security(("ApiKeyAuth" = [])),
    responses(
        (status = 200, description = "Validated API key and legal entity context", body = PublicApiStatusResponse),
        (status = 401, description = "Missing, invalid, or revoked X-API-Key", body = crate::ErrorBody)
    )
)]
pub(crate) async fn public_api_status_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let Some(raw_key) = headers
        .get("x-api-key")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return error_response(StatusCode::UNAUTHORIZED, "missing X-API-Key header");
    };

    match verify_public_api_key(pool, raw_key).await {
        Ok(Some(verified)) => (
            StatusCode::OK,
            Json(PublicApiStatusResponse {
                status: "ok".to_string(),
                api_key_id: verified.id,
                legal_entity_id: verified.legal_entity_id,
                entity_code: verified.entity_code,
                name: verified.name,
                scopes: verified.scopes,
            }),
        )
            .into_response(),
        Ok(None) => error_response(StatusCode::UNAUTHORIZED, "invalid or revoked X-API-Key"),
        Err(err) => map_db_error(err),
    }
}

pub(crate) fn public_router() -> axum::Router<AppState> {
    use axum::routing::get;
    axum::Router::new()
        .route("/api/public/v1/openapi.json", get(public_openapi_handler))
        .route("/api/public/v1/status", get(public_api_status_handler))
}

pub(crate) fn protected_router(state: &AppState) -> axum::Router<AppState> {
    use crate::rbac::require_permission;
    use axum::routing::{get, post};
    axum::Router::new()
        .route(
            "/api/v1/platform/entities",
            require_permission(get(list_legal_entities_handler), state, "platform:read").merge(
                require_permission(post(create_legal_entity_handler), state, "platform:write"),
            ),
        )
        .route(
            "/api/v1/platform/entities/{id}/branches",
            require_permission(
                post(assign_branch_to_entity_handler),
                state,
                "platform:write",
            ),
        )
        .route(
            "/api/v1/platform/entities/{id}/invoice-number",
            require_permission(
                post(allocate_entity_invoice_number_handler),
                state,
                "platform:write",
            ),
        )
        .route(
            "/api/v1/platform/entities/{id}/tax-report",
            require_permission(get(entity_tax_report_handler), state, "platform:read"),
        )
        .route(
            "/api/v1/platform/approval-workflows",
            require_permission(get(list_approval_workflows_handler), state, "platform:read").merge(
                require_permission(
                    post(create_approval_workflow_handler),
                    state,
                    "platform:write",
                ),
            ),
        )
        .route(
            "/api/v1/platform/approval-requests",
            require_permission(
                post(submit_approval_request_handler),
                state,
                "platform:write",
            ),
        )
        .route(
            "/api/v1/platform/approval-requests/{id}/decide",
            require_permission(
                post(decide_approval_request_handler),
                state,
                "platform:write",
            ),
        )
        .route(
            "/api/v1/platform/api-keys",
            require_permission(post(create_public_api_key_handler), state, "platform:write"),
        )
        .route(
            "/api/v1/platform/api-keys/{id}/revoke",
            require_permission(post(revoke_public_api_key_handler), state, "platform:write"),
        )
        .route(
            "/api/v1/platform/webhooks",
            require_permission(
                get(list_webhook_subscriptions_handler),
                state,
                "platform:read",
            )
            .merge(require_permission(
                post(create_webhook_subscription_handler),
                state,
                "platform:write",
            )),
        )
        .route(
            "/api/v1/platform/webhooks/dispatch-event",
            require_permission(
                post(dispatch_webhook_event_handler),
                state,
                "platform:write",
            ),
        )
        .route(
            "/api/v1/platform/webhooks/{id}/deliveries",
            require_permission(get(list_webhook_deliveries_handler), state, "platform:read"),
        )
        .route(
            "/api/v1/platform/webhooks/deliveries/{id}/attempt",
            require_permission(
                post(record_webhook_delivery_attempt_handler),
                state,
                "platform:write",
            ),
        )
}
