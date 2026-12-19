use crate::{AuthContext, SecretString};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum AuthError {
    #[error("password hashing failed")]
    PasswordHashFailed,
    #[error("invalid password hash format")]
    InvalidPasswordHash,
    #[error("jwt signing failed")]
    TokenSignFailed,
    #[error("invalid or expired jwt token")]
    InvalidToken,
    #[error("invalid jwt signing secret")]
    InvalidSecret,
}

pub fn hash_password(_password: &SecretString) -> Result<String, AuthError> {
    todo!("implement Argon2id hash_password")
}

pub fn verify_password(_password: &SecretString, _phc_hash: &str) -> Result<bool, AuthError> {
    todo!("implement Argon2id verify_password")
}

pub fn generate_refresh_token() -> SecretString {
    todo!("implement generate_refresh_token")
}

pub fn hash_refresh_token(_raw: &SecretString) -> String {
    todo!("implement SHA-256 hash_refresh_token")
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AccessTokenClaims {
    pub sub: Uuid,
    pub sid: Uuid,
    pub username: String,
    pub roles: Vec<String>,
    pub permissions: Vec<String>,
    pub branch_ids: Vec<Uuid>,
    pub all_branches: bool,
    pub iat: usize,
    pub exp: usize,
}

impl AccessTokenClaims {
    pub fn into_auth_context(self) -> AuthContext {
        AuthContext {
            user_id: self.sub,
            session_id: self.sid,
            username: self.username,
            roles: self.roles,
            permissions: self.permissions.into_iter().collect::<BTreeSet<_>>(),
            branch_ids: self.branch_ids,
            all_branches: self.all_branches,
        }
    }
}

#[derive(Clone)]
pub struct JwtService {
    _secret: SecretString,
    _ttl_seconds: i64,
}

impl JwtService {
    pub fn new(_secret: SecretString, _ttl_seconds: i64) -> Result<Self, AuthError> {
        todo!("implement JwtService::new")
    }

    pub fn ttl_seconds(&self) -> i64 {
        self._ttl_seconds
    }

    pub fn issue_access_token(
        &self,
        _ctx: &AuthContext,
        _now: DateTime<Utc>,
    ) -> Result<String, AuthError> {
        todo!("implement JwtService::issue_access_token")
    }

    pub fn verify_access_token(&self, _token: &str) -> Result<AccessTokenClaims, AuthError> {
        todo!("implement JwtService::verify_access_token")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RateLimitDecision {
    Allowed,
    Limited { retry_after_seconds: i64 },
}

/// Pure deterministic login rate limiter (sliding window with explicit clock injection).
#[derive(Debug, Clone)]
pub struct LoginRateLimiter {
    _max_failures: usize,
    _window: Duration,
    _failures: HashMap<String, Vec<DateTime<Utc>>>,
}

impl LoginRateLimiter {
    pub fn new(_max_failures: usize, _window: Duration) -> Self {
        todo!("implement LoginRateLimiter::new")
    }

    pub fn check(&mut self, _key: &str, _now: DateTime<Utc>) -> RateLimitDecision {
        todo!("implement LoginRateLimiter::check")
    }

    pub fn record_failure(&mut self, _key: &str, _now: DateTime<Utc>) {
        todo!("implement LoginRateLimiter::record_failure")
    }

    pub fn record_success(&mut self, _key: &str) {
        todo!("implement LoginRateLimiter::record_success")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn argon2id_hashes_and_verifies_passwords() {
        let pw = SecretString::new("Telcore#2026!Secure").expect("secret");
        let wrong = SecretString::new("WrongPassword!").expect("secret");

        let hash = hash_password(&pw).expect("hash password");
        assert!(hash.starts_with("$argon2id$"), "must use Argon2id: {hash}");
        assert!(verify_password(&pw, &hash).expect("verify ok"));
        assert!(!verify_password(&wrong, &hash).expect("verify wrong"));
    }

    #[test]
    fn jwt_issue_and_verify_roundtrip_and_rejects_tampered_token() {
        let jwt = JwtService::new(
            SecretString::new("super-long-jwt-signing-secret-for-telcore-tests").expect("secret"),
            900,
        )
        .expect("jwt service");

        let branch_id = Uuid::new_v4();
        let ctx = AuthContext {
            user_id: Uuid::new_v4(),
            session_id: Uuid::new_v4(),
            username: "noc.admin".to_string(),
            roles: vec!["noc_engineer".to_string()],
            permissions: ["network:coa_execute", "branch:read"]
                .into_iter()
                .map(String::from)
                .collect(),
            branch_ids: vec![branch_id],
            all_branches: false,
        };

        let token = jwt
            .issue_access_token(&ctx, Utc::now())
            .expect("issue token");
        let claims = jwt.verify_access_token(&token).expect("verify token");
        assert_eq!(claims.sub, ctx.user_id);
        assert_eq!(claims.sid, ctx.session_id);
        assert_eq!(claims.branch_ids, vec![branch_id]);

        let tampered = format!("{token}x");
        assert!(matches!(
            jwt.verify_access_token(&tampered),
            Err(AuthError::InvalidToken)
        ));
    }

    #[test]
    fn login_rate_limiter_blocks_after_max_failures_and_resets_after_window() {
        let mut limiter = LoginRateLimiter::new(3, Duration::minutes(15));
        let t0 = Utc::now();

        assert_eq!(limiter.check("127.0.0.1:admin", t0), RateLimitDecision::Allowed);
        limiter.record_failure("127.0.0.1:admin", t0);
        limiter.record_failure("127.0.0.1:admin", t0 + Duration::seconds(10));
        limiter.record_failure("127.0.0.1:admin", t0 + Duration::seconds(20));

        assert!(matches!(
            limiter.check("127.0.0.1:admin", t0 + Duration::seconds(30)),
            RateLimitDecision::Limited { retry_after_seconds } if retry_after_seconds > 0
        ));

        // After window passes, allowed again
        assert_eq!(
            limiter.check("127.0.0.1:admin", t0 + Duration::minutes(16)),
            RateLimitDecision::Allowed
        );
    }

    #[test]
    fn refresh_token_hash_is_deterministic_64_char_sha256_hex() {
        let raw = generate_refresh_token();
        let h1 = hash_refresh_token(&raw);
        let h2 = hash_refresh_token(&raw);
        assert_eq!(h1, h2);
        assert_eq!(h1.len(), 64);
        assert_ne!(h1, raw.expose_secret());
    }
}
