use crate::DbError;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Postgres, Transaction};
use telcore_core::{validate_branch_name, BranchCode};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, utoipa::ToSchema)]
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

fn map_pg_error(err: sqlx::Error) -> DbError {
    if let sqlx::Error::Database(ref db_err) = err {
        match db_err.code().as_deref() {
            Some("23505") => return DbError::Conflict("branch code already exists".to_string()),
            Some("23503") => {
                return DbError::Conflict(
                    "branch is still referenced by existing records".to_string(),
                )
            }
            _ => {}
        }
    }
    DbError::Sqlx(err)
}

pub struct BranchRepo;

impl BranchRepo {
    pub async fn create_in_tx(
        tx: &mut Transaction<'_, Postgres>,
        input: CreateBranchInput,
    ) -> Result<BranchRecord, DbError> {
        let name = validate_branch_name(&input.name)
            .map_err(|err| DbError::Validation(err.to_string()))?;

        sqlx::query_as!(
            BranchRecord,
            r#"
            INSERT INTO branches (code, name, region, address)
            VALUES ($1, $2, $3, $4)
            RETURNING id, code, name, region, address, is_active, created_at, updated_at
            "#,
            input.code.as_str(),
            name,
            input.region,
            input.address,
        )
        .fetch_one(&mut **tx)
        .await
        .map_err(map_pg_error)
    }

    pub async fn create(pool: &PgPool, input: CreateBranchInput) -> Result<BranchRecord, DbError> {
        let mut tx = pool.begin().await?;
        let created = Self::create_in_tx(&mut tx, input).await?;
        tx.commit().await?;
        Ok(created)
    }

    pub async fn get_by_id(pool: &PgPool, id: Uuid) -> Result<Option<BranchRecord>, DbError> {
        let record = sqlx::query_as!(
            BranchRecord,
            r#"
            SELECT id, code, name, region, address, is_active, created_at, updated_at
            FROM branches
            WHERE id = $1
            "#,
            id,
        )
        .fetch_optional(pool)
        .await?;
        Ok(record)
    }

    pub async fn list(
        pool: &PgPool,
        active_only: Option<bool>,
    ) -> Result<Vec<BranchRecord>, DbError> {
        let records = match active_only {
            Some(is_active) => {
                sqlx::query_as!(
                    BranchRecord,
                    r#"
                    SELECT id, code, name, region, address, is_active, created_at, updated_at
                    FROM branches
                    WHERE is_active = $1
                    ORDER BY code ASC
                    "#,
                    is_active,
                )
                .fetch_all(pool)
                .await?
            }
            None => {
                sqlx::query_as!(
                    BranchRecord,
                    r#"
                    SELECT id, code, name, region, address, is_active, created_at, updated_at
                    FROM branches
                    ORDER BY code ASC
                    "#,
                )
                .fetch_all(pool)
                .await?
            }
        };
        Ok(records)
    }

    pub async fn update(
        pool: &PgPool,
        id: Uuid,
        input: UpdateBranchInput,
    ) -> Result<Option<BranchRecord>, DbError> {
        let Some(existing) = Self::get_by_id(pool, id).await? else {
            return Ok(None);
        };

        let code = input
            .code
            .map(|c| c.as_str().to_string())
            .unwrap_or(existing.code);
        let name = match input.name {
            Some(raw) => {
                validate_branch_name(&raw).map_err(|err| DbError::Validation(err.to_string()))?
            }
            None => existing.name,
        };
        let region = input.region.unwrap_or(existing.region);
        let address = input.address.unwrap_or(existing.address);
        let is_active = input.is_active.unwrap_or(existing.is_active);

        let updated = sqlx::query_as!(
            BranchRecord,
            r#"
            UPDATE branches
            SET code = $2,
                name = $3,
                region = $4,
                address = $5,
                is_active = $6,
                updated_at = NOW()
            WHERE id = $1
            RETURNING id, code, name, region, address, is_active, created_at, updated_at
            "#,
            id,
            code,
            name,
            region,
            address,
            is_active,
        )
        .fetch_optional(pool)
        .await
        .map_err(map_pg_error)?;

        Ok(updated)
    }

    pub async fn set_active(
        pool: &PgPool,
        id: Uuid,
        is_active: bool,
    ) -> Result<Option<BranchRecord>, DbError> {
        let updated = sqlx::query_as!(
            BranchRecord,
            r#"
            UPDATE branches
            SET is_active = $2, updated_at = NOW()
            WHERE id = $1
            RETURNING id, code, name, region, address, is_active, created_at, updated_at
            "#,
            id,
            is_active,
        )
        .fetch_optional(pool)
        .await?;
        Ok(updated)
    }

    pub async fn delete(pool: &PgPool, id: Uuid) -> Result<bool, DbError> {
        let result = sqlx::query!(r#"DELETE FROM branches WHERE id = $1"#, id)
            .execute(pool)
            .await
            .map_err(map_pg_error)?;
        Ok(result.rows_affected() > 0)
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
        let deleted = BranchRepo::delete(&pool, created.id).await.expect("delete");
        assert!(deleted);
        assert!(BranchRepo::get_by_id(&pool, created.id)
            .await
            .expect("get")
            .is_none());
    }
}

#[cfg(test)]
mod fk_tests {
    use super::*;
    use crate::platform::secrets::EncryptedSecretStore;
    use telcore_core::{MasterKey, SecretKind, SecretString};

    #[sqlx::test(migrations = "./migrations")]
    async fn deleting_branch_with_referenced_secret_returns_conflict(pool: PgPool) {
        let branch = BranchRepo::create(
            &pool,
            CreateBranchInput {
                code: BranchCode::parse("POP-FK").expect("code"),
                name: "POP With Secret".to_string(),
                region: None,
                address: None,
            },
        )
        .await
        .expect("create branch");

        let key =
            MasterKey::parse("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
                .expect("key");
        let store = EncryptedSecretStore::new(pool.clone(), key);
        store
            .put_secret(
                Some(branch.id),
                "radius-fk-test",
                SecretKind::RadiusSecret,
                &SecretString::new("secret-value").expect("secret"),
            )
            .await
            .expect("put secret");

        let res = BranchRepo::delete(&pool, branch.id).await;
        assert!(
            matches!(res, Err(DbError::Conflict(_))),
            "expected DbError::Conflict on FK violation (23503), got: {res:?}"
        );
    }
}
