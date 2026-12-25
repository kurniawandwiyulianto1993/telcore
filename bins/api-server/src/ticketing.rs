use axum::{
    extract::{Extension, Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use chrono::{DateTime, NaiveDate, Utc};
use serde::Deserialize;
use telcore_core::{
    AuthContext, CommentVisibility, ImpactLevel, TicketStatus, TicketType, TraceId, UrgencyLevel,
};
use telcore_db::ticketing::{
    add_ticket_attachment, add_ticket_comment, create_ticket, evaluate_and_record_ticket_sla,
    get_ticket, list_sla_policies, list_ticket_attachments, list_ticket_comments, list_tickets,
    transition_ticket, upsert_sla_holiday, upsert_sla_policy, AddTicketAttachmentInput,
    AddTicketCommentInput, CreateTicketInput, TransitionTicketInput, UpsertSlaPolicyInput,
};
use uuid::Uuid;

use crate::{map_db_error, require_db, AppState};

#[derive(Debug, Deserialize)]
pub(crate) struct UpsertHolidayBody {
    pub holiday_date: NaiveDate,
    pub description: String,
}

#[derive(Debug, Deserialize)]
pub(crate) struct TicketsQuery {
    pub ticket_type: Option<String>,
    pub status: Option<String>,
    pub priority: Option<String>,
    pub subscription_id: Option<Uuid>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct CreateTicketBody {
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
}

#[derive(Debug, Deserialize)]
pub(crate) struct TransitionTicketBody {
    pub to_status: TicketStatus,
    pub assigned_to: Option<Uuid>,
    pub pause_reason: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct SlaEvalQuery {
    pub as_of: Option<DateTime<Utc>>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct CommentsQuery {
    pub include_internal: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct AddCommentBody {
    pub visibility: CommentVisibility,
    pub body: String,
}

#[derive(Debug, Deserialize)]
pub(crate) struct AddAttachmentBody {
    pub comment_id: Option<Uuid>,
    pub file_name: String,
    pub content_type: String,
    pub storage_key: String,
    pub size_bytes: i64,
}

#[utoipa::path(
    get,
    path = "/api/v1/ticketing/sla-policies",
    tag = "Ticketing & SLA",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "List sla policies", body = serde_json::Value)
    )
)]
pub(crate) async fn list_sla_policies_handler(State(state): State<AppState>) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match list_sla_policies(pool).await {
        Ok(items) => (StatusCode::OK, Json(items)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/ticketing/sla-policies",
    tag = "Ticketing & SLA",
    security(("BearerAuth" = [])),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Upsert sla policy", body = serde_json::Value)
    )
)]
pub(crate) async fn upsert_sla_policy_handler(
    State(state): State<AppState>,
    Json(body): Json<UpsertSlaPolicyInput>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match upsert_sla_policy(pool, body).await {
        Ok(record) => (StatusCode::CREATED, Json(record)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/ticketing/sla-holidays",
    tag = "Ticketing & SLA",
    security(("BearerAuth" = [])),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Upsert sla holiday", body = serde_json::Value)
    )
)]
pub(crate) async fn upsert_sla_holiday_handler(
    State(state): State<AppState>,
    Json(body): Json<UpsertHolidayBody>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match upsert_sla_holiday(pool, body.holiday_date, &body.description).await {
        Ok(record) => (StatusCode::CREATED, Json(record)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/ticketing/tickets",
    tag = "Ticketing & SLA",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "List tickets", body = Vec<telcore_db::TicketRecord>)
    )
)]
pub(crate) async fn list_tickets_handler(
    State(state): State<AppState>,
    Query(q): Query<TicketsQuery>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match list_tickets(
        pool,
        q.ticket_type.as_deref(),
        q.status.as_deref(),
        q.priority.as_deref(),
        q.subscription_id,
    )
    .await
    {
        Ok(items) => (StatusCode::OK, Json(items)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/ticketing/tickets",
    tag = "Ticketing & SLA",
    security(("BearerAuth" = [])),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Create ticket", body = telcore_db::TicketRecord)
    )
)]
pub(crate) async fn create_ticket_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Json(body): Json<CreateTicketBody>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let input = CreateTicketInput {
        ticket_type: body.ticket_type,
        category: body.category,
        subject: body.subject,
        description: body.description,
        impact: body.impact,
        urgency: body.urgency,
        branch_id: body.branch_id,
        customer_id: body.customer_id,
        subscription_id: body.subscription_id,
        serialized_device_id: body.serialized_device_id,
        sla_policy_code: body.sla_policy_code,
        assigned_to: body.assigned_to,
        created_by: Some(auth.user_id),
    };
    match create_ticket(pool, input).await {
        Ok(record) => (StatusCode::CREATED, Json(record)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/ticketing/tickets/{id}",
    tag = "Ticketing & SLA",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "id")),
    responses(
        (status = 200, description = "Get ticket", body = telcore_db::TicketRecord)
    )
)]
pub(crate) async fn get_ticket_handler(
    State(state): State<AppState>,
    Path(ticket_id): Path<Uuid>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match get_ticket(pool, ticket_id).await {
        Ok(Some(record)) => (StatusCode::OK, Json(record)).into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/ticketing/tickets/{id}/transition",
    tag = "Ticketing & SLA",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "id")),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Transition ticket", body = telcore_db::TicketRecord)
    )
)]
pub(crate) async fn transition_ticket_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Path(ticket_id): Path<Uuid>,
    Json(body): Json<TransitionTicketBody>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let input = TransitionTicketInput {
        to_status: body.to_status,
        assigned_to: body.assigned_to,
        pause_reason: body.pause_reason,
        actor_id: Some(auth.user_id),
    };
    match transition_ticket(pool, ticket_id, input).await {
        Ok(record) => (StatusCode::OK, Json(record)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/ticketing/tickets/{id}/sla",
    tag = "Ticketing & SLA",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "id")),
    responses(
        (status = 200, description = "Evaluate ticket sla", body = telcore_db::TicketSlaEvaluation)
    )
)]
pub(crate) async fn evaluate_ticket_sla_handler(
    State(state): State<AppState>,
    Extension(trace_id): Extension<TraceId>,
    Path(ticket_id): Path<Uuid>,
    Query(q): Query<SlaEvalQuery>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let trace_id = trace_id.as_str().to_string();
    match evaluate_and_record_ticket_sla(pool, ticket_id, q.as_of, &trace_id).await {
        Ok(eval) => (StatusCode::OK, Json(eval)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/ticketing/tickets/{id}/comments",
    tag = "Ticketing & SLA",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "id")),
    responses(
        (status = 200, description = "List ticket comments", body = Vec<telcore_db::TicketCommentRecord>)
    )
)]
pub(crate) async fn list_ticket_comments_handler(
    State(state): State<AppState>,
    Path(ticket_id): Path<Uuid>,
    Query(q): Query<CommentsQuery>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let include_internal = q.include_internal.unwrap_or(true);
    match list_ticket_comments(pool, ticket_id, include_internal).await {
        Ok(items) => (StatusCode::OK, Json(items)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/ticketing/tickets/{id}/comments",
    tag = "Ticketing & SLA",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "id")),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Add ticket comment", body = telcore_db::TicketCommentRecord)
    )
)]
pub(crate) async fn add_ticket_comment_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Path(ticket_id): Path<Uuid>,
    Json(body): Json<AddCommentBody>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let input = AddTicketCommentInput {
        visibility: body.visibility,
        body: body.body,
        author_id: Some(auth.user_id),
        trace_id: trace_id.as_str().to_string(),
    };
    match add_ticket_comment(pool, ticket_id, input).await {
        Ok(record) => (StatusCode::CREATED, Json(record)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/ticketing/tickets/{id}/attachments",
    tag = "Ticketing & SLA",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "id")),
    responses(
        (status = 200, description = "List ticket attachments", body = serde_json::Value)
    )
)]
pub(crate) async fn list_ticket_attachments_handler(
    State(state): State<AppState>,
    Path(ticket_id): Path<Uuid>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match list_ticket_attachments(pool, ticket_id).await {
        Ok(items) => (StatusCode::OK, Json(items)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/ticketing/tickets/{id}/attachments",
    tag = "Ticketing & SLA",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "id")),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Add ticket attachment", body = serde_json::Value)
    )
)]
pub(crate) async fn add_ticket_attachment_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Path(ticket_id): Path<Uuid>,
    Json(body): Json<AddAttachmentBody>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let input = AddTicketAttachmentInput {
        comment_id: body.comment_id,
        file_name: body.file_name,
        content_type: body.content_type,
        storage_key: body.storage_key,
        size_bytes: body.size_bytes,
        uploaded_by: Some(auth.user_id),
    };
    match add_ticket_attachment(pool, ticket_id, input).await {
        Ok(record) => (StatusCode::CREATED, Json(record)).into_response(),
        Err(err) => map_db_error(err),
    }
}

pub(crate) fn router(state: &AppState) -> axum::Router<AppState> {
    use crate::rbac::require_permission;
    use axum::routing::{get, post};
    axum::Router::new()
        .route(
            "/api/v1/ticketing/sla-policies",
            require_permission(get(list_sla_policies_handler), state, "ticketing:read").merge(
                require_permission(post(upsert_sla_policy_handler), state, "ticketing:write"),
            ),
        )
        .route(
            "/api/v1/ticketing/sla-holidays",
            require_permission(post(upsert_sla_holiday_handler), state, "ticketing:write"),
        )
        .route(
            "/api/v1/ticketing/tickets",
            require_permission(get(list_tickets_handler), state, "ticketing:read").merge(
                require_permission(post(create_ticket_handler), state, "ticketing:write"),
            ),
        )
        .route(
            "/api/v1/ticketing/tickets/{id}",
            require_permission(get(get_ticket_handler), state, "ticketing:read"),
        )
        .route(
            "/api/v1/ticketing/tickets/{id}/transition",
            require_permission(post(transition_ticket_handler), state, "ticketing:write"),
        )
        .route(
            "/api/v1/ticketing/tickets/{id}/sla",
            require_permission(get(evaluate_ticket_sla_handler), state, "ticketing:read"),
        )
        .route(
            "/api/v1/ticketing/tickets/{id}/comments",
            require_permission(get(list_ticket_comments_handler), state, "ticketing:read").merge(
                require_permission(post(add_ticket_comment_handler), state, "ticketing:write"),
            ),
        )
        .route(
            "/api/v1/ticketing/tickets/{id}/attachments",
            require_permission(
                get(list_ticket_attachments_handler),
                state,
                "ticketing:read",
            )
            .merge(require_permission(
                post(add_ticket_attachment_handler),
                state,
                "ticketing:write",
            )),
        )
}
