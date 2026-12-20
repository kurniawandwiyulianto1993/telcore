use serde::{Deserialize, Serialize};
use std::fmt;
use thiserror::Error;

pub const BRANCH_CODE_MIN_LEN: usize = 2;
pub const BRANCH_CODE_MAX_LEN: usize = 32;
pub const BRANCH_NAME_MAX_LEN: usize = 120;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum BranchError {
    #[error("branch code must be 2..=32 ASCII alphanumeric, '-' or '_' characters: {0}")]
    InvalidCode(String),
    #[error("branch name cannot be empty or exceed 120 characters")]
    InvalidName,
}

/// Normalized unique identifier code for a branch / area / POP (e.g. `MDN-01`, `JKT-PUSAT`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct BranchCode(String);

impl BranchCode {
    pub fn parse(raw: &str) -> Result<Self, BranchError> {
        let normalized = raw.trim().to_ascii_uppercase();
        if normalized.len() < BRANCH_CODE_MIN_LEN || normalized.len() > BRANCH_CODE_MAX_LEN {
            return Err(BranchError::InvalidCode(raw.to_string()));
        }
        if !normalized
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(BranchError::InvalidCode(raw.to_string()));
        }
        Ok(Self(normalized))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for BranchCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

pub fn validate_branch_name(raw: &str) -> Result<String, BranchError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().count() > BRANCH_NAME_MAX_LEN {
        return Err(BranchError::InvalidName);
    }
    Ok(trimmed.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn branch_code_normalizes_to_uppercase_and_trims() {
        let code = BranchCode::parse("  mdn-pop_01 ").expect("valid branch code");
        assert_eq!(code.as_str(), "MDN-POP_01");
    }

    #[test]
    fn branch_code_rejects_invalid_length_or_characters() {
        assert!(matches!(
            BranchCode::parse("A"),
            Err(BranchError::InvalidCode(_))
        ));
        assert!(matches!(
            BranchCode::parse("MDN 01"),
            Err(BranchError::InvalidCode(_))
        ));
        assert!(matches!(
            BranchCode::parse("MDN/01"),
            Err(BranchError::InvalidCode(_))
        ));
        assert!(matches!(
            BranchCode::parse(&"A".repeat(33)),
            Err(BranchError::InvalidCode(_))
        ));
    }

    #[test]
    fn branch_name_validation_trims_and_rejects_blank_or_too_long() {
        assert_eq!(
            validate_branch_name("  Cabang Medan Maimun  ").expect("valid name"),
            "Cabang Medan Maimun"
        );
        assert!(matches!(
            validate_branch_name("   "),
            Err(BranchError::InvalidName)
        ));
        assert!(matches!(
            validate_branch_name(&"X".repeat(121)),
            Err(BranchError::InvalidName)
        ));
    }
}
