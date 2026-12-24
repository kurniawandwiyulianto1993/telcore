use crate::DbError;
use chrono::{DateTime, Utc};
use sqlx::PgPool;
use std::collections::BTreeSet;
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

fn map_auth_pg_error(err: sqlx::Error) -> DbError {
    if let sqlx::Error::Database(ref db_err) = err {
        match db_err.code().as_deref() {
            Some("23505") => {
                return DbError::Conflict("username or email already exists".to_string())
            }
            Some("23503") => {
                return DbError::Validation("invalid role or branch reference".to_string())
            }
            _ => {}
        }
    }
    DbError::Sqlx(err)
}

pub struct AuthRepo;

impl AuthRepo {
    pub async fn create_user(pool: &PgPool, input: CreateUserInput) -> Result<UserRecord, DbError> {
        let username = input.username.trim().to_ascii_lowercase();
        let email = input.email.trim().to_ascii_lowercase();
        let full_name = input.full_name.trim().to_string();

        if username.is_empty() || email.is_empty() || full_name.is_empty() {
            return Err(DbError::Validation(
                "username, email, and full_name must not be empty".to_string(),
            ));
        }

        let mut tx = pool.begin().await?;

        let user = sqlx::query_as!(
            UserRecord,
            r#"
            INSERT INTO users (username, email, password_hash, full_name, all_branches)
            VALUES ($1, $2, $3, $4, $5)
            RETURNING id, username, email, password_hash, full_name, is_active, all_branches
            "#,
            username,
            email,
            input.password_hash,
            full_name,
            input.all_branches,
        )
        .fetch_one(&mut *tx)
        .await
        .map_err(map_auth_pg_error)?;

        for slug in &input.role_slugs {
            let role = sqlx::query!(r#"SELECT id FROM roles WHERE slug = $1"#, slug)
                .fetch_optional(&mut *tx)
                .await?;
            let Some(role) = role else {
                return Err(DbError::Validation(format!("unknown role slug: {slug}")));
            };
            sqlx::query!(
                r#"
                INSERT INTO user_roles (user_id, role_id)
                VALUES ($1, $2)
                ON CONFLICT DO NOTHING
                "#,
                user.id,
                role.id,
            )
            .execute(&mut *tx)
            .await
            .map_err(map_auth_pg_error)?;
        }

        for branch_id in &input.branch_ids {
            sqlx::query!(
                r#"
                INSERT INTO user_branches (user_id, branch_id)
                VALUES ($1, $2)
                ON CONFLICT DO NOTHING
                "#,
                user.id,
                branch_id,
            )
            .execute(&mut *tx)
            .await
            .map_err(map_auth_pg_error)?;
        }

        tx.commit().await?;
        Ok(user)
    }

    pub async fn find_by_identifier(
        pool: &PgPool,
        identifier: &str,
    ) -> Result<Option<UserRecord>, DbError> {
        let normalized = identifier.trim().to_ascii_lowercase();
        let user = sqlx::query_as!(
            UserRecord,
            r#"
            SELECT id, username, email, password_hash, full_name, is_active, all_branches
            FROM users
            WHERE LOWER(username) = $1 OR LOWER(email) = $1
            LIMIT 1
            "#,
            normalized,
        )
        .fetch_optional(pool)
        .await?;
        Ok(user)
    }

    pub async fn load_auth_context(
        pool: &PgPool,
        user_id: Uuid,
        session_id: Uuid,
    ) -> Result<Option<AuthContext>, DbError> {
        let user = sqlx::query!(
            r#"
            SELECT id, username, is_active, all_branches
            FROM users
            WHERE id = $1
            "#,
            user_id,
        )
        .fetch_optional(pool)
        .await?;

        let Some(user) = user else {
            return Ok(None);
        };
        if !user.is_active {
            return Ok(None);
        }

        let roles = sqlx::query_scalar!(
            r#"
            SELECT r.slug
            FROM roles r
            INNER JOIN user_roles ur ON ur.role_id = r.id
            WHERE ur.user_id = $1
            ORDER BY r.slug ASC
            "#,
            user_id,
        )
        .fetch_all(pool)
        .await?;

        let perms = sqlx::query_scalar!(
            r#"
            SELECT DISTINCT p.code
            FROM permissions p
            INNER JOIN role_permissions rp ON rp.permission_id = p.id
            INNER JOIN user_roles ur ON ur.role_id = rp.role_id
            WHERE ur.user_id = $1
            ORDER BY p.code ASC
            "#,
            user_id,
        )
        .fetch_all(pool)
        .await?;

        let branch_ids = sqlx::query_scalar!(
            r#"
            SELECT branch_id
            FROM user_branches
            WHERE user_id = $1
            ORDER BY branch_id ASC
            "#,
            user_id,
        )
        .fetch_all(pool)
        .await?;

        Ok(Some(AuthContext {
            user_id: user.id,
            session_id,
            username: user.username,
            roles,
            permissions: perms.into_iter().collect::<BTreeSet<_>>(),
            branch_ids,
            all_branches: user.all_branches,
        }))
    }

    pub async fn create_session(
        pool: &PgPool,
        user_id: Uuid,
        refresh_token_hash: &str,
        expires_at: DateTime<Utc>,
        ip_address: Option<&str>,
        user_agent: Option<&str>,
    ) -> Result<SessionRecord, DbError> {
        let family_id = Uuid::new_v4();
        let mut tx = pool.begin().await?;

        let session_id = sqlx::query_scalar!(
            r#"
            INSERT INTO auth_sessions (user_id, family_id, ip_address, user_agent)
            VALUES ($1, $2, $3, $4)
            RETURNING id
            "#,
            user_id,
            family_id,
            ip_address,
            user_agent,
        )
        .fetch_one(&mut *tx)
        .await?;

        sqlx::query!(
            r#"
            INSERT INTO refresh_tokens (session_id, family_id, token_hash, expires_at)
            VALUES ($1, $2, $3, $4)
            "#,
            session_id,
            family_id,
            refresh_token_hash,
            expires_at,
        )
        .execute(&mut *tx)
        .await?;

        tx.commit().await?;
        Ok(SessionRecord {
            session_id,
            family_id,
        })
    }

    pub async fn rotate_refresh_token(
        pool: &PgPool,
        old_token_hash: &str,
        new_token_hash: &str,
        new_expires_at: DateTime<Utc>,
    ) -> Result<RefreshRotationOutcome, DbError> {
        let mut tx = pool.begin().await?;

        let existing = sqlx::query!(
            r#"
            SELECT
                rt.id,
                rt.session_id,
                rt.family_id,
                rt.expires_at,
                rt.used_at,
                rt.revoked_at,
                s.user_id,
                s.revoked_at AS session_revoked_at
            FROM refresh_tokens rt
            INNER JOIN auth_sessions s ON s.id = rt.session_id
            WHERE rt.token_hash = $1
            FOR UPDATE OF rt, s
            "#,
            old_token_hash,
        )
        .fetch_optional(&mut *tx)
        .await?;

        let Some(row) = existing else {
            tx.rollback().await?;
            return Ok(RefreshRotationOutcome::InvalidOrExpired);
        };

        // Token reuse detection: if token was already used, revoke the ENTIRE family chain!
        if row.used_at.is_some() {
            sqlx::query!(
                r#"
                UPDATE auth_sessions
                SET revoked_at = COALESCE(revoked_at, NOW()),
                    revoke_reason = COALESCE(revoke_reason, 'refresh_token_reuse_detected')
                WHERE family_id = $1
                "#,
                row.family_id,
            )
            .execute(&mut *tx)
            .await?;

            sqlx::query!(
                r#"
                UPDATE refresh_tokens
                SET revoked_at = COALESCE(revoked_at, NOW())
                WHERE family_id = $1
                "#,
                row.family_id,
            )
            .execute(&mut *tx)
            .await?;

            tx.commit().await?;
            return Ok(RefreshRotationOutcome::TokenReuseDetected {
                family_id: row.family_id,
                user_id: row.user_id,
            });
        }

        // Reject if already revoked or expired
        if row.revoked_at.is_some()
            || row.session_revoked_at.is_some()
            || row.expires_at <= Utc::now()
        {
            tx.rollback().await?;
            return Ok(RefreshRotationOutcome::InvalidOrExpired);
        }

        let new_token_id = sqlx::query_scalar!(
            r#"
            INSERT INTO refresh_tokens (session_id, family_id, token_hash, expires_at)
            VALUES ($1, $2, $3, $4)
            RETURNING id
            "#,
            row.session_id,
            row.family_id,
            new_token_hash,
            new_expires_at,
        )
        .fetch_one(&mut *tx)
        .await?;

        sqlx::query!(
            r#"
            UPDATE refresh_tokens
            SET used_at = NOW(), replaced_by = $2
            WHERE id = $1
            "#,
            row.id,
            new_token_id,
        )
        .execute(&mut *tx)
        .await?;

        tx.commit().await?;
        Ok(RefreshRotationOutcome::Rotated {
            session_id: row.session_id,
            user_id: row.user_id,
            family_id: row.family_id,
        })
    }

    pub async fn is_session_active(pool: &PgPool, session_id: Uuid) -> Result<bool, DbError> {
        let active = sqlx::query_scalar!(
            r#"
            SELECT EXISTS(
                SELECT 1
                FROM auth_sessions s
                INNER JOIN users u ON u.id = s.user_id
                WHERE s.id = $1
                  AND s.revoked_at IS NULL
                  AND u.is_active = TRUE
            ) AS "active!"
            "#,
            session_id,
        )
        .fetch_one(pool)
        .await?;
        Ok(active)
    }

    pub async fn revoke_session(
        pool: &PgPool,
        session_id: Uuid,
        reason: &str,
    ) -> Result<bool, DbError> {
        let mut tx = pool.begin().await?;

        let result = sqlx::query!(
            r#"
            UPDATE auth_sessions
            SET revoked_at = NOW(), revoke_reason = $2
            WHERE id = $1 AND revoked_at IS NULL
            "#,
            session_id,
            reason,
        )
        .execute(&mut *tx)
        .await?;

        sqlx::query!(
            r#"
            UPDATE refresh_tokens
            SET revoked_at = COALESCE(revoked_at, NOW())
            WHERE session_id = $1
            "#,
            session_id,
        )
        .execute(&mut *tx)
        .await?;

        tx.commit().await?;
        Ok(result.rows_affected() > 0)
    }

    pub async fn force_logout_user(
        pool: &PgPool,
        user_id: Uuid,
        reason: &str,
    ) -> Result<u64, DbError> {
        let mut tx = pool.begin().await?;

        let result = sqlx::query!(
            r#"
            UPDATE auth_sessions
            SET revoked_at = NOW(), revoke_reason = $2
            WHERE user_id = $1 AND revoked_at IS NULL
            "#,
            user_id,
            reason,
        )
        .execute(&mut *tx)
        .await?;

        sqlx::query!(
            r#"
            UPDATE refresh_tokens rt
            SET revoked_at = COALESCE(rt.revoked_at, NOW())
            FROM auth_sessions s
            WHERE rt.session_id = s.id AND s.user_id = $1
            "#,
            user_id,
        )
        .execute(&mut *tx)
        .await?;

        tx.commit().await?;
        Ok(result.rows_affected())
    }

    pub async fn list_role_slugs(pool: &PgPool) -> Result<Vec<String>, DbError> {
        let slugs = sqlx::query_scalar!(r#"SELECT slug FROM roles ORDER BY slug ASC"#)
            .fetch_all(pool)
            .await?;
        Ok(slugs)
    }

    pub async fn list_role_permissions(
        pool: &PgPool,
        role_slug: &str,
    ) -> Result<Vec<String>, DbError> {
        let perms = sqlx::query_scalar!(
            r#"
            SELECT p.code
            FROM permissions p
            INNER JOIN role_permissions rp ON rp.permission_id = p.id
            INNER JOIN roles r ON r.id = rp.role_id
            WHERE r.slug = $1
            ORDER BY p.code ASC
            "#,
            role_slug,
        )
        .fetch_all(pool)
        .await?;
        Ok(perms)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginRateLimitStatus {
    pub failure_count: i32,
    pub locked_until: Option<DateTime<Utc>>,
}

impl AuthRepo {
    /// Returns remaining lockout seconds if `bucket_key` is currently locked.
    pub async fn check_login_rate_limit(
        pool: &PgPool,
        bucket_key: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<i64>, DbError> {
        let locked_until: Option<DateTime<Utc>> = sqlx::query_scalar(
            r#"
            SELECT locked_until
            FROM login_rate_limits
            WHERE bucket_key = $1
              AND expires_at > $2
              AND locked_until IS NOT NULL
              AND locked_until > $2
            "#,
        )
        .bind(bucket_key)
        .bind(now)
        .fetch_optional(pool)
        .await?
        .flatten();

        Ok(locked_until.map(|until| (until - now).num_seconds().max(1)))
    }

    /// Atomically increments failed login count in PostgreSQL and applies progressive backoff.
    pub async fn record_login_failure(
        pool: &PgPool,
        bucket_key: &str,
        scope: &str,
        max_failures: i32,
        window_secs: i64,
        now: DateTime<Utc>,
    ) -> Result<LoginRateLimitStatus, DbError> {
        let window_expires = now + chrono::Duration::seconds(window_secs.max(1));

        let failure_count: i32 = sqlx::query_scalar(
            r#"
            INSERT INTO login_rate_limits (
                bucket_key, scope, failure_count, window_start, expires_at, locked_until, updated_at
            )
            VALUES ($1, $2, 1, $3, $4, NULL, $3)
            ON CONFLICT (bucket_key) DO UPDATE SET
                scope = EXCLUDED.scope,
                failure_count = CASE
                    WHEN login_rate_limits.expires_at <= $3 THEN 1
                    ELSE login_rate_limits.failure_count + 1
                END,
                window_start = CASE
                    WHEN login_rate_limits.expires_at <= $3 THEN $3
                    ELSE login_rate_limits.window_start
                END,
                expires_at = CASE
                    WHEN login_rate_limits.expires_at <= $3 THEN $4
                    ELSE GREATEST(login_rate_limits.expires_at, $4)
                END,
                locked_until = CASE
                    WHEN login_rate_limits.expires_at <= $3 THEN NULL
                    ELSE login_rate_limits.locked_until
                END,
                updated_at = $3
            RETURNING failure_count
            "#,
        )
        .bind(bucket_key)
        .bind(scope)
        .bind(now)
        .bind(window_expires)
        .fetch_one(pool)
        .await?;

        let backoff_secs =
            telcore_core::login_backoff_seconds(failure_count, max_failures, window_secs);
        let locked_until = if backoff_secs > 0 {
            let until = now + chrono::Duration::seconds(backoff_secs);
            let final_expires = if until > window_expires {
                until
            } else {
                window_expires
            };
            sqlx::query(
                r#"
                UPDATE login_rate_limits
                SET locked_until = $2,
                    expires_at = GREATEST(expires_at, $3),
                    updated_at = $4
                WHERE bucket_key = $1
                "#,
            )
            .bind(bucket_key)
            .bind(until)
            .bind(final_expires)
            .bind(now)
            .execute(pool)
            .await?;
            Some(until)
        } else {
            None
        };

        Ok(LoginRateLimitStatus {
            failure_count,
            locked_until,
        })
    }

    pub async fn clear_login_rate_limit(pool: &PgPool, bucket_key: &str) -> Result<(), DbError> {
        sqlx::query("DELETE FROM login_rate_limits WHERE bucket_key = $1")
            .bind(bucket_key)
            .execute(pool)
            .await?;
        Ok(())
    }

    pub async fn purge_expired_login_rate_limits(
        pool: &PgPool,
        now: DateTime<Utc>,
    ) -> Result<u64, DbError> {
        let res = sqlx::query("DELETE FROM login_rate_limits WHERE expires_at <= $1")
            .bind(now)
            .execute(pool)
            .await?;
        Ok(res.rows_affected())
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
        assert!(
            !auditor_perms.is_empty(),
            "auditor should have read permissions"
        );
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
