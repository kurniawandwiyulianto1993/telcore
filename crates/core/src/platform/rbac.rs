use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoleSlug {
    SuperAdmin,
    SalesCs,
    FinanceBilling,
    NocEngineer,
    FieldTechnician,
    WarehouseProcurement,
    Auditor,
}

impl RoleSlug {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::SuperAdmin => "super_admin",
            Self::SalesCs => "sales_cs",
            Self::FinanceBilling => "finance_billing",
            Self::NocEngineer => "noc_engineer",
            Self::FieldTechnician => "field_technician",
            Self::WarehouseProcurement => "warehouse_procurement",
            Self::Auditor => "auditor",
        }
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum AuthzError {
    #[error("missing required permission: {0}")]
    MissingPermission(String),
    #[error("access denied for branch {0}")]
    BranchScopeDenied(Uuid),
}

/// Authenticated user context with granular `resource:action` permissions and branch scope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthContext {
    pub user_id: Uuid,
    pub session_id: Uuid,
    pub username: String,
    pub roles: Vec<String>,
    pub permissions: BTreeSet<String>,
    pub branch_ids: Vec<Uuid>,
    pub all_branches: bool,
}

impl AuthContext {
    pub fn has_permission(&self, permission: &str) -> bool {
        self.permissions.contains(permission)
    }

    pub fn can_access_branch(&self, branch_id: Uuid) -> bool {
        self.all_branches || self.branch_ids.contains(&branch_id)
    }

    pub fn authorize(
        &self,
        required_permission: &str,
        target_branch: Option<Uuid>,
    ) -> Result<(), AuthzError> {
        if !self.has_permission(required_permission) {
            return Err(AuthzError::MissingPermission(
                required_permission.to_string(),
            ));
        }

        if let Some(branch_id) = target_branch {
            if !self.can_access_branch(branch_id) {
                return Err(AuthzError::BranchScopeDenied(branch_id));
            }
        }

        Ok(())
    }
}

/// Returns `true` if a `resource:action` permission is a mutating/non-read permission.
pub fn is_write_permission(permission: &str) -> bool {
    !permission.ends_with(":read")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_context(perms: &[&str], branch_ids: Vec<Uuid>, all_branches: bool) -> AuthContext {
        AuthContext {
            user_id: Uuid::new_v4(),
            session_id: Uuid::new_v4(),
            username: "tester".to_string(),
            roles: vec!["finance_billing".to_string()],
            permissions: perms.iter().map(|s| (*s).to_string()).collect(),
            branch_ids,
            all_branches,
        }
    }

    #[test]
    fn authorize_enforces_granular_permission_and_branch_scope() {
        let allowed_branch = Uuid::new_v4();
        let other_branch = Uuid::new_v4();
        let ctx = sample_context(
            &["invoice:void", "branch:read"],
            vec![allowed_branch],
            false,
        );

        assert!(ctx.authorize("invoice:void", Some(allowed_branch)).is_ok());
        assert!(matches!(
            ctx.authorize("network:coa_execute", Some(allowed_branch)),
            Err(AuthzError::MissingPermission(_))
        ));
        assert!(matches!(
            ctx.authorize("invoice:void", Some(other_branch)),
            Err(AuthzError::BranchScopeDenied(id)) if id == other_branch
        ));
    }

    #[test]
    fn all_branches_flag_allows_any_branch_when_permission_matches() {
        let ctx = sample_context(&["branch:write"], vec![], true);
        assert!(ctx.authorize("branch:write", Some(Uuid::new_v4())).is_ok());
    }

    #[test]
    fn is_write_permission_distinguishes_read_only_from_mutations() {
        assert!(!is_write_permission("branch:read"));
        assert!(!is_write_permission("audit:read"));
        assert!(is_write_permission("branch:write"));
        assert!(is_write_permission("invoice:void"));
        assert!(is_write_permission("network:coa_execute"));
        assert!(is_write_permission("cpe:transfer"));
    }
}
