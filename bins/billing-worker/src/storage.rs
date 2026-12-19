use futures::future::BoxFuture;
use std::path::PathBuf;
use thiserror::Error;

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
}

impl ObjectStorage for LocalFsObjectStorage {
    fn put_object<'a>(
        &'a self,
        _key: &'a str,
        _content_type: &'a str,
        _bytes: &'a [u8],
    ) -> BoxFuture<'a, Result<String, StorageError>> {
        Box::pin(async move { todo!("implement LocalFsObjectStorage::put_object for Issue #8") })
    }

    fn get_object<'a>(&'a self, _key: &'a str) -> BoxFuture<'a, Result<Vec<u8>, StorageError>> {
        Box::pin(async move { todo!("implement LocalFsObjectStorage::get_object for Issue #8") })
    }
}
