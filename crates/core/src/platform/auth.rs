use crate::{AuthContext, SecretString};
use argon2::{
    password_hash::{
        rand_core::{OsRng, RngCore},
        PasswordHash, PasswordHasher, PasswordVerifier, SaltString,
    },
    Algorithm, Argon2, Params, Version,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use chrono::{DateTime, Duration, Utc};
use jsonwebtoken::{Algorithm as JwtAlgorithm, DecodingKey, EncodingKey, Header, Validation};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashMap};
use std::fmt;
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

fn argon2id_instance() -> Argon2<'static> {
    Argon2::new(Algorithm::Argon2id, Version::V0x13, Params::default())
}

pub fn hash_password(password: &SecretString) -> Result<String, AuthError> {
    let salt = SaltString::generate(&mut OsRng);
    argon2id_instance()
        .hash_password(password.expose_secret().as_bytes(), &salt)
        .map(|hash| hash.to_string())
        .map_err(|_| AuthError::PasswordHashFailed)
}

pub fn verify_password(password: &SecretString, phc_hash: &str) -> Result<bool, AuthError> {
    let parsed = PasswordHash::new(phc_hash).map_err(|_| AuthError::InvalidPasswordHash)?;
    if parsed.algorithm.as_str() != "argon2id" {
        return Err(AuthError::InvalidPasswordHash);
    }
    match argon2id_instance().verify_password(password.expose_secret().as_bytes(), &parsed) {
        Ok(()) => Ok(true),
        Err(argon2::password_hash::Error::Password) => Ok(false),
        Err(_) => Err(AuthError::InvalidPasswordHash),
    }
}

pub fn generate_refresh_token() -> SecretString {
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    let encoded = URL_SAFE_NO_PAD.encode(bytes);
    SecretString::new(encoded).expect("32-byte base64url refresh token is always non-empty")
}

pub fn hash_refresh_token(raw: &SecretString) -> String {
    let mut hasher = Sha256::new();
    hasher.update(raw.expose_secret().as_bytes());
    hex::encode(hasher.finalize())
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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct MfaChallengeClaims {
    sub: Uuid,
    purpose: String,
    iat: usize,
    exp: usize,
}

#[derive(Clone)]
pub struct JwtService {
    secret: SecretString,
    ttl_seconds: i64,
}

impl fmt::Debug for JwtService {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("JwtService")
            .field("secret", &"[REDACTED]")
            .field("ttl_seconds", &self.ttl_seconds)
            .finish()
    }
}

impl JwtService {
    pub fn new(secret: SecretString, ttl_seconds: i64) -> Result<Self, AuthError> {
        if secret.expose_secret().len() < 16 || ttl_seconds <= 0 {
            return Err(AuthError::InvalidSecret);
        }
        Ok(Self {
            secret,
            ttl_seconds,
        })
    }

    pub fn ttl_seconds(&self) -> i64 {
        self.ttl_seconds
    }

    pub fn issue_access_token(
        &self,
        ctx: &AuthContext,
        now: DateTime<Utc>,
    ) -> Result<String, AuthError> {
        let iat = usize::try_from(now.timestamp()).map_err(|_| AuthError::TokenSignFailed)?;
        let exp_dt = now + Duration::seconds(self.ttl_seconds);
        let exp = usize::try_from(exp_dt.timestamp()).map_err(|_| AuthError::TokenSignFailed)?;

        let claims = AccessTokenClaims {
            sub: ctx.user_id,
            sid: ctx.session_id,
            username: ctx.username.clone(),
            roles: ctx.roles.clone(),
            permissions: ctx.permissions.iter().cloned().collect(),
            branch_ids: ctx.branch_ids.clone(),
            all_branches: ctx.all_branches,
            iat,
            exp,
        };

        let key = EncodingKey::from_secret(self.secret.expose_secret().as_bytes());
        jsonwebtoken::encode(&Header::new(JwtAlgorithm::HS256), &claims, &key)
            .map_err(|_| AuthError::TokenSignFailed)
    }

    pub fn verify_access_token(&self, token: &str) -> Result<AccessTokenClaims, AuthError> {
        let mut validation = Validation::new(JwtAlgorithm::HS256);
        validation.validate_exp = true;
        validation.leeway = 5;

        let key = DecodingKey::from_secret(self.secret.expose_secret().as_bytes());
        jsonwebtoken::decode::<AccessTokenClaims>(token, &key, &validation)
            .map(|data| data.claims)
            .map_err(|_| AuthError::InvalidToken)
    }

    pub fn issue_mfa_challenge_token(
        &self,
        user_id: Uuid,
        now: DateTime<Utc>,
    ) -> Result<String, AuthError> {
        let iat = usize::try_from(now.timestamp()).map_err(|_| AuthError::TokenSignFailed)?;
        let exp_dt = now + Duration::seconds(300);
        let exp = usize::try_from(exp_dt.timestamp()).map_err(|_| AuthError::TokenSignFailed)?;
        let claims = MfaChallengeClaims {
            sub: user_id,
            purpose: "mfa_challenge".to_string(),
            iat,
            exp,
        };
        let key = EncodingKey::from_secret(self.secret.expose_secret().as_bytes());
        jsonwebtoken::encode(&Header::new(JwtAlgorithm::HS256), &claims, &key)
            .map_err(|_| AuthError::TokenSignFailed)
    }

    pub fn verify_mfa_challenge_token(&self, token: &str) -> Result<Uuid, AuthError> {
        let mut validation = Validation::new(JwtAlgorithm::HS256);
        validation.validate_exp = true;
        validation.leeway = 5;

        let key = DecodingKey::from_secret(self.secret.expose_secret().as_bytes());
        let claims = jsonwebtoken::decode::<MfaChallengeClaims>(token, &key, &validation)
            .map(|data| data.claims)
            .map_err(|_| AuthError::InvalidToken)?;
        if claims.purpose != "mfa_challenge" {
            return Err(AuthError::InvalidToken);
        }
        Ok(claims.sub)
    }
}

pub const LOGIN_PAIR_MAX_FAILURES: i32 = 5;
pub const LOGIN_IP_MAX_FAILURES: i32 = 15;
pub const LOGIN_RATE_LIMIT_WINDOW_SECS: i64 = 15 * 60;

/// Computes progressive lockout backoff in seconds once failures reach `max_failures`.
/// Returns `0` when the attempt count is still below the lockout threshold.
pub fn login_backoff_seconds(failure_count: i32, max_failures: i32, max_window_secs: i64) -> i64 {
    if failure_count < max_failures.max(1) {
        return 0;
    }
    let excess = (failure_count - max_failures.max(1)).clamp(0, 5) as u32;
    let base_secs: i64 = 30;
    base_secs
        .saturating_mul(1_i64 << excess)
        .min(max_window_secs.max(1))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RateLimitDecision {
    Allowed,
    Limited { retry_after_seconds: i64 },
}

/// Pure deterministic login rate limiter (sliding window with explicit clock injection).
#[derive(Debug, Clone)]
pub struct LoginRateLimiter {
    max_failures: usize,
    window: Duration,
    failures: HashMap<String, Vec<DateTime<Utc>>>,
}

impl LoginRateLimiter {
    pub fn new(max_failures: usize, window: Duration) -> Self {
        Self {
            max_failures: max_failures.max(1),
            window,
            failures: HashMap::new(),
        }
    }

    fn prune_entries(entries: &mut Vec<DateTime<Utc>>, cutoff: DateTime<Utc>) {
        entries.retain(|ts| *ts > cutoff);
    }

    pub fn check(&mut self, key: &str, now: DateTime<Utc>) -> RateLimitDecision {
        let cutoff = now - self.window;
        let Some(entries) = self.failures.get_mut(key) else {
            return RateLimitDecision::Allowed;
        };

        Self::prune_entries(entries, cutoff);
        if entries.is_empty() {
            self.failures.remove(key);
            return RateLimitDecision::Allowed;
        }

        if entries.len() >= self.max_failures {
            let oldest = entries[0];
            let unlock_at = oldest + self.window;
            let retry_after = (unlock_at - now).num_seconds().max(1);
            RateLimitDecision::Limited {
                retry_after_seconds: retry_after,
            }
        } else {
            RateLimitDecision::Allowed
        }
    }

    pub fn record_failure(&mut self, key: &str, now: DateTime<Utc>) {
        let cutoff = now - self.window;
        let entries = self.failures.entry(key.to_string()).or_default();
        Self::prune_entries(entries, cutoff);
        entries.push(now);
    }

    pub fn record_success(&mut self, key: &str) {
        self.failures.remove(key);
    }

    pub fn evict_expired(&mut self, now: DateTime<Utc>) -> usize {
        let cutoff = now - self.window;
        let before = self.failures.len();
        self.failures.retain(|_, entries| {
            Self::prune_entries(entries, cutoff);
            !entries.is_empty()
        });
        before.saturating_sub(self.failures.len())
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

        assert_eq!(
            limiter.check("127.0.0.1:admin", t0),
            RateLimitDecision::Allowed
        );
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
    fn login_backoff_escalates_exponentially_and_caps_at_window() {
        assert_eq!(login_backoff_seconds(1, 5, 900), 0);
        assert_eq!(login_backoff_seconds(4, 5, 900), 0);
        assert_eq!(login_backoff_seconds(5, 5, 900), 30);
        assert_eq!(login_backoff_seconds(6, 5, 900), 60);
        assert_eq!(login_backoff_seconds(7, 5, 900), 120);
        assert_eq!(login_backoff_seconds(8, 5, 900), 240);
        assert_eq!(login_backoff_seconds(9, 5, 900), 480);
        assert_eq!(login_backoff_seconds(10, 5, 900), 900);
        assert_eq!(login_backoff_seconds(50, 5, 900), 900);
    }

    #[test]
    fn login_rate_limiter_evicts_expired_keys() {
        let mut limiter = LoginRateLimiter::new(5, Duration::minutes(15));
        let t0 = Utc::now();
        limiter.record_failure("ip:1|alice", t0);
        limiter.record_failure("ip:2|bob", t0 + Duration::minutes(10));
        assert_eq!(limiter.evict_expired(t0 + Duration::minutes(16)), 1);
        assert_eq!(limiter.evict_expired(t0 + Duration::minutes(30)), 1);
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
