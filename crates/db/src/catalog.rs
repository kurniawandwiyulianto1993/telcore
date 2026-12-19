use crate::DbError;
use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Postgres, Transaction};
use telcore_core::{AddonKind, CatalogCode, SlaTier, SubscriptionStatus};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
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

pub struct CatalogRepo;

impl CatalogRepo {
    pub async fn create_package_in_tx(
        _tx: &mut Transaction<'_, Postgres>,
        _input: CreatePackageInput,
    ) -> Result<ServicePackageRecord, DbError> {
        todo!("implement CatalogRepo::create_package_in_tx")
    }

    pub async fn find_package_for_update_in_tx(
        _tx: &mut Transaction<'_, Postgres>,
        _id: Uuid,
    ) -> Result<Option<ServicePackageRecord>, DbError> {
        todo!("implement CatalogRepo::find_package_for_update_in_tx")
    }

    pub async fn update_package_in_tx(
        _tx: &mut Transaction<'_, Postgres>,
        _id: Uuid,
        _input: UpdatePackageInput,
    ) -> Result<Option<ServicePackageRecord>, DbError> {
        todo!("implement CatalogRepo::update_package_in_tx")
    }

    pub async fn list_packages(
        _pool: &PgPool,
        _only_active: Option<bool>,
    ) -> Result<Vec<ServicePackageRecord>, DbError> {
        todo!("implement CatalogRepo::list_packages")
    }

    pub async fn create_addon_in_tx(
        _tx: &mut Transaction<'_, Postgres>,
        _input: CreateAddonInput,
    ) -> Result<ServiceAddonRecord, DbError> {
        todo!("implement CatalogRepo::create_addon_in_tx")
    }

    pub async fn list_addons(_pool: &PgPool) -> Result<Vec<ServiceAddonRecord>, DbError> {
        todo!("implement CatalogRepo::list_addons")
    }

    pub async fn create_subscription_in_tx(
        _tx: &mut Transaction<'_, Postgres>,
        _input: CreateSubscriptionInput,
    ) -> Result<SubscriptionRecord, DbError> {
        todo!("implement CatalogRepo::create_subscription_in_tx")
    }

    pub async fn get_subscription_detail(
        _pool: &PgPool,
        _id: Uuid,
    ) -> Result<Option<SubscriptionDetail>, DbError> {
        todo!("implement CatalogRepo::get_subscription_detail")
    }

    pub async fn transition_subscription_in_tx(
        _tx: &mut Transaction<'_, Postgres>,
        _input: TransitionSubscriptionInput,
    ) -> Result<Option<(SubscriptionRecord, SubscriptionRecord)>, DbError> {
        todo!("implement CatalogRepo::transition_subscription_in_tx")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        branches::{BranchRepo, CreateBranchInput},
        customers::{CreateCustomerInput, CustomerRepo, NewServiceLocationInput},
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
