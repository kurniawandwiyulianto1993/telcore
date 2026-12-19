use serde::{Deserialize, Serialize};
use std::fmt;
use thiserror::Error;
use uuid::Uuid;

pub const TRACE_ID_HEADER: &str = "x-trace-id";

#[derive(Debug, Error, PartialEq, Eq)]
pub enum TraceError {
    #[error("trace_id cannot be empty")]
    EmptyTraceId,
    #[error("idempotency_key cannot be empty")]
    EmptyIdempotencyKey,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TraceId(String);

impl TraceId {
    pub fn new() -> Self {
        Self(Uuid::new_v4().to_string())
    }

    pub fn parse(raw: &str) -> Result<Self, TraceError> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(TraceError::EmptyTraceId);
        }
        Ok(Self(trimmed.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Default for TraceId {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Display for TraceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct IdempotencyKey(String);

impl IdempotencyKey {
    pub fn parse(raw: &str) -> Result<Self, TraceError> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(TraceError::EmptyIdempotencyKey);
        }
        Ok(Self(trimmed.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for IdempotencyKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_unique_non_empty_trace_ids() {
        let a = TraceId::new();
        let b = TraceId::new();
        assert!(!a.as_str().is_empty());
        assert_ne!(a, b);
    }

    #[test]
    fn parses_and_trims_valid_trace_id_and_rejects_blank() {
        let parsed = TraceId::parse("  req-12345  ").expect("valid trace id");
        assert_eq!(parsed.as_str(), "req-12345");
        assert!(matches!(
            TraceId::parse("   "),
            Err(TraceError::EmptyTraceId)
        ));
    }

    #[test]
    fn validates_idempotency_key() {
        let key = IdempotencyKey::parse("inv-2026-12-0001").expect("valid key");
        assert_eq!(key.as_str(), "inv-2026-12-0001");
        assert!(matches!(
            IdempotencyKey::parse(""),
            Err(TraceError::EmptyIdempotencyKey)
        ));
    }
}
