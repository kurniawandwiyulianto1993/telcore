use axum::{
    extract::FromRequestParts,
    http::{request::Parts, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use sqlx::PgPool;
use std::ops::Deref;
use telcore_db::DbError;

use crate::{AppState, ErrorBody};

/// Unified HTTP error type for `api-server` handlers.
/// Serializes consistently to `{ "error": "<message>" }` (`ErrorBody`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApiError {
    BadRequest(String),
    Unauthorized(String),
    Forbidden(String),
    NotFound(String),
    Conflict(String),
    UnprocessableEntity(String),
    TooManyRequests(String),
    ServiceUnavailable(String),
    Internal(String),
}

impl ApiError {
    pub fn status(&self) -> StatusCode {
        match self {
            Self::BadRequest(_) => StatusCode::BAD_REQUEST,
            Self::Unauthorized(_) => StatusCode::UNAUTHORIZED,
            Self::Forbidden(_) => StatusCode::FORBIDDEN,
            Self::NotFound(_) => StatusCode::NOT_FOUND,
            Self::Conflict(_) => StatusCode::CONFLICT,
            Self::UnprocessableEntity(_) => StatusCode::UNPROCESSABLE_ENTITY,
            Self::TooManyRequests(_) => StatusCode::TOO_MANY_REQUESTS,
            Self::ServiceUnavailable(_) => StatusCode::SERVICE_UNAVAILABLE,
            Self::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }

    pub fn message(&self) -> &str {
        match self {
            Self::BadRequest(msg)
            | Self::Unauthorized(msg)
            | Self::Forbidden(msg)
            | Self::NotFound(msg)
            | Self::Conflict(msg)
            | Self::UnprocessableEntity(msg)
            | Self::TooManyRequests(msg)
            | Self::ServiceUnavailable(msg)
            | Self::Internal(msg) => msg,
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (
            self.status(),
            Json(ErrorBody {
                error: self.message().to_string(),
            }),
        )
            .into_response()
    }
}

impl From<DbError> for ApiError {
    fn from(err: DbError) -> Self {
        match err {
            DbError::Conflict(msg) => Self::Conflict(msg),
            DbError::Validation(msg) => Self::BadRequest(msg),
            other => {
                tracing::error!(error = %other, "database error in api-server");
                Self::Internal("internal server error".to_string())
            }
        }
    }
}

/// Axum extractor providing a configured PostgreSQL pool, or returning
/// `503 Service Unavailable` with `{ "error": "database not configured" }`.
#[derive(Debug, Clone)]
pub struct Db(pub PgPool);

impl Deref for Db {
    type Target = PgPool;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl FromRequestParts<AppState> for Db {
    type Rejection = ApiError;

    async fn from_request_parts(
        _parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        state
            .db
            .clone()
            .map(Db)
            .ok_or_else(|| ApiError::ServiceUnavailable("database not configured".to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::to_bytes;
    use axum::http::Request;
    use metrics_exporter_prometheus::PrometheusBuilder;
    use serde_json::Value;

    async fn response_parts(resp: Response) -> (StatusCode, Value) {
        let status = resp.status();
        let body = to_bytes(resp.into_body(), usize::MAX)
            .await
            .expect("read body");
        let json: Value = serde_json::from_slice(&body).expect("valid json error body");
        (status, json)
    }

    #[tokio::test]
    async fn db_error_variants_match_legacy_map_db_error_contract() {
        let cases = [
            (
                DbError::Conflict("duplicate code".to_string()),
                StatusCode::CONFLICT,
                "duplicate code",
            ),
            (
                DbError::Validation("invalid input".to_string()),
                StatusCode::BAD_REQUEST,
                "invalid input",
            ),
            (
                DbError::MissingEnv("DATABASE_URL"),
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal server error",
            ),
            (
                DbError::InvalidConfig {
                    key: "POOL_SIZE",
                    value: "abc".to_string(),
                },
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal server error",
            ),
            (
                DbError::Sqlx(sqlx::Error::RowNotFound),
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal server error",
            ),
            (
                DbError::Migrate(sqlx::migrate::MigrateError::VersionMissing(1)),
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal server error",
            ),
        ];

        for (err, expected_status, expected_msg) in cases {
            let api_err = ApiError::from(err);
            let (status, json) = response_parts(api_err.into_response()).await;
            assert_eq!(status, expected_status);
            assert_eq!(json["error"], expected_msg);
        }
    }

    #[tokio::test]
    async fn api_error_variants_serialize_expected_status_and_error_body() {
        let cases = [
            (
                ApiError::BadRequest("bad".to_string()),
                StatusCode::BAD_REQUEST,
                "bad",
            ),
            (
                ApiError::Unauthorized("unauth".to_string()),
                StatusCode::UNAUTHORIZED,
                "unauth",
            ),
            (
                ApiError::Forbidden("forbid".to_string()),
                StatusCode::FORBIDDEN,
                "forbid",
            ),
            (
                ApiError::NotFound("missing".to_string()),
                StatusCode::NOT_FOUND,
                "missing",
            ),
            (
                ApiError::Conflict("exists".to_string()),
                StatusCode::CONFLICT,
                "exists",
            ),
            (
                ApiError::UnprocessableEntity("unprocessable".to_string()),
                StatusCode::UNPROCESSABLE_ENTITY,
                "unprocessable",
            ),
            (
                ApiError::TooManyRequests("slow down".to_string()),
                StatusCode::TOO_MANY_REQUESTS,
                "slow down",
            ),
            (
                ApiError::ServiceUnavailable("down".to_string()),
                StatusCode::SERVICE_UNAVAILABLE,
                "down",
            ),
            (
                ApiError::Internal("boom".to_string()),
                StatusCode::INTERNAL_SERVER_ERROR,
                "boom",
            ),
        ];

        for (err, expected_status, expected_msg) in cases {
            let (status, json) = response_parts(err.into_response()).await;
            assert_eq!(status, expected_status);
            assert_eq!(json["error"], expected_msg);
        }
    }

    #[tokio::test]
    async fn db_extractor_returns_503_when_database_is_not_configured() {
        let metrics = PrometheusBuilder::new().build_recorder().handle();
        let state = AppState::with_default_limiter(None, None, metrics, None);
        let req = Request::builder().uri("/test").body(()).expect("request");
        let (mut parts, _) = req.into_parts();

        let result = Db::from_request_parts(&mut parts, &state).await;
        let err = result.expect_err("missing db must reject with 503");
        let (status, json) = response_parts(err.into_response()).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(json["error"], "database not configured");
    }
}
