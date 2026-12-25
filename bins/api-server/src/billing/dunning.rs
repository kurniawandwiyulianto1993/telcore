use axum::{
    extract::{Extension, Path, Query},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use chrono::NaiveDate;
use serde::Deserialize;
use telcore_core::{AuthContext, TraceId};
use telcore_db::billing::dunning::{
    create_promise_to_pay, list_dunning_executions, list_dunning_policies, list_promise_to_pay,
    run_dunning_cycle, trigger_auto_resume_on_payment_settled, upsert_dunning_policy,
    CreatePromiseToPayInput, RunDunningCycleInput, UpsertDunningPolicyInput,
};
use uuid::Uuid;

use crate::{ApiError, AppState, Db};

#[derive(Debug, Deserialize)]
pub(crate) struct PromiseToPayQuery {
    pub subscription_id: Option<Uuid>,
    pub status: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct CreatePromiseToPayBody {
    pub subscription_id: Uuid,
    pub invoice_id: Option<Uuid>,
    pub promised_until: NaiveDate,
    pub reason: String,
}

#[derive(Debug, Deserialize)]
pub(crate) struct RunDunningBody {
    pub run_date: NaiveDate,
    pub policy_code: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct AutoResumeBody {
    pub reason: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct DunningExecutionsQuery {
    pub subscription_id: Option<Uuid>,
    pub action: Option<String>,
    pub limit: Option<i64>,
}

#[utoipa::path(
    get,
    path = "/api/v1/dunning/policies",
    tag = "Dunning",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "List dunning policies", body = serde_json::Value)
    )
)]
pub(crate) async fn list_dunning_policies_handler(Db(pool): Db) -> Result<Response, ApiError> {
    match list_dunning_policies(&pool).await {
        Ok(items) => Ok((StatusCode::OK, Json(items)).into_response()),
        Err(err) => Err(err.into()),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/dunning/policies",
    tag = "Dunning",
    security(("BearerAuth" = [])),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Upsert dunning policy", body = serde_json::Value)
    )
)]
pub(crate) async fn upsert_dunning_policy_handler(
    Db(pool): Db,
    Json(body): Json<UpsertDunningPolicyInput>,
) -> Result<Response, ApiError> {
    match upsert_dunning_policy(&pool, body).await {
        Ok(item) => Ok((StatusCode::CREATED, Json(item)).into_response()),
        Err(err) => Err(err.into()),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/dunning/promise-to-pay",
    tag = "Dunning",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "List promise to pay", body = serde_json::Value)
    )
)]
pub(crate) async fn list_promise_to_pay_handler(
    Db(pool): Db,
    Query(query): Query<PromiseToPayQuery>,
) -> Result<Response, ApiError> {
    match list_promise_to_pay(&pool, query.subscription_id, query.status.as_deref()).await {
        Ok(items) => Ok((StatusCode::OK, Json(items)).into_response()),
        Err(err) => Err(err.into()),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/dunning/promise-to-pay",
    tag = "Dunning",
    security(("BearerAuth" = [])),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Create promise to pay", body = serde_json::Value)
    )
)]
pub(crate) async fn create_promise_to_pay_handler(
    Db(pool): Db,
    Extension(auth): Extension<AuthContext>,
    Extension(trace_id): Extension<TraceId>,
    Json(body): Json<CreatePromiseToPayBody>,
) -> Result<Response, ApiError> {
    let request_id = trace_id.as_str().to_string();
    match create_promise_to_pay(
        &pool,
        CreatePromiseToPayInput {
            subscription_id: body.subscription_id,
            invoice_id: body.invoice_id,
            promised_until: body.promised_until,
            reason: body.reason,
            granted_by: Some(auth.user_id),
            granted_by_username: Some(auth.username),
            request_id,
        },
    )
    .await
    {
        Ok(item) => Ok((StatusCode::CREATED, Json(item)).into_response()),
        Err(err) => Err(err.into()),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/dunning/run",
    tag = "Dunning",
    security(("BearerAuth" = [])),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Run dunning cycle", body = serde_json::Value)
    )
)]
pub(crate) async fn run_dunning_cycle_handler(
    Db(pool): Db,
    Extension(trace_id): Extension<TraceId>,
    Json(body): Json<RunDunningBody>,
) -> Result<Response, ApiError> {
    let trace_id = trace_id.as_str().to_string();
    match run_dunning_cycle(
        &pool,
        RunDunningCycleInput {
            run_date: body.run_date,
            policy_code: body.policy_code,
            trace_id,
        },
    )
    .await
    {
        Ok(summary) => Ok((StatusCode::OK, Json(summary)).into_response()),
        Err(err) => Err(err.into()),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/dunning/auto-resume/{subscription_id}",
    tag = "Dunning",
    security(("BearerAuth" = [])),
    params(("subscription_id" = String, Path, description = "subscription id")),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Auto resume subscription", body = serde_json::Value)
    )
)]
pub(crate) async fn auto_resume_subscription_handler(
    Db(pool): Db,
    Path(subscription_id): Path<Uuid>,
    Extension(trace_id): Extension<TraceId>,
    body: Option<Json<AutoResumeBody>>,
) -> Result<Response, ApiError> {
    let trace_id = trace_id.as_str().to_string();
    let reason = body
        .and_then(|Json(b)| b.reason)
        .filter(|r| !r.trim().is_empty())
        .unwrap_or_else(|| "Manual auto-resume trigger".to_string());
    match trigger_auto_resume_on_payment_settled(&pool, subscription_id, &trace_id, &reason).await {
        Ok(outcome) => Ok((StatusCode::OK, Json(outcome)).into_response()),
        Err(err) => Err(err.into()),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/dunning/executions",
    tag = "Dunning",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "List dunning executions", body = serde_json::Value)
    )
)]
pub(crate) async fn list_dunning_executions_handler(
    Db(pool): Db,
    Query(query): Query<DunningExecutionsQuery>,
) -> Result<Response, ApiError> {
    let limit = query.limit.unwrap_or(100);
    match list_dunning_executions(&pool, query.subscription_id, query.action.as_deref(), limit)
        .await
    {
        Ok(items) => Ok((StatusCode::OK, Json(items)).into_response()),
        Err(err) => Err(err.into()),
    }
}

pub(crate) fn router(state: &AppState) -> axum::Router<AppState> {
    use crate::rbac::require_permission;
    use axum::routing::{get, post};
    axum::Router::new()
        .route(
            "/api/v1/dunning/policies",
            require_permission(get(list_dunning_policies_handler), state, "dunning:read").merge(
                require_permission(post(upsert_dunning_policy_handler), state, "dunning:write"),
            ),
        )
        .route(
            "/api/v1/dunning/promise-to-pay",
            require_permission(get(list_promise_to_pay_handler), state, "dunning:read").merge(
                require_permission(post(create_promise_to_pay_handler), state, "dunning:write"),
            ),
        )
        .route(
            "/api/v1/dunning/run",
            require_permission(post(run_dunning_cycle_handler), state, "dunning:write"),
        )
        .route(
            "/api/v1/dunning/auto-resume/{subscription_id}",
            require_permission(
                post(auto_resume_subscription_handler),
                state,
                "dunning:write",
            ),
        )
        .route(
            "/api/v1/dunning/executions",
            require_permission(get(list_dunning_executions_handler), state, "dunning:read"),
        )
}
