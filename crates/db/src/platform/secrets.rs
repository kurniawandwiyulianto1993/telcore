use crate::DbError;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use telcore_core::{
    EncryptedPayload, MasterKey, SecretCipher, SecretError, SecretKind, SecretString,
    AES_GCM_NONCE_LEN,
};
use uuid::Uuid;

pub const MASTER_KEY_ENV: &str = "TELCORE_SECRET_MASTER_KEY";
pub const MASTER_KEY_FILE_ENV: &str = "TELCORE_SECRET_MASTER_KEY_FILE";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SecretMetadata {
    pub id: Uuid,
    pub branch_id: Option<Uuid>,
    pub name: String,
    pub kind: String,
    pub key_version: i16,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Loads the 256-bit master key from `TELCORE_SECRET_MASTER_KEY` or `TELCORE_SECRET_MASTER_KEY_FILE`.
pub fn load_master_key_from_env() -> Result<MasterKey, DbError> {
    if let Ok(raw) = std::env::var(MASTER_KEY_ENV) {
        if !raw.trim().is_empty() {
            return Ok(MasterKey::parse(&raw)?);
        }
    }

    if let Ok(path) = std::env::var(MASTER_KEY_FILE_ENV) {
        let content = std::fs::read_to_string(&path).map_err(|_| DbError::InvalidConfig {
            key: MASTER_KEY_FILE_ENV,
            value: path,
        })?;
        return Ok(MasterKey::parse(&content)?);
    }

    Err(DbError::MissingEnv(MASTER_KEY_ENV))
}

fn build_aad(branch_id: Option<Uuid>, name: &str, kind: &str) -> Vec<u8> {
    let branch_part = branch_id
        .map(|id| id.to_string())
        .unwrap_or_else(|| "global".to_string());
    format!("telcore:secret:v1:{branch_part}:{kind}:{name}").into_bytes()
}

#[derive(Clone)]
pub struct EncryptedSecretStore {
    pool: PgPool,
    cipher: SecretCipher,
}

impl EncryptedSecretStore {
    pub fn new(pool: PgPool, master_key: MasterKey) -> Self {
        Self {
            pool,
            cipher: SecretCipher::new(master_key),
        }
    }

    pub async fn put_secret(
        &self,
        branch_id: Option<Uuid>,
        name: &str,
        kind: SecretKind,
        plaintext: &SecretString,
    ) -> Result<SecretMetadata, DbError> {
        let trimmed_name = name.trim();
        if trimmed_name.is_empty() || trimmed_name.chars().count() > 120 {
            return Err(DbError::Validation(
                "secret name must be 1..=120 characters".to_string(),
            ));
        }

        let aad = build_aad(branch_id, trimmed_name, kind.as_str());
        let encrypted = self.cipher.encrypt_random(plaintext, &aad)?;

        let meta = sqlx::query_as!(
            SecretMetadata,
            r#"
            INSERT INTO encrypted_secrets (branch_id, name, kind, ciphertext, nonce, key_version)
            VALUES ($1, $2, $3, $4, $5, 1)
            RETURNING id, branch_id, name, kind, key_version, created_at, updated_at
            "#,
            branch_id,
            trimmed_name,
            kind.as_str(),
            encrypted.ciphertext,
            encrypted.nonce.as_slice(),
        )
        .fetch_one(&self.pool)
        .await
        .map_err(|err| {
            if let sqlx::Error::Database(ref db_err) = err {
                if db_err.code().as_deref() == Some("23505") {
                    return DbError::Conflict("secret name already exists in scope".to_string());
                }
            }
            DbError::Sqlx(err)
        })?;

        Ok(meta)
    }

    pub async fn get_secret(&self, id: Uuid) -> Result<Option<SecretString>, DbError> {
        let row = sqlx::query!(
            r#"
            SELECT branch_id, name, kind, ciphertext, nonce
            FROM encrypted_secrets
            WHERE id = $1
            "#,
            id,
        )
        .fetch_optional(&self.pool)
        .await?;

        let Some(row) = row else {
            return Ok(None);
        };

        let nonce: [u8; AES_GCM_NONCE_LEN] = row
            .nonce
            .try_into()
            .map_err(|_| SecretError::InvalidNonce)?;
        let aad = build_aad(row.branch_id, &row.name, &row.kind);
        let payload = EncryptedPayload {
            ciphertext: row.ciphertext,
            nonce,
        };
        let plaintext = self.cipher.decrypt(&payload, &aad)?;
        Ok(Some(plaintext))
    }

    pub async fn list_metadata(
        &self,
        branch_id: Option<Uuid>,
    ) -> Result<Vec<SecretMetadata>, DbError> {
        let items = match branch_id {
            Some(bid) => {
                sqlx::query_as!(
                    SecretMetadata,
                    r#"
                    SELECT id, branch_id, name, kind, key_version, created_at, updated_at
                    FROM encrypted_secrets
                    WHERE branch_id = $1
                    ORDER BY name ASC
                    "#,
                    bid,
                )
                .fetch_all(&self.pool)
                .await?
            }
            None => {
                sqlx::query_as!(
                    SecretMetadata,
                    r#"
                    SELECT id, branch_id, name, kind, key_version, created_at, updated_at
                    FROM encrypted_secrets
                    ORDER BY name ASC
                    "#,
                )
                .fetch_all(&self.pool)
                .await?
            }
        };
        Ok(items)
    }

    pub async fn delete_secret(&self, id: Uuid) -> Result<bool, DbError> {
        let res = sqlx::query!(r#"DELETE FROM encrypted_secrets WHERE id = $1"#, id)
            .execute(&self.pool)
            .await?;
        Ok(res.rows_affected() > 0)
    }
}
