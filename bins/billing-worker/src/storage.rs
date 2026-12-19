use futures::future::BoxFuture;
use std::path::PathBuf;
use telcore_core::validate_storage_key;
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Error)]
pub enum StorageError {
    #[error("invalid storage key: {0}")]
    InvalidKey(String),
    #[error("object storage I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("object storage backend error: {0}")]
    Backend(String),
}

pub trait ObjectStorage: Send + Sync {
    fn put_object<'a>(
        &'a self,
        key: &'a str,
        content_type: &'a str,
        bytes: &'a [u8],
    ) -> BoxFuture<'a, Result<String, StorageError>>;

    fn get_object<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<Vec<u8>, StorageError>>;
}

/// Configuration for S3-compatible / MinIO object storage.
#[derive(Debug, Clone)]
pub struct S3StorageConfig {
    pub endpoint: String,
    pub bucket: String,
    pub region: String,
    pub access_key: String,
    pub secret_key: String,
}

/// Local filesystem object storage adapter (used for local dev & deterministic integration tests).
#[derive(Debug, Clone)]
pub struct LocalFsObjectStorage {
    base_dir: PathBuf,
}

impl LocalFsObjectStorage {
    pub fn new(base_dir: impl Into<PathBuf>) -> Self {
        Self {
            base_dir: base_dir.into(),
        }
    }

    pub fn base_dir(&self) -> &std::path::Path {
        &self.base_dir
    }

    fn resolve_path(&self, key: &str) -> Result<PathBuf, StorageError> {
        let clean =
            validate_storage_key(key).map_err(|e| StorageError::InvalidKey(e.to_string()))?;
        Ok(self.base_dir.join(clean))
    }
}

impl ObjectStorage for LocalFsObjectStorage {
    fn put_object<'a>(
        &'a self,
        key: &'a str,
        _content_type: &'a str,
        bytes: &'a [u8],
    ) -> BoxFuture<'a, Result<String, StorageError>> {
        Box::pin(async move {
            let dest = self.resolve_path(key)?;
            if let Some(parent) = dest.parent() {
                tokio::fs::create_dir_all(parent).await?;
            }
            let tmp_name = format!(".tmp-{}", Uuid::new_v4());
            let tmp_path = dest.with_file_name(tmp_name);
            tokio::fs::write(&tmp_path, bytes).await?;
            tokio::fs::rename(&tmp_path, &dest).await?;
            Ok(key.to_string())
        })
    }

    fn get_object<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<Vec<u8>, StorageError>> {
        Box::pin(async move {
            let path = self.resolve_path(key)?;
            let data = tokio::fs::read(&path).await?;
            Ok(data)
        })
    }
}
