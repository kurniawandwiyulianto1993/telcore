use axum::{
    extract::{Extension, Query},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use telcore_core::AuthContext;
use telcore_db::ticketing::kb_csat::{
    create_kb_article, get_csat_nps_analytics, submit_csat_nps_survey, suggest_kb_for_ticket,
    CreateKbArticleInput, SubmitCsatNpsInput,
};
use uuid::Uuid;

use crate::{ApiError, AppState, Db};

#[derive(Debug, Deserialize)]
pub(crate) struct CreateKbArticlePayload {
    pub slug: String,
    pub title: String,
    pub category: String,
    pub body_markdown: String,
    #[serde(default)]
    pub tags: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct SuggestKbQuery {
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub q: String,
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize)]

pub(crate) struct SubmitCsatNpsPayload {
    pub ticket_id: Uuid,
    pub technician_id: Option<Uuid>,
    pub customer_id: Uuid,
    pub channel: String,
    pub csat_score: i32,
    pub nps_score: i32,
    #[serde(default)]
    pub feedback: String,
}

#[derive(Debug, Deserialize)]
pub(crate) struct CsatAnalyticsQuery {
    pub technician_id: Option<Uuid>,
}

#[utoipa::path(
    post,
    path = "/api/v1/ops/kb/articles",
    tag = "Operations",
    security(("BearerAuth" = [])),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Create kb article", body = serde_json::Value)
    )
)]
pub(crate) async fn create_kb_article_handler(
    Db(pool): Db,
    Extension(auth): Extension<AuthContext>,
    Json(payload): Json<CreateKbArticlePayload>,
) -> Result<Response, ApiError> {
    match create_kb_article(
        &pool,
        CreateKbArticleInput {
            slug: payload.slug,
            title: payload.title,
            category: payload.category,
            body_markdown: payload.body_markdown,
            tags: payload.tags,
            created_by: Some(auth.user_id),
        },
    )
    .await
    {
        Ok(rec) => Ok((StatusCode::CREATED, Json(rec)).into_response()),
        Err(err) => Err(err.into()),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/ops/kb/suggest",
    tag = "Operations",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "Suggest kb", body = serde_json::Value)
    )
)]
pub(crate) async fn suggest_kb_handler(
    Db(pool): Db,
    Query(query): Query<SuggestKbQuery>,
) -> Result<Response, ApiError> {
    match suggest_kb_for_ticket(&pool, &query.category, &query.q, query.limit.unwrap_or(5)).await {
        Ok(items) => Ok((StatusCode::OK, Json(items)).into_response()),
        Err(err) => Err(err.into()),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/ops/csat-nps",
    tag = "Operations",
    security(("BearerAuth" = [])),
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Submit csat nps", body = serde_json::Value)
    )
)]
pub(crate) async fn submit_csat_nps_handler(
    Db(pool): Db,
    Json(payload): Json<SubmitCsatNpsPayload>,
) -> Result<Response, ApiError> {
    match submit_csat_nps_survey(
        &pool,
        SubmitCsatNpsInput {
            ticket_id: payload.ticket_id,
            technician_id: payload.technician_id,
            customer_id: payload.customer_id,
            channel: payload.channel,
            csat_score: payload.csat_score,
            nps_score: payload.nps_score,
            feedback: payload.feedback,
        },
    )
    .await
    {
        Ok(rec) => Ok((StatusCode::CREATED, Json(rec)).into_response()),
        Err(err) => Err(err.into()),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/ops/csat-nps/analytics",
    tag = "Operations",
    security(("BearerAuth" = [])),
    responses(
        (status = 200, description = "Csat nps analytics", body = serde_json::Value)
    )
)]
pub(crate) async fn csat_nps_analytics_handler(
    Db(pool): Db,
    Query(query): Query<CsatAnalyticsQuery>,
) -> Result<Response, ApiError> {
    match get_csat_nps_analytics(&pool, query.technician_id).await {
        Ok(analytics) => Ok((StatusCode::OK, Json(analytics)).into_response()),
        Err(err) => Err(err.into()),
    }
}

pub(crate) fn router(state: &AppState) -> axum::Router<AppState> {
    use crate::rbac::require_permission;
    use axum::routing::{get, post};
    axum::Router::new()
        .route(
            "/api/v1/ops/kb/articles",
            require_permission(post(create_kb_article_handler), state, "ops:write"),
        )
        .route(
            "/api/v1/ops/kb/suggest",
            require_permission(get(suggest_kb_handler), state, "ops:read"),
        )
        .route(
            "/api/v1/ops/csat-nps",
            require_permission(post(submit_csat_nps_handler), state, "ops:write"),
        )
        .route(
            "/api/v1/ops/csat-nps/analytics",
            require_permission(get(csat_nps_analytics_handler), state, "ops:read"),
        )
}
