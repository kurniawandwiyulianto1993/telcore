use crate::DbError;
use chrono::{DateTime, Utc};
use sqlx::PgPool;
use telcore_core::AuthContext;
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct UserRecord {
    pub id: Uuid,
    pub username: String,
    pub email: String,
    pub password_hash: String,
    pub full_name: String,
    pub is_active: bool,
    pub all_branches: bool,
}

#[derive(Debug, Clone)]
pub struct CreateUserInput {
    pub username: String,
    pub email: String,
    pub password_hash: String,
    pub full_name: String,
    pub role_slugs: Vec<String>,
    pub branch_ids: Vec<Uuid>,
    pub all_branches: bool,
}

#[derive(Debug, Clone)]
pub struct SessionRecord {
    pub session_id: Uuid,
    pub family_id: Uuid,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RefreshRotationOutcome {
    Rotated {
        session_id: Uuid,
        user_id: Uuid,
        family_id: Uuid,
    },
    TokenReuseDetected {
        family_id: Uuid,
        user_id: Uuid,
    },
    InvalidOrExpired,
}

pub struct AuthRepo;

impl AuthRepo {
    pub async fn create_user(
        _pool: &PgPool,
        _input: CreateUserInput,
    ) -> Result<UserRecord, DbError> {
        todo!("implement AuthRepo::create_user")
    }

    pub async fn find_by_identifier(
        _pool: &PgPool,
        _identifier: &str,
    ) -> Result<Option<UserRecord>, DbError> {
        todo!("implement AuthRepo::find_by_identifier")
    }

    pub async fn load_auth_context(
        _pool: &PgPool,
        _user_id: Uuid,
        _session_id: Uuid,
    ) -> Result<Option<AuthContext>, DbError> {
        todo!("implement AuthRepo::load_auth_context")
    }

    pub async fn create_session(
        _pool: &PgPool,
        _user_id: Uuid,
        _refresh_token_hash: &str,
        _expires_at: DateTime<Utc>,
        _ip_address: Option<&str>,
        _user_agent: Option<&str>,
    ) -> Result<SessionRecord, DbError> {
        todo!("implement AuthRepo::create_session")
    }

    pub async fn rotate_refresh_token(
        _pool: &PgPool,
        _old_token_hash: &str,
        _new_token_hash: &str,
        _new_expires_at: DateTime<Utc>,
    ) -> Result<RefreshRotationOutcome, DbError> {
        todo!("implement AuthRepo::rotate_refresh_token with theft/reuse detection")
    }

    pub async fn is_session_active(
        _pool: &PgPool,
        _session_id: Uuid,
    ) -> Result<bool, DbError> {
        todo!("implement AuthRepo::is_session_active")
    }

    pub async fn revoke_session(
        _pool: &PgPool,
        _session_id: Uuid,
        _reason: &str,
    ) -> Result<bool, DbError> {
        todo!("implement AuthRepo::revoke_session")
    }

    pub async fn force_logout_user(
        _pool: &PgPool,
        _user_id: Uuid,
        _reason: &str,
    ) -> Result<u64, DbError> {
        todo!("implement AuthRepo::force_logout_user")
    }

    pub async fn list_role_slugs(_pool: &PgPool) -> Result<Vec<String>, DbError> {
        todo!("implement AuthRepo::list_role_slugs")
    }

    pub async fn list_role_permissions(
        _pool: &PgPool,
        _role_slug: &str,
    ) -> Result<Vec<String>, DbError> {
        todo!("implement AuthRepo::list_role_permissions")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;
    use telcore_core::{
        generate_refresh_token, hash_password, hash_refresh_token, is_write_permission,
        SecretString,
    };

    #[sqlx::test(migrations = "./migrations")]
    async fn seeded_roles_exist_and_auditor_has_zero_write_permissions(pool: PgPool) {
        let roles = AuthRepo::list_role_slugs(&pool)
            .await
            .expect("list role slugs");
        for expected in [
            "super_admin",
            "sales_cs",
            "finance_billing",
            "noc_engineer",
            "field_technician",
            "warehouse_procurement",
            "auditor",
        ] {
            assert!(
                roles.iter().any(|r| r == expected),
                "missing seeded role: {expected}"
            );
        }

        let auditor_perms = AuthRepo::list_role_permissions(&pool, "auditor")
            .await
            .expect("auditor permissions");
        assert!(!auditor_perms.is_empty(), "auditor should have read permissions");
        for perm in &auditor_perms {
            assert!(
                !is_write_permission(perm),
                "auditor must have ZERO write permissions, found: {perm}"
            );
        }
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn refresh_token_reuse_revokes_entire_session_chain_and_force_logout_works(pool: PgPool) {
        let pw_hash = hash_password(&SecretString::new("StrongPass!2026").expect("pw"))
            .expect("hash password");
        let user = AuthRepo::create_user(
            &pool,
            CreateUserInput {
                username: "finance.lead".to_string(),
                email: "finance@telcore.id".to_string(),
                password_hash: pw_hash,
                full_name: "Finance Lead".to_string(),
                role_slugs: vec!["finance_billing".to_string()],
                branch_ids: vec![],
                all_branches: true,
            },
        )
        .await
        .expect("create user");

        let t1 = generate_refresh_token();
        let h1 = hash_refresh_token(&t1);
        let exp = Utc::now() + Duration::days(7);

        let sess = AuthRepo::create_session(&pool, user.id, &h1, exp, Some("127.0.0.1"), None)
            .await
            .expect("create session");
        assert!(AuthRepo::is_session_active(&pool, sess.session_id)
            .await
            .expect("active"));

        // Normal rotation t1 -> t2
        let t2 = generate_refresh_token();
        let h2 = hash_refresh_token(&t2);
        let outcome = AuthRepo::rotate_refresh_token(&pool, &h1, &h2, exp)
            .await
            .expect("rotate t1->t2");
        assert_eq!(
            outcome,
            RefreshRotationOutcome::Rotated {
                session_id: sess.session_id,
                user_id: user.id,
                family_id: sess.family_id,
            }
        );

        // Reuse old token t1 -> theft detection revokes entire family!
        let t3 = generate_refresh_token();
        let h3 = hash_refresh_token(&t3);
        let reuse = AuthRepo::rotate_refresh_token(&pool, &h1, &h3, exp)
            .await
            .expect("reuse check");
        assert_eq!(
            reuse,
            RefreshRotationOutcome::TokenReuseDetected {
                family_id: sess.family_id,
                user_id: user.id,
            }
        );

        // Session is now revoked AND t2 can no longer be rotated!
        assert!(!AuthRepo::is_session_active(&pool, sess.session_id)
            .await
            .expect("revoked check"));
        let t4 = generate_refresh_token();
        let h4 = hash_refresh_token(&t4);
        let after_revoke = AuthRepo::rotate_refresh_token(&pool, &h2, &h4, exp)
            .await
            .expect("post-revoke rotate");
        assert!(!matches!(
            after_revoke,
            RefreshRotationOutcome::Rotated { .. }
        ));

        // New session + force_logout revokes it
        let t5 = generate_refresh_token();
        let h5 = hash_refresh_token(&t5);
        let sess2 = AuthRepo::create_session(&pool, user.id, &h5, exp, None, None)
            .await
            .expect("session 2");
        let revoked_count = AuthRepo::force_logout_user(&pool, user.id, "admin_force_logout")
            .await
            .expect("force logout");
        assert_eq!(revoked_count, 1);
        assert!(!AuthRepo::is_session_active(&pool, sess2.session_id)
            .await
            .expect("sess2 revoked"));
    }
}
