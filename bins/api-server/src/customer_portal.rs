use axum::{
    extract::{Extension, Path, State},
    http::{header, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::json;
use telcore_core::{AuthContext, TraceId};
use telcore_db::customer_portal::{
    add_portal_ticket_reply, create_portal_ticket, get_portal_invoice_pdf, get_portal_overview,
    get_portal_ticket_detail, initiate_portal_payment, list_portal_invoices, list_portal_tickets,
    list_portal_upgrade_options, resolve_portal_customer_id, submit_portal_upgrade_request,
    PortalCreateTicketInput, PortalDbError,
};
use uuid::Uuid;

use crate::{error_response, require_db, AppState};

#[derive(utoipa::ToSchema, Debug, Deserialize)]
pub(crate) struct InitiatePortalPaymentRequest {
    pub channel: String,
}

#[derive(utoipa::ToSchema, Debug, Deserialize)]
pub(crate) struct CreatePortalTicketRequest {
    pub category: String,
    pub subject: String,
    pub description: String,
    pub subscription_id: Option<Uuid>,
}

#[derive(utoipa::ToSchema, Debug, Deserialize)]
pub(crate) struct AddPortalCommentRequest {
    pub body: String,
}

#[derive(utoipa::ToSchema, Debug, Deserialize)]
pub(crate) struct SubmitPortalUpgradeRequest {
    pub target_package_id: Uuid,
    pub effective_mode: Option<String>,
    pub reason: Option<String>,
}

fn map_portal_error(err: PortalDbError) -> Response {
    match err {
        PortalDbError::Forbidden(msg) => error_response(StatusCode::FORBIDDEN, msg),
        PortalDbError::NotFound(msg) => error_response(StatusCode::NOT_FOUND, msg),
        PortalDbError::Validation(msg) => error_response(StatusCode::BAD_REQUEST, msg),
        PortalDbError::Conflict(msg) => error_response(StatusCode::CONFLICT, msg),
        PortalDbError::Sqlx(err) => {
            tracing::error!(error = %err, "customer portal database error");
            error_response(StatusCode::INTERNAL_SERVER_ERROR, "internal database error")
        }
    }
}

async fn require_portal_customer_id(
    pool: &sqlx::PgPool,
    auth: &AuthContext,
) -> Result<Uuid, Response> {
    match resolve_portal_customer_id(pool, auth.user_id).await {
        Ok(Some(cid)) => Ok(cid),
        Ok(None) => Err(error_response(
            StatusCode::FORBIDDEN,
            "akun ini tidak terhubung dengan profil pelanggan self-service",
        )),
        Err(err) => Err(map_portal_error(err)),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/portal/overview",
    tag = "Customer Portal",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "Customer portal overview", body = crate::openapi_schemas::PortalOverviewSchema)
    )
)]
pub(crate) async fn portal_overview_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let customer_id = match require_portal_customer_id(pool, &auth).await {
        Ok(id) => id,
        Err(resp) => return resp,
    };

    match get_portal_overview(pool, customer_id).await {
        Ok(overview) => (StatusCode::OK, Json(overview)).into_response(),
        Err(err) => map_portal_error(err),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/portal/invoices",
    tag = "Customer Portal",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "List customer portal invoices", body = crate::openapi_schemas::PortalInvoiceListSchema)
    )
)]
pub(crate) async fn portal_list_invoices_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let customer_id = match require_portal_customer_id(pool, &auth).await {
        Ok(id) => id,
        Err(resp) => return resp,
    };

    match list_portal_invoices(pool, customer_id).await {
        Ok(items) => (StatusCode::OK, Json(json!({ "items": items }))).into_response(),
        Err(err) => map_portal_error(err),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/portal/invoices/{id}/pdf",
    tag = "Customer Portal",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "Invoice UUID")),
    responses(
        (status = 200, description = "Download customer invoice PDF")
    )
)]
pub(crate) async fn portal_invoice_pdf_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Path(invoice_id): Path<Uuid>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let customer_id = match require_portal_customer_id(pool, &auth).await {
        Ok(id) => id,
        Err(resp) => return resp,
    };

    match get_portal_invoice_pdf(pool, customer_id, invoice_id).await {
        Ok((invoice_number, pdf_bytes)) => {
            let mut resp = (StatusCode::OK, pdf_bytes).into_response();
            resp.headers_mut().insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/pdf"),
            );
            if let Ok(disp) =
                HeaderValue::from_str(&format!("attachment; filename=\"{invoice_number}.pdf\""))
            {
                resp.headers_mut().insert(header::CONTENT_DISPOSITION, disp);
            }
            resp
        }
        Err(err) => map_portal_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/portal/invoices/{id}/pay",
    tag = "Customer Portal",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "Invoice UUID")),
    responses(
        (status = 201, description = "Initiate portal invoice payment intent", body = crate::openapi_schemas::PortalPaymentIntentSchema)
    )
)]
pub(crate) async fn portal_initiate_payment_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Path(invoice_id): Path<Uuid>,
    Json(req): Json<InitiatePortalPaymentRequest>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let customer_id = match require_portal_customer_id(pool, &auth).await {
        Ok(id) => id,
        Err(resp) => return resp,
    };

    match initiate_portal_payment(
        pool,
        customer_id,
        invoice_id,
        &req.channel,
        trace_id.as_str(),
    )
    .await
    {
        Ok(intent) => (StatusCode::CREATED, Json(intent)).into_response(),
        Err(err) => map_portal_error(err),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/portal/tickets",
    tag = "Customer Portal",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "List customer portal tickets", body = crate::openapi_schemas::PortalTicketListSchema)
    )
)]
pub(crate) async fn portal_list_tickets_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let customer_id = match require_portal_customer_id(pool, &auth).await {
        Ok(id) => id,
        Err(resp) => return resp,
    };

    match list_portal_tickets(pool, customer_id).await {
        Ok(items) => (StatusCode::OK, Json(json!({ "items": items }))).into_response(),
        Err(err) => map_portal_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/portal/tickets",
    tag = "Customer Portal",
    security(("BearerAuth" = [])),
    responses(
        (status = 201, description = "Create customer portal ticket", body = crate::openapi_schemas::PortalTicketSummarySchema)
    )
)]
pub(crate) async fn portal_create_ticket_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Json(req): Json<CreatePortalTicketRequest>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let customer_id = match require_portal_customer_id(pool, &auth).await {
        Ok(id) => id,
        Err(resp) => return resp,
    };

    let input = PortalCreateTicketInput {
        category: req.category,
        subject: req.subject,
        description: req.description,
        subscription_id: req.subscription_id,
    };
    match create_portal_ticket(pool, customer_id, auth.user_id, input).await {
        Ok(ticket) => (StatusCode::CREATED, Json(ticket)).into_response(),
        Err(err) => map_portal_error(err),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/portal/tickets/{id}",
    tag = "Customer Portal",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "Ticket UUID")),
    responses(
        (status = 200, description = "Get customer portal ticket detail", body = crate::openapi_schemas::PortalTicketSummarySchema)
    )
)]
pub(crate) async fn portal_ticket_detail_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Path(ticket_id): Path<Uuid>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let customer_id = match require_portal_customer_id(pool, &auth).await {
        Ok(id) => id,
        Err(resp) => return resp,
    };

    match get_portal_ticket_detail(pool, customer_id, ticket_id).await {
        Ok(detail) => (StatusCode::OK, Json(detail)).into_response(),
        Err(err) => map_portal_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/portal/tickets/{id}/comments",
    tag = "Customer Portal",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "Ticket UUID")),
    responses(
        (status = 201, description = "Add comment to customer portal ticket", body = serde_json::Value)
    )
)]
pub(crate) async fn portal_add_ticket_comment_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Path(ticket_id): Path<Uuid>,
    Json(req): Json<AddPortalCommentRequest>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let customer_id = match require_portal_customer_id(pool, &auth).await {
        Ok(id) => id,
        Err(resp) => return resp,
    };

    match add_portal_ticket_reply(pool, customer_id, auth.user_id, ticket_id, &req.body).await {
        Ok(comment) => (StatusCode::CREATED, Json(comment)).into_response(),
        Err(err) => map_portal_error(err),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/portal/subscriptions/{id}/upgrade-options",
    tag = "Customer Portal",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "Subscription UUID")),
    responses(
        (status = 200, description = "List package upgrade options", body = crate::openapi_schemas::PortalUpgradeOptionListSchema)
    )
)]
pub(crate) async fn portal_list_upgrade_options_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Path(subscription_id): Path<Uuid>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let customer_id = match require_portal_customer_id(pool, &auth).await {
        Ok(id) => id,
        Err(resp) => return resp,
    };

    match list_portal_upgrade_options(pool, customer_id, subscription_id).await {
        Ok(items) => (StatusCode::OK, Json(json!({ "items": items }))).into_response(),
        Err(err) => map_portal_error(err),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/portal/subscriptions/{id}/upgrade",
    tag = "Customer Portal",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "Subscription UUID")),
    responses(
        (status = 201, description = "Submit package upgrade request", body = serde_json::Value)
    )
)]
pub(crate) async fn portal_submit_upgrade_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Path(subscription_id): Path<Uuid>,
    Json(req): Json<SubmitPortalUpgradeRequest>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let customer_id = match require_portal_customer_id(pool, &auth).await {
        Ok(id) => id,
        Err(resp) => return resp,
    };

    let mode = req.effective_mode.as_deref().unwrap_or("next_cycle");
    match submit_portal_upgrade_request(
        pool,
        customer_id,
        auth.user_id,
        subscription_id,
        req.target_package_id,
        mode,
        req.reason.as_deref(),
        trace_id.as_str(),
    )
    .await
    {
        Ok(record) => (StatusCode::CREATED, Json(record)).into_response(),
        Err(err) => map_portal_error(err),
    }
}

pub(crate) fn router(state: &AppState) -> axum::Router<AppState> {
    use crate::rbac::require_permission;
    use axum::routing::{get, post};
    axum::Router::new()
        .route(
            "/api/v1/portal/overview",
            require_permission(get(portal_overview_handler), state, "portal:self_service"),
        )
        .route(
            "/api/v1/portal/invoices",
            require_permission(
                get(portal_list_invoices_handler),
                state,
                "portal:self_service",
            ),
        )
        .route(
            "/api/v1/portal/invoices/{id}/pdf",
            require_permission(
                get(portal_invoice_pdf_handler),
                state,
                "portal:self_service",
            ),
        )
        .route(
            "/api/v1/portal/invoices/{id}/pay",
            require_permission(
                post(portal_initiate_payment_handler),
                state,
                "portal:self_service",
            ),
        )
        .route(
            "/api/v1/portal/tickets",
            require_permission(
                get(portal_list_tickets_handler),
                state,
                "portal:self_service",
            )
            .merge(require_permission(
                post(portal_create_ticket_handler),
                state,
                "portal:self_service",
            )),
        )
        .route(
            "/api/v1/portal/tickets/{id}",
            require_permission(
                get(portal_ticket_detail_handler),
                state,
                "portal:self_service",
            ),
        )
        .route(
            "/api/v1/portal/tickets/{id}/comments",
            require_permission(
                post(portal_add_ticket_comment_handler),
                state,
                "portal:self_service",
            ),
        )
        .route(
            "/api/v1/portal/subscriptions/{id}/upgrade-options",
            require_permission(
                get(portal_list_upgrade_options_handler),
                state,
                "portal:self_service",
            ),
        )
        .route(
            "/api/v1/portal/subscriptions/{id}/upgrade",
            require_permission(
                post(portal_submit_upgrade_handler),
                state,
                "portal:self_service",
            ),
        )
}
