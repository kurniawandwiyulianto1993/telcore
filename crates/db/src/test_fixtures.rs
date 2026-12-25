//! Centralized test fixture builders for `telcore-db` integration tests.
//!
//! Eliminates repeated boilerplate for seeding `branches`, `customers`,
//! `customer_service_locations`, `service_packages`, `subscriptions`,
//! `warehouses`, and `users` across domain database tests.

use rust_decimal::Decimal;
use sqlx::PgPool;
use std::str::FromStr;
use telcore_core::WarehouseKind;
use uuid::Uuid;

use crate::inventory::{create_warehouse, CreateWarehouseInput, WarehouseRecord};

/// Composite fixture bundle for tests requiring a full active subscription hierarchy.
#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct SeededSubscriptionBundle {
    pub branch_id: Uuid,
    pub customer_id: Uuid,
    pub location_id: Uuid,
    pub package_id: Uuid,
    pub subscription_id: Uuid,
}

/// Seeds a branch row and returns its `id`.
pub async fn seed_branch(pool: &PgPool, code: &str, name: &str) -> Uuid {
    sqlx::query_scalar!(
        "INSERT INTO branches (code, name) VALUES ($1, $2) RETURNING id",
        code,
        name,
    )
    .fetch_one(pool)
    .await
    .expect("seed branch")
}

/// Seeds a residential customer row and returns its `id`.
pub async fn seed_customer(pool: &PgPool, code: &str, full_name: &str) -> Uuid {
    seed_customer_with_type(pool, code, full_name, "residential").await
}

/// Seeds a customer row with an explicit `customer_type` (`residential` or `corporate`).
pub async fn seed_customer_with_type(
    pool: &PgPool,
    code: &str,
    full_name: &str,
    customer_type: &str,
) -> Uuid {
    let email = format!("{}@example.com", code.to_lowercase());
    sqlx::query_scalar!(
        r#"
        INSERT INTO customers (customer_code, customer_type, full_name, phone, email, billing_address)
        VALUES ($1, $2, $3, '081200000001', $4, 'Jl. Test Fixture No. 1')
        RETURNING id
        "#,
        code,
        customer_type,
        full_name,
        email,
    )
    .fetch_one(pool)
    .await
    .expect("seed customer")
}

/// Seeds a customer service location linking `customer_id` and `branch_id`.
pub async fn seed_service_location(
    pool: &PgPool,
    customer_id: Uuid,
    branch_id: Uuid,
    site_label: &str,
) -> Uuid {
    sqlx::query_scalar!(
        r#"
        INSERT INTO customer_service_locations (customer_id, branch_id, site_label, installation_address)
        VALUES ($1, $2, $3, 'Jl. Test Fixture No. 1')
        RETURNING id
        "#,
        customer_id,
        branch_id,
        site_label,
    )
    .fetch_one(pool)
    .await
    .expect("seed service location")
}

/// Seeds a service package and returns its `id`.
pub async fn seed_package(pool: &PgPool, code: &str, name: &str, mrc_amount: &str) -> Uuid {
    let price = Decimal::from_str(mrc_amount).expect("valid package mrc_amount");
    let radius_profile = format!("prof-{code}");
    sqlx::query_scalar!(
        r#"
        INSERT INTO service_packages
            (code, name, download_mbps, upload_mbps, currency, otc_amount, mrc_amount, sla_tier, radius_profile)
        VALUES ($1, $2, 100, 100, 'IDR', 0.0000, $3, 'gold', $4)
        RETURNING id
        "#,
        code,
        name,
        price,
        radius_profile,
    )
    .fetch_one(pool)
    .await
    .expect("seed package")
}

/// Seeds an active subscription linking `customer_id`, `location_id`, and `package_id`.
pub async fn seed_active_subscription(
    pool: &PgPool,
    code: &str,
    customer_id: Uuid,
    location_id: Uuid,
    package_id: Uuid,
) -> Uuid {
    sqlx::query_scalar!(
        r#"
        INSERT INTO subscriptions (subscription_code, customer_id, service_location_id, package_id, status)
        VALUES ($1, $2, $3, $4, 'active')
        RETURNING id
        "#,
        code,
        customer_id,
        location_id,
        package_id,
    )
    .fetch_one(pool)
    .await
    .expect("seed active subscription")
}

/// Seeds a complete `branch -> customer -> location -> package -> active subscription` hierarchy
/// using a unique prefix so tests stay isolated and concise.
pub async fn seed_active_subscription_bundle(
    pool: &PgPool,
    prefix: &str,
) -> SeededSubscriptionBundle {
    let branch_id = seed_branch(pool, &format!("{prefix}-BR"), &format!("{prefix} Branch")).await;
    let customer_id = seed_customer(
        pool,
        &format!("{prefix}-CUST"),
        &format!("{prefix} Customer"),
    )
    .await;
    let location_id = seed_service_location(pool, customer_id, branch_id, "Primary Site").await;
    let package_id = seed_package(
        pool,
        &format!("{prefix}-PKG"),
        &format!("{prefix} 100M"),
        "350000.0000",
    )
    .await;
    let subscription_id = seed_active_subscription(
        pool,
        &format!("{prefix}-SUB"),
        customer_id,
        location_id,
        package_id,
    )
    .await;
    SeededSubscriptionBundle {
        branch_id,
        customer_id,
        location_id,
        package_id,
        subscription_id,
    }
}

/// Seeds a warehouse in the given branch via `create_warehouse`.
pub async fn seed_warehouse(
    pool: &PgPool,
    branch_id: Uuid,
    code: &str,
    name: &str,
    kind: WarehouseKind,
) -> WarehouseRecord {
    create_warehouse(
        pool,
        CreateWarehouseInput {
            branch_id: Some(branch_id),
            code: code.to_string(),
            name: name.to_string(),
            warehouse_kind: kind,
            technician_user_id: None,
        },
    )
    .await
    .expect("seed warehouse")
}

/// Seeds an active user row and returns its `id`.
pub async fn seed_user(pool: &PgPool, username: &str, email: &str) -> Uuid {
    let full_name = format!("Fixture {username}");
    sqlx::query_scalar!(
        r#"
        INSERT INTO users (username, email, password_hash, full_name, is_active)
        VALUES ($1, $2, 'hash-fixture', $3, TRUE)
        RETURNING id
        "#,
        username,
        email,
        full_name,
    )
    .fetch_one(pool)
    .await
    .expect("seed user")
}
