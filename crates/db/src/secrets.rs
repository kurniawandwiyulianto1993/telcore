use crate::DbError;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use telcore_core::{MasterKey, SecretCipher, SecretKind, SecretString};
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
    todo!("implement load_master_key_from_env")
}

#[derive(Clone)]
pub struct EncryptedSecretStore {
    _pool: PgPool,
    _cipher: SecretCipher,
}

impl EncryptedSecretStore {
    pub fn new(_pool: PgPool, _master_key: MasterKey) -> Self {
        todo!("implement EncryptedSecretStore::new")
    }

    pub async fn put_secret(
        &self,
        _branch_id: Option<Uuid>,
        _name: &str,
        _kind: SecretKind,
        _plaintext: &SecretString,
    ) -> Result<SecretMetadata, DbError> {
        todo!("implement EncryptedSecretStore::put_secret")
    }

    pub async fn get_secret(&self, _id: Uuid) -> Result<Option<SecretString>, DbError> {
        todo!("implement EncryptedSecretStore::get_secret")
    }

    pub async fn list_metadata(
        &self,
        _branch_id: Option<Uuid>,
    ) -> Result<Vec<SecretMetadata>, DbError> {
        todo!("implement EncryptedSecretStore::list_metadata")
    }

    pub async fn delete_secret(&self, _id: Uuid) -> Result<bool, DbError> {
        todo!("implement EncryptedSecretStore::delete_secret")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::branches::{BranchRepo, CreateBranchInput};
    use telcore_core::{BranchCode, AES_GCM_NONCE_LEN};

    fn test_key() -> MasterKey {
        MasterKey::parse("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
            .expect("valid test master key")
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn secrets_are_stored_encrypted_with_nonce_and_roundtrip_cleanly(pool: PgPool) {
        let branch = BranchRepo::create(
            &pool,
            CreateBranchInput {
                code: BranchCode::parse("POP-MDN").expect("code"),
                name: "POP Medan".to_string(),
                region: None,
                address: None,
            },
        )
        .await
        .expect("create branch");

        let store = EncryptedSecretStore::new(pool.clone(), test_key());
        let raw_secret = "freeradius-shared-secret-2026";
        let secret = SecretString::new(raw_secret).expect("secret");

        let meta = store
            .put_secret(
                Some(branch.id),
                "radius-pop-mdn",
                SecretKind::RadiusSecret,
                &secret,
            )
            .await
            .expect("put_secret should succeed");

        assert_eq!(meta.branch_id, Some(branch.id));
        assert_eq!(meta.kind, "radius_secret");

        // Verify raw DB row stores ciphertext + 12-byte nonce and NO plaintext
        let row: (Vec<u8>, Vec<u8>) =
            sqlx::query_as("SELECT ciphertext, nonce FROM encrypted_secrets WHERE id = $1")
                .bind(meta.id)
                .fetch_one(&pool)
                .await
                .expect("raw row query");

        assert_eq!(row.1.len(), AES_GCM_NONCE_LEN);
        assert!(
            !row.0
                .windows(raw_secret.len())
                .any(|w| w == raw_secret.as_bytes()),
            "plaintext secret must never be stored in database"
        );

        // Decrypt round-trip
        let decrypted = store
            .get_secret(meta.id)
            .await
            .expect("get_secret should succeed")
            .expect("secret should exist");
        assert_eq!(decrypted.expose_secret(), raw_secret);

        // Metadata listing omits secret material
        let listed = store
            .list_metadata(Some(branch.id))
            .await
            .expect("list_metadata");
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, meta.id);

        // Delete secret
        assert!(store.delete_secret(meta.id).await.expect("delete"));
        assert!(store.get_secret(meta.id).await.expect("get").is_none());
    }
}
