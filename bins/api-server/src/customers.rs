use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, patch, post},
    Extension, Json, Router,
};
use serde::Deserialize;
use telcore_core::{
    validate_customer_identity, validate_storage_key, AuthContext, ContactPerson, CustomerCode,
    CustomerType, TraceId,
};
use telcore_db::{
    audit::{AuditRepo, NewAuditLog},
    customers::{
        CreateCustomerInput, CustomerRepo, CustomerSearchFilter, NewCustomerDocumentInput,
        NewServiceLocationInput, UpdateCustomerInput,
    },
    outbox::{NewOutboxEvent, OutboxRepo},
    DbError,
};
use uuid::Uuid;

use crate::{error_response, map_db_error, rbac::require_permission, require_db, AppState};

pub(crate) fn router(state: &AppState) -> Router<AppState> {
    Router::new()
        .route(
            "/api/v1/customers",
            require_permission(post(create_customer_handler), state, "customer:write").merge(
                require_permission(get(list_customers_handler), state, "customer:read"),
            ),
        )
        .route(
            "/api/v1/customers/{id}",
            require_permission(get(get_customer_handler), state, "customer:read").merge(
                require_permission(patch(update_customer_handler), state, "customer:write"),
            ),
        )
        .route(
            "/api/v1/customers/{id}/service-locations",
            require_permission(
                post(add_customer_service_location_handler),
                state,
                "customer:write",
            ),
        )
        .route(
            "/api/v1/customers/{id}/documents",
            require_permission(post(add_customer_document_handler), state, "customer:write"),
        )
}

#[derive(utoipa::ToSchema, Debug, Deserialize)]
pub struct CreateCustomerRequest {
    pub customer_code: String,
    pub customer_type: String,
    pub full_name: String,
    pub company_name: Option<String>,
    pub nik: Option<String>,
    pub npwp: Option<String>,
    pub phone: String,
    pub email: Option<String>,
    pub billing_address: String,
    #[schema(value_type = Option<Object>)]
    pub technical_contact: Option<ContactPerson>,
    #[schema(value_type = Option<Object>)]
    pub finance_contact: Option<ContactPerson>,
}

#[derive(utoipa::ToSchema, Debug, Deserialize)]
pub struct UpdateCustomerRequest {
    pub customer_type: Option<String>,
    pub full_name: Option<String>,
    pub company_name: Option<Option<String>>,
    pub nik: Option<Option<String>>,
    pub npwp: Option<Option<String>>,
    pub phone: Option<String>,
    pub email: Option<Option<String>>,
    pub billing_address: Option<String>,
    #[schema(value_type = Option<Option<Object>>)]
    pub technical_contact: Option<Option<ContactPerson>>,
    #[schema(value_type = Option<Option<Object>>)]
    pub finance_contact: Option<Option<ContactPerson>>,
    pub is_active: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub struct SearchCustomersQuery {
    pub q: Option<String>,
    pub customer_type: Option<String>,
    pub branch_id: Option<Uuid>,
    pub limit: Option<i64>,
}

#[derive(utoipa::ToSchema, Debug, Deserialize)]
pub struct AddServiceLocationRequest {
    pub branch_id: Uuid,
    pub site_label: String,
    pub installation_address: String,
    #[schema(value_type = Option<Object>)]
    pub site_contact: Option<ContactPerson>,
}

#[derive(utoipa::ToSchema, Debug, Deserialize)]
pub struct AddCustomerDocumentRequest {
    pub document_type: String,
    pub file_name: String,
    pub content_type: String,
    pub storage_key: String,
    pub size_bytes: i64,
}

#[utoipa::path(
    post,
    path = "/api/v1/customers",
    tag = "Customers",
    security(("BearerAuth" = [])),
    responses(
        (status = 201, description = "Customer created", body = crate::openapi_schemas::CustomerRecordSchema),
        (status = 400, description = "Validation error", body = crate::ErrorBody)
    )
)]
pub(crate) async fn create_customer_handler(
    State(state): State<AppState>,
    Extension(auth_ctx): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Json(payload): Json<CreateCustomerRequest>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    let code = match CustomerCode::parse(&payload.customer_code) {
        Ok(c) => c,
        Err(err) => return error_response(StatusCode::BAD_REQUEST, err.to_string()),
    };
    let cust_type = match CustomerType::parse(&payload.customer_type) {
        Ok(t) => t,
        Err(err) => return error_response(StatusCode::BAD_REQUEST, err.to_string()),
    };
    let identity = match validate_customer_identity(
        cust_type,
        payload.company_name.as_deref(),
        payload.nik.as_deref(),
        payload.npwp.as_deref(),
    ) {
        Ok(id) => id,
        Err(err) => return error_response(StatusCode::BAD_REQUEST, err.to_string()),
    };

    let mut tx = match pool.begin().await {
        Ok(tx) => tx,
        Err(err) => return map_db_error(DbError::Sqlx(err)),
    };

    let customer = match CustomerRepo::create_in_tx(
        &mut tx,
        CreateCustomerInput {
            customer_code: code,
            identity,
            full_name: payload.full_name,
            phone: payload.phone,
            email: payload.email,
            billing_address: payload.billing_address,
            technical_contact: payload.technical_contact,
            finance_contact: payload.finance_contact,
        },
    )
    .await
    {
        Ok(c) => c,
        Err(err) => return map_db_error(err),
    };

    let after_json = serde_json::to_value(&customer).ok();
    if let Err(err) = AuditRepo::append_in_tx(
        &mut tx,
        NewAuditLog {
            actor_id: Some(auth_ctx.user_id),
            actor_username: Some(auth_ctx.username),
            branch_id: None,
            action: "customer.created".to_string(),
            resource_type: "customer".to_string(),
            resource_id: customer.id.to_string(),
            ip_address: None,
            request_id: trace_id.as_str().to_string(),
            before_payload: None,
            after_payload: after_json.clone(),
        },
    )
    .await
    {
        return map_db_error(err);
    }

    if let Some(payload_json) = after_json {
        if let Err(err) = OutboxRepo::enqueue_in_tx(
            &mut tx,
            NewOutboxEvent {
                aggregate_type: "customer".to_string(),
                aggregate_id: customer.id.to_string(),
                event_type: "customer.created".to_string(),
                subject: "telcore.crm.customer.created".to_string(),
                trace_id: trace_id.as_str().to_string(),
                payload: payload_json,
                max_attempts: 5,
            },
        )
        .await
        {
            return map_db_error(err);
        }
    }

    if let Err(err) = tx.commit().await {
        return map_db_error(DbError::Sqlx(err));
    }

    (StatusCode::CREATED, Json(customer)).into_response()
}

#[utoipa::path(
    get,
    path = "/api/v1/customers",
    tag = "Customers",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "List of customers", body = Vec<crate::openapi_schemas::CustomerRecordSchema>)
    )
)]
pub(crate) async fn list_customers_handler(
    State(state): State<AppState>,
    Extension(auth_ctx): Extension<AuthContext>,
    Query(query): Query<SearchCustomersQuery>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    if let Some(bid) = query.branch_id {
        if !auth_ctx.can_access_branch(bid) {
            return error_response(StatusCode::FORBIDDEN, "branch access denied");
        }
    }

    let customer_type = match query.customer_type {
        Some(ref raw) => match CustomerType::parse(raw) {
            Ok(t) => Some(t),
            Err(err) => return error_response(StatusCode::BAD_REQUEST, err.to_string()),
        },
        None => None,
    };

    match CustomerRepo::search(
        pool,
        CustomerSearchFilter {
            query: query.q,
            customer_type,
            branch_id: query.branch_id,
            limit: query.limit.unwrap_or(50),
        },
    )
    .await
    {
        Ok(rows) => (StatusCode::OK, Json(rows)).into_response(),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/customers/{id}",
    tag = "Customers",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "Customer UUID")),
    responses(
        (status = 200, description = "Customer detail", body = crate::openapi_schemas::CustomerRecordSchema),
        (status = 404, description = "Customer not found", body = crate::ErrorBody)
    )
)]
pub(crate) async fn get_customer_handler(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    match CustomerRepo::get_by_id(pool, id).await {
        Ok(Some(detail)) => (StatusCode::OK, Json(detail)).into_response(),
        Ok(None) => error_response(StatusCode::NOT_FOUND, "customer not found"),
        Err(err) => map_db_error(err),
    }
}

#[utoipa::path(
    patch,
    path = "/api/v1/customers/{id}",
    tag = "Customers",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "Customer UUID")),
    responses(
        (status = 200, description = "Customer updated", body = crate::openapi_schemas::CustomerRecordSchema),
        (status = 404, description = "Customer not found", body = crate::ErrorBody)
    )
)]
pub(crate) async fn update_customer_handler(
    State(state): State<AppState>,
    Extension(auth_ctx): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Path(id): Path<Uuid>,
    Json(payload): Json<UpdateCustomerRequest>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    let mut tx = match pool.begin().await {
        Ok(tx) => tx,
        Err(err) => return map_db_error(DbError::Sqlx(err)),
    };

    let Some(existing) = (match CustomerRepo::find_raw_by_id_in_tx(&mut tx, id).await {
        Ok(row) => row,
        Err(err) => return map_db_error(err),
    }) else {
        return error_response(StatusCode::NOT_FOUND, "customer not found");
    };

    let merged_type = match payload.customer_type {
        Some(ref raw) => match CustomerType::parse(raw) {
            Ok(t) => t,
            Err(err) => return error_response(StatusCode::BAD_REQUEST, err.to_string()),
        },
        None => match CustomerType::parse(&existing.customer_type) {
            Ok(t) => t,
            Err(err) => return error_response(StatusCode::BAD_REQUEST, err.to_string()),
        },
    };
    let merged_company = payload
        .company_name
        .unwrap_or_else(|| existing.company_name.clone());
    let merged_nik = payload.nik.unwrap_or_else(|| existing.nik.clone());
    let merged_npwp = payload.npwp.unwrap_or_else(|| existing.npwp.clone());

    let identity = match validate_customer_identity(
        merged_type,
        merged_company.as_deref(),
        merged_nik.as_deref(),
        merged_npwp.as_deref(),
    ) {
        Ok(id) => id,
        Err(err) => return error_response(StatusCode::BAD_REQUEST, err.to_string()),
    };

    let existing_tech: Option<ContactPerson> = existing
        .technical_contact
        .clone()
        .and_then(|v| serde_json::from_value(v).ok());
    let existing_fin: Option<ContactPerson> = existing
        .finance_contact
        .clone()
        .and_then(|v| serde_json::from_value(v).ok());

    let before_json = serde_json::to_value(&existing).ok();

    let updated = match CustomerRepo::update_in_tx(
        &mut tx,
        id,
        UpdateCustomerInput {
            identity,
            full_name: payload.full_name.unwrap_or(existing.full_name),
            phone: payload.phone.unwrap_or(existing.phone),
            email: payload.email.unwrap_or(existing.email),
            billing_address: payload.billing_address.unwrap_or(existing.billing_address),
            technical_contact: payload.technical_contact.unwrap_or(existing_tech),
            finance_contact: payload.finance_contact.unwrap_or(existing_fin),
            is_active: payload.is_active.unwrap_or(existing.is_active),
        },
    )
    .await
    {
        Ok(Some(row)) => row,
        Ok(None) => return error_response(StatusCode::NOT_FOUND, "customer not found"),
        Err(err) => return map_db_error(err),
    };

    let after_json = serde_json::to_value(&updated).ok();
    if let Err(err) = AuditRepo::append_in_tx(
        &mut tx,
        NewAuditLog {
            actor_id: Some(auth_ctx.user_id),
            actor_username: Some(auth_ctx.username),
            branch_id: None,
            action: "customer.updated".to_string(),
            resource_type: "customer".to_string(),
            resource_id: updated.id.to_string(),
            ip_address: None,
            request_id: trace_id.as_str().to_string(),
            before_payload: before_json,
            after_payload: after_json.clone(),
        },
    )
    .await
    {
        return map_db_error(err);
    }

    if let Some(payload_json) = after_json {
        if let Err(err) = OutboxRepo::enqueue_in_tx(
            &mut tx,
            NewOutboxEvent {
                aggregate_type: "customer".to_string(),
                aggregate_id: updated.id.to_string(),
                event_type: "customer.updated".to_string(),
                subject: "telcore.crm.customer.updated".to_string(),
                trace_id: trace_id.as_str().to_string(),
                payload: payload_json,
                max_attempts: 5,
            },
        )
        .await
        {
            return map_db_error(err);
        }
    }

    if let Err(err) = tx.commit().await {
        return map_db_error(DbError::Sqlx(err));
    }

    (StatusCode::OK, Json(updated)).into_response()
}

#[utoipa::path(
    post,
    path = "/api/v1/customers/{id}/service-locations",
    tag = "Customers",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "Customer UUID")),
    responses(
        (status = 201, description = "Service location added", body = crate::openapi_schemas::GenericRecordSchema)
    )
)]
pub(crate) async fn add_customer_service_location_handler(
    State(state): State<AppState>,
    Extension(auth_ctx): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Path(customer_id): Path<Uuid>,
    Json(payload): Json<AddServiceLocationRequest>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    if !auth_ctx.can_access_branch(payload.branch_id) {
        return error_response(StatusCode::FORBIDDEN, "branch access denied");
    }

    let mut tx = match pool.begin().await {
        Ok(tx) => tx,
        Err(err) => return map_db_error(DbError::Sqlx(err)),
    };

    let loc = match CustomerRepo::add_service_location_in_tx(
        &mut tx,
        NewServiceLocationInput {
            customer_id,
            branch_id: payload.branch_id,
            site_label: payload.site_label,
            installation_address: payload.installation_address,
            site_contact: payload.site_contact,
        },
    )
    .await
    {
        Ok(row) => row,
        Err(err) => return map_db_error(err),
    };

    let after_json = serde_json::to_value(&loc).ok();
    if let Err(err) = AuditRepo::append_in_tx(
        &mut tx,
        NewAuditLog {
            actor_id: Some(auth_ctx.user_id),
            actor_username: Some(auth_ctx.username),
            branch_id: Some(loc.branch_id),
            action: "customer.service_location_added".to_string(),
            resource_type: "customer_service_location".to_string(),
            resource_id: loc.id.to_string(),
            ip_address: None,
            request_id: trace_id.as_str().to_string(),
            before_payload: None,
            after_payload: after_json,
        },
    )
    .await
    {
        return map_db_error(err);
    }

    if let Err(err) = tx.commit().await {
        return map_db_error(DbError::Sqlx(err));
    }

    (StatusCode::CREATED, Json(loc)).into_response()
}

#[utoipa::path(
    post,
    path = "/api/v1/customers/{id}/documents",
    tag = "Customers",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "Customer UUID")),
    responses(
        (status = 201, description = "Customer document added", body = crate::openapi_schemas::GenericRecordSchema)
    )
)]
pub(crate) async fn add_customer_document_handler(
    State(state): State<AppState>,
    Extension(auth_ctx): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Path(customer_id): Path<Uuid>,
    Json(payload): Json<AddCustomerDocumentRequest>,
) -> Response {
    let pool = match require_db(&state) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    let storage_key = match validate_storage_key(&payload.storage_key) {
        Ok(k) => k,
        Err(err) => return error_response(StatusCode::BAD_REQUEST, err.to_string()),
    };

    let mut tx = match pool.begin().await {
        Ok(tx) => tx,
        Err(err) => return map_db_error(DbError::Sqlx(err)),
    };

    let doc = match CustomerRepo::add_document_in_tx(
        &mut tx,
        NewCustomerDocumentInput {
            customer_id,
            document_type: payload.document_type,
            file_name: payload.file_name,
            content_type: payload.content_type,
            storage_key,
            size_bytes: payload.size_bytes,
            uploaded_by: Some(auth_ctx.user_id),
        },
    )
    .await
    {
        Ok(row) => row,
        Err(err) => return map_db_error(err),
    };

    let after_json = serde_json::to_value(&doc).ok();
    if let Err(err) = AuditRepo::append_in_tx(
        &mut tx,
        NewAuditLog {
            actor_id: Some(auth_ctx.user_id),
            actor_username: Some(auth_ctx.username),
            branch_id: None,
            action: "customer.document_attached".to_string(),
            resource_type: "customer_document".to_string(),
            resource_id: doc.id.to_string(),
            ip_address: None,
            request_id: trace_id.as_str().to_string(),
            before_payload: None,
            after_payload: after_json,
        },
    )
    .await
    {
        return map_db_error(err);
    }

    if let Err(err) = tx.commit().await {
        return map_db_error(DbError::Sqlx(err));
    }

    (StatusCode::CREATED, Json(doc)).into_response()
}
