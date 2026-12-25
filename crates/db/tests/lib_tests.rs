use rust_decimal::Decimal;
use sqlx::PgPool;
use std::str::FromStr;
use telcore_db::*;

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
