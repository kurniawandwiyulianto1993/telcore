use crate::DbError;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use telcore_core::BranchCode;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BranchRecord {
    pub id: Uuid,
    pub code: String,
    pub name: String,
    pub region: Option<String>,
    pub address: Option<String>,
    pub is_active: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct CreateBranchInput {
    pub code: BranchCode,
    pub name: String,
    pub region: Option<String>,
    pub address: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct UpdateBranchInput {
    pub code: Option<BranchCode>,
    pub name: Option<String>,
    pub region: Option<Option<String>>,
    pub address: Option<Option<String>>,
    pub is_active: Option<bool>,
}

pub struct BranchRepo;

impl BranchRepo {
    pub async fn create(_pool: &PgPool, _input: CreateBranchInput) -> Result<BranchRecord, DbError> {
        todo!("implement BranchRepo::create")
    }

    pub async fn get_by_id(_pool: &PgPool, _id: Uuid) -> Result<Option<BranchRecord>, DbError> {
        todo!("implement BranchRepo::get_by_id")
    }

    pub async fn list(
        _pool: &PgPool,
        _active_only: Option<bool>,
    ) -> Result<Vec<BranchRecord>, DbError> {
        todo!("implement BranchRepo::list")
    }

    pub async fn update(
        _pool: &PgPool,
        _id: Uuid,
        _input: UpdateBranchInput,
    ) -> Result<Option<BranchRecord>, DbError> {
        todo!("implement BranchRepo::update")
    }

    pub async fn set_active(
        _pool: &PgPool,
        _id: Uuid,
        _is_active: bool,
    ) -> Result<Option<BranchRecord>, DbError> {
        todo!("implement BranchRepo::set_active")
    }

    pub async fn delete(_pool: &PgPool, _id: Uuid) -> Result<bool, DbError> {
        todo!("implement BranchRepo::delete")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[sqlx::test(migrations = "./migrations")]
    async fn branch_crud_enforces_unique_code_and_active_status(pool: PgPool) {
        let created = BranchRepo::create(
            &pool,
            CreateBranchInput {
                code: BranchCode::parse("mdn-01").expect("code"),
                name: "POP Medan Maimun".to_string(),
                region: Some("Sumatera Utara".to_string()),
                address: Some("Jl. Brigjen Katamso No. 1".to_string()),
            },
        )
        .await
        .expect("create branch");

        assert_eq!(created.code, "MDN-01");
        assert!(created.is_active);

        // Duplicate code must fail with Conflict
        let dup = BranchRepo::create(
            &pool,
            CreateBranchInput {
                code: BranchCode::parse("MDN-01").expect("dup code"),
                name: "Duplicate Branch".to_string(),
                region: None,
                address: None,
            },
        )
        .await;
        assert!(matches!(dup, Err(DbError::Conflict(_))));

        // Deactivate and verify active_only filtering
        let deactivated = BranchRepo::set_active(&pool, created.id, false)
            .await
            .expect("deactivate")
            .expect("branch exists");
        assert!(!deactivated.is_active);

        let active_list = BranchRepo::list(&pool, Some(true))
            .await
            .expect("list active");
        assert!(active_list.is_empty());

        let inactive_list = BranchRepo::list(&pool, Some(false))
            .await
            .expect("list inactive");
        assert_eq!(inactive_list.len(), 1);
        assert_eq!(inactive_list[0].id, created.id);

        // Update name and re-activate
        let updated = BranchRepo::update(
            &pool,
            created.id,
            UpdateBranchInput {
                name: Some("POP Medan Pusat".to_string()),
                is_active: Some(true),
                ..Default::default()
            },
        )
        .await
        .expect("update")
        .expect("branch exists");
        assert_eq!(updated.name, "POP Medan Pusat");
        assert!(updated.is_active);

        // Delete
        let deleted = BranchRepo::delete(&pool, created.id)
            .await
            .expect("delete");
        assert!(deleted);
        assert!(BranchRepo::get_by_id(&pool, created.id)
            .await
            .expect("get")
            .is_none());
    }
}
