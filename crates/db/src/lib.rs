use rust_decimal::Decimal;
use sqlx::{migrate::Migrator, PgPool};
use thiserror::Error;

pub static MIGRATOR: Migrator = sqlx::migrate!("./migrations");

#[derive(Debug, Clone)]
pub struct DbConfig {
    pub database_url: String,
    pub max_connections: u32,
}

impl DbConfig {
    pub fn from_env() -> Result<Self, DbError> {
        todo!("implement DbConfig::from_env")
    }
}

#[derive(Debug, Error)]
pub enum DbError {
    #[error("missing required environment variable: {0}")]
    MissingEnv(&'static str),
    #[error("invalid configuration value for {key}: {value}")]
    InvalidConfig { key: &'static str, value: String },
    #[error("database error: {0}")]
    Sqlx(#[from] sqlx::Error),
    #[error("migration error: {0}")]
    Migrate(#[from] sqlx::migrate::MigrateError),
}

pub async fn create_pool(_config: &DbConfig) -> Result<PgPool, DbError> {
    todo!("implement create_pool")
}

pub async fn run_migrations(_pool: &PgPool) -> Result<(), DbError> {
    todo!("implement run_migrations")
}

/// Compile-time checked health probe against PostgreSQL.
pub async fn health_check(_pool: &PgPool) -> Result<(), DbError> {
    todo!("implement health_check with sqlx::query_scalar!")
}

/// Compile-time checked round-trip verification for `NUMERIC(18,4)` monetary values.
pub async fn verify_numeric_roundtrip(_pool: &PgPool, _amount: Decimal) -> Result<Decimal, DbError> {
    todo!("implement verify_numeric_roundtrip with sqlx::query_scalar!")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    #[sqlx::test(migrations = "./migrations")]
    async fn health_check_succeeds_against_real_postgres(pool: PgPool) {
        health_check(&pool)
            .await
            .expect("health_check should succeed against live PostgreSQL");
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn numeric_18_4_roundtrip_preserves_exact_decimal_precision(pool: PgPool) {
        let samples = [
            "0.0001",
            "277500.0000",
            "-150000.2500",
            "99999999999999.9999",
        ];

        for raw in samples {
            let expected = Decimal::from_str(raw).expect("valid decimal");
            let actual = verify_numeric_roundtrip(&pool, expected)
                .await
                .expect("roundtrip query should succeed");
            assert_eq!(actual, expected);
            assert_eq!(actual.to_string(), raw);
        }
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn run_migrations_is_idempotent(pool: PgPool) {
        run_migrations(&pool)
            .await
            .expect("re-running migrations should be idempotent");
    }
}
