use crate::error::{ApiError, Db};
use axum::{
    extract::{Path, Query},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, patch, post},
    Extension, Json, Router,
};
use chrono::Utc;
use rust_decimal::Decimal;
use serde::Deserialize;
use telcore_core::{AddonKind, AuthContext, CatalogCode, SlaTier, SubscriptionStatus, TraceId};
use telcore_db::{
    billing::catalog::{
        CatalogRepo, CreateAddonInput, CreatePackageInput, CreateSubscriptionInput,
        TransitionSubscriptionInput, UpdatePackageInput,
    },
    platform::audit::{AuditRepo, NewAuditLog},
    platform::outbox::{NewOutboxEvent, OutboxRepo},
    DbError,
};
use uuid::Uuid;

use crate::{rbac::require_permission, AppState};

pub(crate) fn router(state: &AppState) -> Router<AppState> {
    Router::new()
        .route(
            "/api/v1/packages",
            require_permission(post(create_package_handler), state, "package:write").merge(
                require_permission(get(list_packages_handler), state, "package:read"),
            ),
        )
        .route(
            "/api/v1/packages/{id}",
            require_permission(patch(update_package_handler), state, "package:write"),
        )
        .route(
            "/api/v1/addons",
            require_permission(post(create_addon_handler), state, "package:write").merge(
                require_permission(get(list_addons_handler), state, "package:read"),
            ),
        )
        .route(
            "/api/v1/subscriptions",
            require_permission(
                post(create_subscription_handler),
                state,
                "subscription:write",
            ),
        )
        .route(
            "/api/v1/subscriptions/{id}",
            require_permission(get(get_subscription_handler), state, "subscription:read"),
        )
        .route(
            "/api/v1/subscriptions/{id}/transition",
            require_permission(
                post(transition_subscription_handler),
                state,
                "subscription:write",
            ),
        )
}

#[derive(utoipa::ToSchema, Debug, Deserialize)]
pub struct CreatePackageRequest {
    pub code: String,
    pub name: String,
    pub download_mbps: i32,
    pub upload_mbps: i32,
    pub burst_ratio: Option<String>,
    pub fup_gb: Option<i32>,
    pub currency: Option<String>,
    pub otc_amount: Decimal,
    pub mrc_amount: Decimal,
    pub sla_tier: String,
    pub radius_profile: String,
}

#[derive(utoipa::ToSchema, Debug, Deserialize)]
pub struct UpdatePackageRequest {
    pub name: Option<String>,
    pub otc_amount: Option<Decimal>,
    pub mrc_amount: Option<Decimal>,
    pub burst_ratio: Option<Option<String>>,
    pub fup_gb: Option<Option<i32>>,
    pub sla_tier: Option<String>,
    pub radius_profile: Option<String>,
    pub is_active: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub struct ListPackagesQuery {
    pub active: Option<bool>,
}

#[derive(utoipa::ToSchema, Debug, Deserialize)]
pub struct CreateAddonRequest {
    pub code: String,
    pub name: String,
    pub addon_kind: String,
    pub currency: Option<String>,
    pub otc_amount: Decimal,
    pub mrc_amount: Decimal,
}

#[derive(utoipa::ToSchema, Debug, Deserialize)]
pub struct SubscriptionAddonItem {
    pub addon_id: Uuid,
    pub quantity: i32,
}

#[derive(utoipa::ToSchema, Debug, Deserialize)]
pub struct CreateSubscriptionRequest {
    pub subscription_code: String,
    pub customer_id: Uuid,
    pub service_location_id: Uuid,
    pub package_id: Uuid,
    pub discount_amount: Option<Decimal>,
    pub effective_date: Option<chrono::DateTime<Utc>>,
    pub addons: Option<Vec<SubscriptionAddonItem>>,
}

#[derive(utoipa::ToSchema, Debug, Deserialize)]
pub struct TransitionSubscriptionRequest {
    pub target_status: String,
    pub effective_date: Option<chrono::DateTime<Utc>>,
    pub reason: Option<String>,
}

#[utoipa::path(
    post,
    path = "/api/v1/packages",
    tag = "Catalog",
    security(("BearerAuth" = [])),
    responses(
        (status = 201, description = "Service package created", body = crate::openapi_schemas::ServicePackageRecordSchema)
    )
)]
pub(crate) async fn create_package_handler(
    Db(ref pool): Db,
    Extension(auth_ctx): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Json(payload): Json<CreatePackageRequest>,
) -> Result<Response, ApiError> {
    let code = match CatalogCode::parse(&payload.code) {
        Ok(c) => c,
        Err(err) => return Err(ApiError::BadRequest((err.to_string()).to_string())),
    };
    let sla_tier = match SlaTier::parse(&payload.sla_tier) {
        Ok(s) => s,
        Err(err) => return Err(ApiError::BadRequest((err.to_string()).to_string())),
    };

    let mut tx = match pool.begin().await {
        Ok(tx) => tx,
        Err(err) => return Err(ApiError::from(DbError::Sqlx(err))),
    };

    let pkg = match CatalogRepo::create_package_in_tx(
        &mut tx,
        CreatePackageInput {
            code,
            name: payload.name,
            download_mbps: payload.download_mbps,
            upload_mbps: payload.upload_mbps,
            burst_ratio: payload.burst_ratio,
            fup_gb: payload.fup_gb,
            currency: payload.currency.unwrap_or_else(|| "IDR".to_string()),
            otc_amount: payload.otc_amount,
            mrc_amount: payload.mrc_amount,
            sla_tier,
            radius_profile: payload.radius_profile,
        },
    )
    .await
    {
        Ok(p) => p,
        Err(err) => return Err(err.into()),
    };

    let after_json = serde_json::to_value(&pkg).ok();
    if let Err(err) = AuditRepo::append_in_tx(
        &mut tx,
        NewAuditLog {
            actor_id: Some(auth_ctx.user_id),
            actor_username: Some(auth_ctx.username),
            branch_id: None,
            action: "package.created".to_string(),
            resource_type: "service_package".to_string(),
            resource_id: pkg.id.to_string(),
            ip_address: None,
            request_id: trace_id.as_str().to_string(),
            before_payload: None,
            after_payload: after_json.clone(),
        },
    )
    .await
    {
        return Err(err.into());
    }

    if let Some(payload_json) = after_json {
        if let Err(err) = OutboxRepo::enqueue_in_tx(
            &mut tx,
            NewOutboxEvent {
                aggregate_type: "service_package".to_string(),
                aggregate_id: pkg.id.to_string(),
                event_type: "package.created".to_string(),
                subject: "telcore.crm.package.created".to_string(),
                trace_id: trace_id.as_str().to_string(),
                payload: payload_json,
                max_attempts: 5,
            },
        )
        .await
        {
            return Err(err.into());
        }
    }

    if let Err(err) = tx.commit().await {
        return Err(ApiError::from(DbError::Sqlx(err)));
    }

    Ok((StatusCode::CREATED, Json(pkg)).into_response())
}

#[utoipa::path(
    get,
    path = "/api/v1/packages",
    tag = "Catalog",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "List of service packages", body = Vec<telcore_db::billing::catalog::ServicePackageRecord>)
    )
)]
pub(crate) async fn list_packages_handler(
    Db(ref pool): Db,
    Query(query): Query<ListPackagesQuery>,
) -> Result<Response, ApiError> {
    match CatalogRepo::list_packages(pool, query.active).await {
        Ok(rows) => Ok((StatusCode::OK, Json(rows)).into_response()),
        Err(err) => Err(err.into()),
    }
}

#[utoipa::path(
    patch,
    path = "/api/v1/packages/{id}",
    tag = "Catalog",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "Package UUID")),
    responses(
        (status = 200, description = "Service package updated", body = crate::openapi_schemas::ServicePackageRecordSchema)
    )
)]
pub(crate) async fn update_package_handler(
    Db(ref pool): Db,
    Extension(auth_ctx): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Path(id): Path<Uuid>,
    Json(payload): Json<UpdatePackageRequest>,
) -> Result<Response, ApiError> {
    let sla_tier = match payload.sla_tier {
        Some(ref raw) => match SlaTier::parse(raw) {
            Ok(s) => Some(s),
            Err(err) => return Err(ApiError::BadRequest((err.to_string()).to_string())),
        },
        None => None,
    };

    let mut tx = match pool.begin().await {
        Ok(tx) => tx,
        Err(err) => return Err(ApiError::from(DbError::Sqlx(err))),
    };

    let Some(before) = (match CatalogRepo::find_package_for_update_in_tx(&mut tx, id).await {
        Ok(row) => row,
        Err(err) => return Err(err.into()),
    }) else {
        return Err(ApiError::NotFound(
            ("service package not found").to_string(),
        ));
    };

    let updated = match CatalogRepo::update_package_in_tx(
        &mut tx,
        id,
        UpdatePackageInput {
            name: payload.name,
            otc_amount: payload.otc_amount,
            mrc_amount: payload.mrc_amount,
            burst_ratio: payload.burst_ratio,
            fup_gb: payload.fup_gb,
            sla_tier,
            radius_profile: payload.radius_profile,
            is_active: payload.is_active,
        },
    )
    .await
    {
        Ok(Some(row)) => row,
        Ok(None) => {
            return Err(ApiError::NotFound(
                ("service package not found").to_string(),
            ))
        }
        Err(err) => return Err(err.into()),
    };

    let before_json = serde_json::to_value(&before).ok();
    let after_json = serde_json::to_value(&updated).ok();

    if let Err(err) = AuditRepo::append_in_tx(
        &mut tx,
        NewAuditLog {
            actor_id: Some(auth_ctx.user_id),
            actor_username: Some(auth_ctx.username),
            branch_id: None,
            action: "package.updated".to_string(),
            resource_type: "service_package".to_string(),
            resource_id: updated.id.to_string(),
            ip_address: None,
            request_id: trace_id.as_str().to_string(),
            before_payload: before_json,
            after_payload: after_json.clone(),
        },
    )
    .await
    {
        return Err(err.into());
    }

    if let Some(payload_json) = after_json {
        if let Err(err) = OutboxRepo::enqueue_in_tx(
            &mut tx,
            NewOutboxEvent {
                aggregate_type: "service_package".to_string(),
                aggregate_id: updated.id.to_string(),
                event_type: "package.updated".to_string(),
                subject: "telcore.crm.package.updated".to_string(),
                trace_id: trace_id.as_str().to_string(),
                payload: payload_json,
                max_attempts: 5,
            },
        )
        .await
        {
            return Err(err.into());
        }
    }

    if let Err(err) = tx.commit().await {
        return Err(ApiError::from(DbError::Sqlx(err)));
    }

    Ok((StatusCode::OK, Json(updated)).into_response())
}

#[utoipa::path(
    post,
    path = "/api/v1/addons",
    tag = "Catalog",
    security(("BearerAuth" = [])),
    responses(
        (status = 201, description = "Service addon created", body = crate::openapi_schemas::GenericRecordSchema)
    )
)]
pub(crate) async fn create_addon_handler(
    Db(ref pool): Db,
    Extension(auth_ctx): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Json(payload): Json<CreateAddonRequest>,
) -> Result<Response, ApiError> {
    let code = match CatalogCode::parse(&payload.code) {
        Ok(c) => c,
        Err(err) => return Err(ApiError::BadRequest((err.to_string()).to_string())),
    };
    let addon_kind = match AddonKind::parse(&payload.addon_kind) {
        Ok(k) => k,
        Err(err) => return Err(ApiError::BadRequest((err.to_string()).to_string())),
    };

    let mut tx = match pool.begin().await {
        Ok(tx) => tx,
        Err(err) => return Err(ApiError::from(DbError::Sqlx(err))),
    };

    let addon = match CatalogRepo::create_addon_in_tx(
        &mut tx,
        CreateAddonInput {
            code,
            name: payload.name,
            addon_kind,
            currency: payload.currency.unwrap_or_else(|| "IDR".to_string()),
            otc_amount: payload.otc_amount,
            mrc_amount: payload.mrc_amount,
        },
    )
    .await
    {
        Ok(a) => a,
        Err(err) => return Err(err.into()),
    };

    if let Err(err) = AuditRepo::append_in_tx(
        &mut tx,
        NewAuditLog {
            actor_id: Some(auth_ctx.user_id),
            actor_username: Some(auth_ctx.username),
            branch_id: None,
            action: "addon.created".to_string(),
            resource_type: "service_addon".to_string(),
            resource_id: addon.id.to_string(),
            ip_address: None,
            request_id: trace_id.as_str().to_string(),
            before_payload: None,
            after_payload: serde_json::to_value(&addon).ok(),
        },
    )
    .await
    {
        return Err(err.into());
    }

    if let Err(err) = tx.commit().await {
        return Err(ApiError::from(DbError::Sqlx(err)));
    }

    Ok((StatusCode::CREATED, Json(addon)).into_response())
}

#[utoipa::path(
    get,
    path = "/api/v1/addons",
    tag = "Catalog",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "List of service addons", body = serde_json::Value)
    )
)]
pub(crate) async fn list_addons_handler(Db(ref pool): Db) -> Result<Response, ApiError> {
    match CatalogRepo::list_addons(pool).await {
        Ok(rows) => Ok((StatusCode::OK, Json(rows)).into_response()),
        Err(err) => Err(err.into()),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/subscriptions",
    tag = "Catalog",
    security(("BearerAuth" = [])),
    responses(
        (status = 201, description = "Subscription created", body = crate::openapi_schemas::GenericRecordSchema)
    )
)]
pub(crate) async fn create_subscription_handler(
    Db(ref pool): Db,
    Extension(auth_ctx): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Json(payload): Json<CreateSubscriptionRequest>,
) -> Result<Response, ApiError> {
    let discount_amount = payload.discount_amount.unwrap_or(Decimal::ZERO);
    if discount_amount > Decimal::ZERO && !auth_ctx.has_permission("package:pricing_override") {
        let _ = AuditRepo::append(
            pool,
            NewAuditLog {
                actor_id: Some(auth_ctx.user_id),
                actor_username: Some(auth_ctx.username.clone()),
                branch_id: None,
                action: "rbac.pricing_override_denied".to_string(),
                resource_type: "subscription".to_string(),
                resource_id: payload.subscription_code.clone(),
                ip_address: None,
                request_id: trace_id.as_str().to_string(),
                before_payload: None,
                after_payload: Some(serde_json::json!({
                    "requested_discount": discount_amount.to_string(),
                    "required_permission": "package:pricing_override",
                })),
            },
        )
        .await;
        return Err(ApiError::Forbidden(
            ("discount exceeds role authority; package:pricing_override required").to_string(),
        ));
    }

    let code = match CatalogCode::parse(&payload.subscription_code) {
        Ok(c) => c,
        Err(err) => return Err(ApiError::BadRequest((err.to_string()).to_string())),
    };
    let addons = payload
        .addons
        .unwrap_or_default()
        .into_iter()
        .map(|a| (a.addon_id, a.quantity))
        .collect();

    let mut tx = match pool.begin().await {
        Ok(tx) => tx,
        Err(err) => return Err(ApiError::from(DbError::Sqlx(err))),
    };

    let sub = match CatalogRepo::create_subscription_in_tx(
        &mut tx,
        CreateSubscriptionInput {
            subscription_code: code,
            customer_id: payload.customer_id,
            service_location_id: payload.service_location_id,
            package_id: payload.package_id,
            discount_amount,
            effective_date: payload.effective_date.unwrap_or_else(Utc::now),
            addons,
            changed_by: Some(auth_ctx.user_id),
            request_id: trace_id.as_str().to_string(),
        },
    )
    .await
    {
        Ok(s) => s,
        Err(err) => return Err(err.into()),
    };

    let after_json = serde_json::to_value(&sub).ok();
    if let Err(err) = AuditRepo::append_in_tx(
        &mut tx,
        NewAuditLog {
            actor_id: Some(auth_ctx.user_id),
            actor_username: Some(auth_ctx.username),
            branch_id: None,
            action: "subscription.created".to_string(),
            resource_type: "subscription".to_string(),
            resource_id: sub.id.to_string(),
            ip_address: None,
            request_id: trace_id.as_str().to_string(),
            before_payload: None,
            after_payload: after_json.clone(),
        },
    )
    .await
    {
        return Err(err.into());
    }

    if let Some(payload_json) = after_json {
        if let Err(err) = OutboxRepo::enqueue_in_tx(
            &mut tx,
            NewOutboxEvent {
                aggregate_type: "subscription".to_string(),
                aggregate_id: sub.id.to_string(),
                event_type: "subscription.created".to_string(),
                subject: "telcore.crm.subscription.created".to_string(),
                trace_id: trace_id.as_str().to_string(),
                payload: payload_json,
                max_attempts: 5,
            },
        )
        .await
        {
            return Err(err.into());
        }
    }

    if let Err(err) = tx.commit().await {
        return Err(ApiError::from(DbError::Sqlx(err)));
    }

    Ok((StatusCode::CREATED, Json(sub)).into_response())
}

#[utoipa::path(
    get,
    path = "/api/v1/subscriptions/{id}",
    tag = "Catalog",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "Subscription UUID")),
    responses(
        (status = 200, description = "Subscription detail", body = serde_json::Value),
        (status = 404, description = "Subscription not found", body = crate::ErrorBody)
    )
)]
pub(crate) async fn get_subscription_handler(
    Db(ref pool): Db,
    Path(id): Path<Uuid>,
) -> Result<Response, ApiError> {
    match CatalogRepo::get_subscription_detail(pool, id).await {
        Ok(Some(detail)) => Ok((StatusCode::OK, Json(detail)).into_response()),
        Ok(None) => Err(ApiError::NotFound(("subscription not found").to_string())),
        Err(err) => Err(err.into()),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/subscriptions/{id}/transition",
    tag = "Catalog",
    security(("BearerAuth" = [])),
    params(("id" = String, Path, description = "Subscription UUID")),
    responses(
        (status = 200, description = "Subscription state transitioned", body = serde_json::Value)
    )
)]
pub(crate) async fn transition_subscription_handler(
    Db(ref pool): Db,
    Extension(auth_ctx): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Path(id): Path<Uuid>,
    Json(payload): Json<TransitionSubscriptionRequest>,
) -> Result<Response, ApiError> {
    let target_status = match SubscriptionStatus::parse(&payload.target_status) {
        Ok(s) => s,
        Err(err) => return Err(ApiError::BadRequest((err.to_string()).to_string())),
    };

    let mut tx = match pool.begin().await {
        Ok(tx) => tx,
        Err(err) => return Err(ApiError::from(DbError::Sqlx(err))),
    };

    let (before, after) = match CatalogRepo::transition_subscription_in_tx(
        &mut tx,
        TransitionSubscriptionInput {
            subscription_id: id,
            target_status,
            effective_date: payload.effective_date.unwrap_or_else(Utc::now),
            reason: payload.reason,
            changed_by: Some(auth_ctx.user_id),
            request_id: trace_id.as_str().to_string(),
        },
    )
    .await
    {
        Ok(Some(pair)) => pair,
        Ok(None) => return Err(ApiError::NotFound(("subscription not found").to_string())),
        Err(err) => return Err(err.into()),
    };

    let before_json = serde_json::to_value(&before).ok();
    let after_json = serde_json::to_value(&after).ok();

    if let Err(err) = AuditRepo::append_in_tx(
        &mut tx,
        NewAuditLog {
            actor_id: Some(auth_ctx.user_id),
            actor_username: Some(auth_ctx.username),
            branch_id: None,
            action: "subscription.status_changed".to_string(),
            resource_type: "subscription".to_string(),
            resource_id: after.id.to_string(),
            ip_address: None,
            request_id: trace_id.as_str().to_string(),
            before_payload: before_json,
            after_payload: after_json.clone(),
        },
    )
    .await
    {
        return Err(err.into());
    }

    if let Some(payload_json) = after_json {
        if let Err(err) = OutboxRepo::enqueue_in_tx(
            &mut tx,
            NewOutboxEvent {
                aggregate_type: "subscription".to_string(),
                aggregate_id: after.id.to_string(),
                event_type: "subscription.status_changed".to_string(),
                subject: "telcore.crm.subscription.status_changed".to_string(),
                trace_id: trace_id.as_str().to_string(),
                payload: payload_json,
                max_attempts: 5,
            },
        )
        .await
        {
            return Err(err.into());
        }
    }

    if let Err(err) = tx.commit().await {
        return Err(ApiError::from(DbError::Sqlx(err)));
    }

    Ok((StatusCode::OK, Json(after)).into_response())
}
