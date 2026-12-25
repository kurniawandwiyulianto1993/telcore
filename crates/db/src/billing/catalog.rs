use crate::DbError;
use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Postgres, Transaction};
use telcore_core::{validate_package_spec, AddonKind, CatalogCode, SlaTier, SubscriptionStatus};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct ServicePackageRecord {
    pub id: Uuid,
    pub code: String,
    pub name: String,
    pub download_mbps: i32,
    pub upload_mbps: i32,
    pub burst_ratio: Option<String>,
    pub fup_gb: Option<i32>,
    pub currency: String,
    pub otc_amount: Decimal,
    pub mrc_amount: Decimal,
    pub sla_tier: String,
    pub radius_profile: String,
    pub is_active: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServiceAddonRecord {
    pub id: Uuid,
    pub code: String,
    pub name: String,
    pub addon_kind: String,
    pub currency: String,
    pub otc_amount: Decimal,
    pub mrc_amount: Decimal,
    pub is_active: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubscriptionRecord {
    pub id: Uuid,
    pub subscription_code: String,
    pub customer_id: Uuid,
    pub service_location_id: Uuid,
    pub package_id: Uuid,
    pub status: String,
    pub discount_amount: Decimal,
    pub effective_date: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubscriptionAddonRecord {
    pub id: Uuid,
    pub subscription_id: Uuid,
    pub addon_id: Uuid,
    pub quantity: i32,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubscriptionStatusHistoryRecord {
    pub id: Uuid,
    pub subscription_id: Uuid,
    pub from_status: Option<String>,
    pub to_status: String,
    pub effective_date: DateTime<Utc>,
    pub reason: Option<String>,
    pub changed_by: Option<Uuid>,
    pub request_id: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubscriptionDetail {
    pub subscription: SubscriptionRecord,
    pub addons: Vec<SubscriptionAddonRecord>,
    pub status_history: Vec<SubscriptionStatusHistoryRecord>,
}

#[derive(Debug, Clone)]
pub struct CreatePackageInput {
    pub code: CatalogCode,
    pub name: String,
    pub download_mbps: i32,
    pub upload_mbps: i32,
    pub burst_ratio: Option<String>,
    pub fup_gb: Option<i32>,
    pub currency: String,
    pub otc_amount: Decimal,
    pub mrc_amount: Decimal,
    pub sla_tier: SlaTier,
    pub radius_profile: String,
}

#[derive(Debug, Clone)]
pub struct UpdatePackageInput {
    pub name: Option<String>,
    pub otc_amount: Option<Decimal>,
    pub mrc_amount: Option<Decimal>,
    pub burst_ratio: Option<Option<String>>,
    pub fup_gb: Option<Option<i32>>,
    pub sla_tier: Option<SlaTier>,
    pub radius_profile: Option<String>,
    pub is_active: Option<bool>,
}

#[derive(Debug, Clone)]
pub struct CreateAddonInput {
    pub code: CatalogCode,
    pub name: String,
    pub addon_kind: AddonKind,
    pub currency: String,
    pub otc_amount: Decimal,
    pub mrc_amount: Decimal,
}

#[derive(Debug, Clone)]
pub struct CreateSubscriptionInput {
    pub subscription_code: CatalogCode,
    pub customer_id: Uuid,
    pub service_location_id: Uuid,
    pub package_id: Uuid,
    pub discount_amount: Decimal,
    pub effective_date: DateTime<Utc>,
    pub addons: Vec<(Uuid, i32)>,
    pub changed_by: Option<Uuid>,
    pub request_id: String,
}

#[derive(Debug, Clone)]
pub struct TransitionSubscriptionInput {
    pub subscription_id: Uuid,
    pub target_status: SubscriptionStatus,
    pub effective_date: DateTime<Utc>,
    pub reason: Option<String>,
    pub changed_by: Option<Uuid>,
    pub request_id: String,
}

fn map_catalog_pg_error(err: sqlx::Error) -> DbError {
    if let sqlx::Error::Database(ref db_err) = err {
        match db_err.code().as_deref() {
            Some("23505") => {
                return DbError::Conflict("duplicate package, add-on, or subscription code".into())
            }
            Some("23503") => {
                return DbError::Validation(
                    "referenced customer, location, package, or add-on not found".into(),
                )
            }
            Some("23514") => {
                return DbError::Validation(
                    "check constraint violation on catalog/subscription".into(),
                )
            }
            _ => {}
        }
    }
    DbError::Sqlx(err)
}

pub struct CatalogRepo;

impl CatalogRepo {
    pub async fn create_package_in_tx(
        tx: &mut Transaction<'_, Postgres>,
        input: CreatePackageInput,
    ) -> Result<ServicePackageRecord, DbError> {
        let name = input.name.trim().to_string();
        if name.is_empty() {
            return Err(DbError::Validation("package name must not be empty".into()));
        }
        validate_package_spec(
            input.download_mbps,
            input.upload_mbps,
            input.fup_gb,
            input.otc_amount,
            input.mrc_amount,
            &input.radius_profile,
        )
        .map_err(|e| DbError::Validation(e.to_string()))?;

        let row = sqlx::query_as!(
            ServicePackageRecord,
            r#"
            INSERT INTO service_packages (
                code,
                name,
                download_mbps,
                upload_mbps,
                burst_ratio,
                fup_gb,
                currency,
                otc_amount,
                mrc_amount,
                sla_tier,
                radius_profile
            )
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)
            RETURNING
                id,
                code,
                name,
                download_mbps,
                upload_mbps,
                burst_ratio,
                fup_gb,
                currency,
                otc_amount,
                mrc_amount,
                sla_tier,
                radius_profile,
                is_active,
                created_at,
                updated_at
            "#,
            input.code.as_str(),
            name,
            input.download_mbps,
            input.upload_mbps,
            input.burst_ratio,
            input.fup_gb,
            input.currency.trim().to_ascii_uppercase(),
            input.otc_amount,
            input.mrc_amount,
            input.sla_tier.as_str(),
            input.radius_profile.trim(),
        )
        .fetch_one(&mut **tx)
        .await
        .map_err(map_catalog_pg_error)?;

        Ok(row)
    }

    pub async fn find_package_for_update_in_tx(
        tx: &mut Transaction<'_, Postgres>,
        id: Uuid,
    ) -> Result<Option<ServicePackageRecord>, DbError> {
        let row = sqlx::query_as!(
            ServicePackageRecord,
            r#"
            SELECT
                id,
                code,
                name,
                download_mbps,
                upload_mbps,
                burst_ratio,
                fup_gb,
                currency,
                otc_amount,
                mrc_amount,
                sla_tier,
                radius_profile,
                is_active,
                created_at,
                updated_at
            FROM service_packages
            WHERE id = $1
            FOR UPDATE
            "#,
            id,
        )
        .fetch_optional(&mut **tx)
        .await?;
        Ok(row)
    }

    pub async fn update_package_in_tx(
        tx: &mut Transaction<'_, Postgres>,
        id: Uuid,
        input: UpdatePackageInput,
    ) -> Result<Option<ServicePackageRecord>, DbError> {
        let Some(existing) = Self::find_package_for_update_in_tx(tx, id).await? else {
            return Ok(None);
        };

        let name = input
            .name
            .map(|n| n.trim().to_string())
            .unwrap_or(existing.name);
        let otc_amount = input.otc_amount.unwrap_or(existing.otc_amount);
        let mrc_amount = input.mrc_amount.unwrap_or(existing.mrc_amount);
        let burst_ratio = input.burst_ratio.unwrap_or(existing.burst_ratio);
        let fup_gb = input.fup_gb.unwrap_or(existing.fup_gb);
        let sla_tier = input
            .sla_tier
            .map(|s| s.as_str().to_string())
            .unwrap_or(existing.sla_tier);
        let radius_profile = input
            .radius_profile
            .map(|r| r.trim().to_string())
            .unwrap_or(existing.radius_profile);
        let is_active = input.is_active.unwrap_or(existing.is_active);

        validate_package_spec(
            existing.download_mbps,
            existing.upload_mbps,
            fup_gb,
            otc_amount,
            mrc_amount,
            &radius_profile,
        )
        .map_err(|e| DbError::Validation(e.to_string()))?;

        let updated = sqlx::query_as!(
            ServicePackageRecord,
            r#"
            UPDATE service_packages
            SET name = $2,
                otc_amount = $3,
                mrc_amount = $4,
                burst_ratio = $5,
                fup_gb = $6,
                sla_tier = $7,
                radius_profile = $8,
                is_active = $9,
                updated_at = NOW()
            WHERE id = $1
            RETURNING
                id,
                code,
                name,
                download_mbps,
                upload_mbps,
                burst_ratio,
                fup_gb,
                currency,
                otc_amount,
                mrc_amount,
                sla_tier,
                radius_profile,
                is_active,
                created_at,
                updated_at
            "#,
            id,
            name,
            otc_amount,
            mrc_amount,
            burst_ratio,
            fup_gb,
            sla_tier,
            radius_profile,
            is_active,
        )
        .fetch_optional(&mut **tx)
        .await
        .map_err(map_catalog_pg_error)?;

        Ok(updated)
    }

    pub async fn list_packages(
        pool: &PgPool,
        only_active: Option<bool>,
    ) -> Result<Vec<ServicePackageRecord>, DbError> {
        let rows = sqlx::query_as!(
            ServicePackageRecord,
            r#"
            SELECT
                id,
                code,
                name,
                download_mbps,
                upload_mbps,
                burst_ratio,
                fup_gb,
                currency,
                otc_amount,
                mrc_amount,
                sla_tier,
                radius_profile,
                is_active,
                created_at,
                updated_at
            FROM service_packages
            WHERE ($1::bool IS NULL OR is_active = $1)
            ORDER BY code ASC
            "#,
            only_active,
        )
        .fetch_all(pool)
        .await?;
        Ok(rows)
    }

    pub async fn create_addon_in_tx(
        tx: &mut Transaction<'_, Postgres>,
        input: CreateAddonInput,
    ) -> Result<ServiceAddonRecord, DbError> {
        let name = input.name.trim().to_string();
        if name.is_empty() {
            return Err(DbError::Validation("add-on name must not be empty".into()));
        }
        if input.otc_amount.is_sign_negative() || input.mrc_amount.is_sign_negative() {
            return Err(DbError::Validation(
                "add-on amounts must be non-negative".into(),
            ));
        }

        let row = sqlx::query_as!(
            ServiceAddonRecord,
            r#"
            INSERT INTO service_addons (
                code,
                name,
                addon_kind,
                currency,
                otc_amount,
                mrc_amount
            )
            VALUES ($1, $2, $3, $4, $5, $6)
            RETURNING
                id,
                code,
                name,
                addon_kind,
                currency,
                otc_amount,
                mrc_amount,
                is_active,
                created_at,
                updated_at
            "#,
            input.code.as_str(),
            name,
            input.addon_kind.as_str(),
            input.currency.trim().to_ascii_uppercase(),
            input.otc_amount,
            input.mrc_amount,
        )
        .fetch_one(&mut **tx)
        .await
        .map_err(map_catalog_pg_error)?;

        Ok(row)
    }

    pub async fn list_addons(pool: &PgPool) -> Result<Vec<ServiceAddonRecord>, DbError> {
        let rows = sqlx::query_as!(
            ServiceAddonRecord,
            r#"
            SELECT
                id,
                code,
                name,
                addon_kind,
                currency,
                otc_amount,
                mrc_amount,
                is_active,
                created_at,
                updated_at
            FROM service_addons
            ORDER BY code ASC
            "#,
        )
        .fetch_all(pool)
        .await?;
        Ok(rows)
    }

    pub async fn create_subscription_in_tx(
        tx: &mut Transaction<'_, Postgres>,
        input: CreateSubscriptionInput,
    ) -> Result<SubscriptionRecord, DbError> {
        if input.discount_amount.is_sign_negative() {
            return Err(DbError::Validation(
                "discount_amount must be non-negative".into(),
            ));
        }

        let sub = sqlx::query_as!(
            SubscriptionRecord,
            r#"
            INSERT INTO subscriptions (
                subscription_code,
                customer_id,
                service_location_id,
                package_id,
                status,
                discount_amount,
                effective_date
            )
            VALUES ($1, $2, $3, $4, 'draft', $5, $6)
            RETURNING
                id,
                subscription_code,
                customer_id,
                service_location_id,
                package_id,
                status,
                discount_amount,
                effective_date,
                created_at,
                updated_at
            "#,
            input.subscription_code.as_str(),
            input.customer_id,
            input.service_location_id,
            input.package_id,
            input.discount_amount,
            input.effective_date,
        )
        .fetch_one(&mut **tx)
        .await
        .map_err(map_catalog_pg_error)?;

        for (addon_id, quantity) in input.addons {
            if quantity <= 0 {
                return Err(DbError::Validation(
                    "addon quantity must be positive".into(),
                ));
            }
            sqlx::query!(
                r#"
                INSERT INTO subscription_addons (subscription_id, addon_id, quantity)
                VALUES ($1, $2, $3)
                "#,
                sub.id,
                addon_id,
                quantity,
            )
            .execute(&mut **tx)
            .await
            .map_err(map_catalog_pg_error)?;
        }

        sqlx::query!(
            r#"
            INSERT INTO subscription_status_history (
                subscription_id,
                from_status,
                to_status,
                effective_date,
                reason,
                changed_by,
                request_id
            )
            VALUES ($1, NULL, 'draft', $2, 'subscription created', $3, $4)
            "#,
            sub.id,
            input.effective_date,
            input.changed_by,
            input.request_id,
        )
        .execute(&mut **tx)
        .await?;

        Ok(sub)
    }

    pub async fn get_subscription_detail(
        pool: &PgPool,
        id: Uuid,
    ) -> Result<Option<SubscriptionDetail>, DbError> {
        let subscription = sqlx::query_as!(
            SubscriptionRecord,
            r#"
            SELECT
                id,
                subscription_code,
                customer_id,
                service_location_id,
                package_id,
                status,
                discount_amount,
                effective_date,
                created_at,
                updated_at
            FROM subscriptions
            WHERE id = $1
            "#,
            id,
        )
        .fetch_optional(pool)
        .await?;

        let Some(subscription) = subscription else {
            return Ok(None);
        };

        let addons = sqlx::query_as!(
            SubscriptionAddonRecord,
            r#"
            SELECT id, subscription_id, addon_id, quantity, created_at
            FROM subscription_addons
            WHERE subscription_id = $1
            ORDER BY created_at ASC
            "#,
            id,
        )
        .fetch_all(pool)
        .await?;

        let status_history = sqlx::query_as!(
            SubscriptionStatusHistoryRecord,
            r#"
            SELECT
                id,
                subscription_id,
                from_status,
                to_status,
                effective_date,
                reason,
                changed_by,
                request_id,
                created_at
            FROM subscription_status_history
            WHERE subscription_id = $1
            ORDER BY created_at ASC
            "#,
            id,
        )
        .fetch_all(pool)
        .await?;

        Ok(Some(SubscriptionDetail {
            subscription,
            addons,
            status_history,
        }))
    }

    pub async fn transition_subscription_in_tx(
        tx: &mut Transaction<'_, Postgres>,
        input: TransitionSubscriptionInput,
    ) -> Result<Option<(SubscriptionRecord, SubscriptionRecord)>, DbError> {
        let existing = sqlx::query_as!(
            SubscriptionRecord,
            r#"
            SELECT
                id,
                subscription_code,
                customer_id,
                service_location_id,
                package_id,
                status,
                discount_amount,
                effective_date,
                created_at,
                updated_at
            FROM subscriptions
            WHERE id = $1
            FOR UPDATE
            "#,
            input.subscription_id,
        )
        .fetch_optional(&mut **tx)
        .await?;

        let Some(before) = existing else {
            return Ok(None);
        };

        let current_status = SubscriptionStatus::parse(&before.status)
            .map_err(|e| DbError::Validation(e.to_string()))?;
        let next_status = current_status
            .transition(input.target_status)
            .map_err(|e| DbError::Validation(e.to_string()))?;

        let after = sqlx::query_as!(
            SubscriptionRecord,
            r#"
            UPDATE subscriptions
            SET status = $2,
                effective_date = $3,
                updated_at = NOW()
            WHERE id = $1
            RETURNING
                id,
                subscription_code,
                customer_id,
                service_location_id,
                package_id,
                status,
                discount_amount,
                effective_date,
                created_at,
                updated_at
            "#,
            input.subscription_id,
            next_status.as_str(),
            input.effective_date,
        )
        .fetch_one(&mut **tx)
        .await?;

        sqlx::query!(
            r#"
            INSERT INTO subscription_status_history (
                subscription_id,
                from_status,
                to_status,
                effective_date,
                reason,
                changed_by,
                request_id
            )
            VALUES ($1, $2, $3, $4, $5, $6, $7)
            "#,
            input.subscription_id,
            current_status.as_str(),
            next_status.as_str(),
            input.effective_date,
            input.reason,
            input.changed_by,
            input.request_id,
        )
        .execute(&mut **tx)
        .await?;

        if next_status == SubscriptionStatus::Terminated {
            crate::inventory::procurement::auto_create_dismantle_orders_for_terminated_subscription_in_tx(
                tx,
                after.id,
                input.changed_by,
                &input.request_id,
            )
            .await?;
        }

        Ok(Some((before, after)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        crm::customers::{CreateCustomerInput, CustomerRepo, NewServiceLocationInput},
        platform::branches::{BranchRepo, CreateBranchInput},
    };
    use std::str::FromStr;
    use telcore_core::{validate_customer_identity, BranchCode, CustomerCode, CustomerType};

    #[sqlx::test(migrations = "./migrations")]
    async fn subscription_lifecycle_records_history_and_rejects_illegal_transitions(pool: PgPool) {
        let branch = BranchRepo::create(
            &pool,
            CreateBranchInput {
                code: BranchCode::parse("MDN-CAT").expect("code"),
                name: "Cabang Catalog".to_string(),
                region: None,
                address: None,
            },
        )
        .await
        .expect("branch");

        let mut tx = pool.begin().await.expect("tx");
        let cust = CustomerRepo::create_in_tx(
            &mut tx,
            CreateCustomerInput {
                customer_code: CustomerCode::parse("CUST-CAT-01").expect("code"),
                identity: validate_customer_identity(
                    CustomerType::Residential,
                    None,
                    Some("1271012345678999"),
                    None,
                )
                .expect("id"),
                full_name: "Andi Pratama".to_string(),
                phone: "081277778888".to_string(),
                email: None,
                billing_address: "Jl. Karya No. 1".to_string(),
                technical_contact: None,
                finance_contact: None,
            },
        )
        .await
        .expect("customer");

        let loc = CustomerRepo::add_service_location_in_tx(
            &mut tx,
            NewServiceLocationInput {
                customer_id: cust.id,
                branch_id: branch.id,
                site_label: "Rumah Utama".to_string(),
                installation_address: "Jl. Karya No. 1".to_string(),
                site_contact: None,
            },
        )
        .await
        .expect("loc");

        let pkg = CatalogRepo::create_package_in_tx(
            &mut tx,
            CreatePackageInput {
                code: CatalogCode::parse("HOME-100M").expect("code"),
                name: "Home Fiber 100 Mbps".to_string(),
                download_mbps: 100,
                upload_mbps: 50,
                burst_ratio: Some("120M/60M".to_string()),
                fup_gb: None,
                currency: "IDR".to_string(),
                otc_amount: Decimal::from_str("250000.0000").expect("otc"),
                mrc_amount: Decimal::from_str("350000.0000").expect("mrc"),
                sla_tier: SlaTier::Silver,
                radius_profile: "pppoe-home-100m".to_string(),
            },
        )
        .await
        .expect("pkg");

        let addon = CatalogRepo::create_addon_in_tx(
            &mut tx,
            CreateAddonInput {
                code: CatalogCode::parse("ADD-STATIC-IP").expect("code"),
                name: "Static Public IPv4".to_string(),
                addon_kind: AddonKind::StaticPublicIp,
                currency: "IDR".to_string(),
                otc_amount: Decimal::ZERO,
                mrc_amount: Decimal::from_str("100000.0000").expect("mrc"),
            },
        )
        .await
        .expect("addon");

        let sub = CatalogRepo::create_subscription_in_tx(
            &mut tx,
            CreateSubscriptionInput {
                subscription_code: CatalogCode::parse("SUB-2026-0001").expect("code"),
                customer_id: cust.id,
                service_location_id: loc.id,
                package_id: pkg.id,
                discount_amount: Decimal::ZERO,
                effective_date: Utc::now(),
                addons: vec![(addon.id, 1)],
                changed_by: None,
                request_id: "trace-sub-init".to_string(),
            },
        )
        .await
        .expect("sub");

        // Illegal jump Draft -> Active must be rejected
        let illegal = CatalogRepo::transition_subscription_in_tx(
            &mut tx,
            TransitionSubscriptionInput {
                subscription_id: sub.id,
                target_status: SubscriptionStatus::Active,
                effective_date: Utc::now(),
                reason: Some("skip survey".to_string()),
                changed_by: None,
                request_id: "trace-sub-illegal".to_string(),
            },
        )
        .await;
        assert!(matches!(illegal, Err(DbError::Validation(_))));

        // Legal progression: Draft -> Survey -> PendingInstall -> Active -> Suspended -> Terminated
        for next in [
            SubscriptionStatus::Survey,
            SubscriptionStatus::PendingInstall,
            SubscriptionStatus::Active,
            SubscriptionStatus::Suspended,
            SubscriptionStatus::Terminated,
        ] {
            CatalogRepo::transition_subscription_in_tx(
                &mut tx,
                TransitionSubscriptionInput {
                    subscription_id: sub.id,
                    target_status: next,
                    effective_date: Utc::now(),
                    reason: Some(format!("move to {}", next.as_str())),
                    changed_by: None,
                    request_id: format!("trace-sub-{}", next.as_str()),
                },
            )
            .await
            .expect("legal transition")
            .expect("exists");
        }
        tx.commit().await.expect("commit");

        let detail = CatalogRepo::get_subscription_detail(&pool, sub.id)
            .await
            .expect("detail")
            .expect("exists");
        assert_eq!(detail.subscription.status, "terminated");
        assert_eq!(detail.addons.len(), 1);
        assert_eq!(detail.status_history.len(), 6); // initial draft + 5 transitions
    }
}
