use crate::{MasterKey, SecretString};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum MfaSsoError {
    #[error("invalid base32 totp secret")]
    InvalidBase32Secret,
    #[error("invalid totp parameters: {0}")]
    InvalidTotpParams(&'static str),
    #[error("invalid totp code format")]
    InvalidTotpCode,
    #[error("crypto error: {0}")]
    CryptoError(String),
    #[error("invalid oidc id_token: {0}")]
    InvalidOidcToken(String),
    #[error("oidc hosted domain mismatch: expected {expected}, got {actual:?}")]
    HostedDomainMismatch {
        expected: String,
        actual: Option<String>,
    },
    #[error("oidc email must be verified")]
    UnverifiedEmail,
    #[error("no rbac role mapping matched oidc identity")]
    NoRoleMappingMatched,
}

pub const DEFAULT_TOTP_PERIOD_SECS: u64 = 30;
pub const DEFAULT_TOTP_DIGITS: u32 = 6;
pub const DEFAULT_TOTP_SKEW_STEPS: i64 = 1;

pub fn encode_base32(data: &[u8]) -> String {
    let _ = data;
    todo!("encode RFC 4648 base32")
}

pub fn decode_base32(input: &str) -> Result<Vec<u8>, MfaSsoError> {
    let _ = input;
    todo!("decode RFC 4648 base32")
}

pub fn generate_totp_secret() -> SecretString {
    todo!("generate 20-byte CSPRNG base32 totp secret")
}

pub fn build_otpauth_uri(issuer: &str, account_name: &str, secret: &SecretString) -> String {
    let _ = (issuer, account_name, secret);
    todo!("build otpauth URI")
}

pub fn totp_time_step(unix_timestamp: i64, period_secs: u64) -> Result<i64, MfaSsoError> {
    let _ = (unix_timestamp, period_secs);
    todo!("compute TOTP time step")
}

pub fn generate_totp_code(
    secret: &SecretString,
    unix_timestamp: i64,
    period_secs: u64,
    digits: u32,
) -> Result<String, MfaSsoError> {
    let _ = (secret, unix_timestamp, period_secs, digits);
    todo!("generate RFC 6238 TOTP code")
}

pub fn verify_totp_code(
    secret: &SecretString,
    code: &str,
    unix_timestamp: i64,
    skew_steps: i64,
) -> Result<Option<i64>, MfaSsoError> {
    let _ = (secret, code, unix_timestamp, skew_steps);
    todo!("verify RFC 6238 TOTP code and return matched time step")
}

pub fn requires_mandatory_2fa(roles: &[String]) -> bool {
    let _ = roles;
    todo!("check mandatory 2FA policy for sensitive roles")
}

pub fn generate_recovery_codes(count: usize) -> Vec<String> {
    let _ = count;
    todo!("generate formatted recovery codes")
}

pub fn hash_recovery_code(raw_code: &str) -> String {
    let _ = raw_code;
    todo!("normalize and sha256-hash recovery code")
}

pub fn encrypt_mfa_material(
    key: &MasterKey,
    plaintext: &str,
) -> Result<(Vec<u8>, Vec<u8>), MfaSsoError> {
    let _ = (key, plaintext);
    todo!("encrypt mfa secret/recovery code with AES-256-GCM")
}

pub fn decrypt_mfa_material(
    key: &MasterKey,
    ciphertext: &[u8],
    nonce: &[u8],
) -> Result<SecretString, MfaSsoError> {
    let _ = (key, ciphertext, nonce);
    todo!("decrypt mfa secret/recovery code with AES-256-GCM")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum OidcSigningAlg {
    Hs256,
    Rs256,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OidcIdTokenClaims {
    pub iss: String,
    pub sub: String,
    pub aud: String,
    pub exp: usize,
    pub email: String,
    #[serde(default)]
    pub email_verified: bool,
    #[serde(default)]
    pub name: Option<String>,
    /// Google Workspace hosted domain (`hd`) claim.
    #[serde(default)]
    pub hd: Option<String>,
    #[serde(default)]
    pub groups: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct OidcProviderVerificationConfig {
    pub issuer: String,
    pub client_id: String,
    pub hosted_domain: Option<String>,
    pub signing_alg: OidcSigningAlg,
    pub verification_key: SecretString,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OidcMatchType {
    Email,
    Group,
    Domain,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OidcRoleMappingRule {
    pub match_type: OidcMatchType,
    pub match_value: String,
    pub role_slug: String,
    pub branch_id: Option<Uuid>,
    pub all_branches: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedOidcAccess {
    pub role_slugs: Vec<String>,
    pub branch_ids: Vec<Uuid>,
    pub all_branches: bool,
}

pub fn verify_oidc_id_token(
    id_token: &str,
    config: &OidcProviderVerificationConfig,
    now: DateTime<Utc>,
) -> Result<OidcIdTokenClaims, MfaSsoError> {
    let _ = (id_token, config, now);
    todo!("verify OIDC ID token signature and claims")
}

pub fn resolve_oidc_rbac_mapping(
    claims: &OidcIdTokenClaims,
    rules: &[OidcRoleMappingRule],
) -> Result<ResolvedOidcAccess, MfaSsoError> {
    let _ = (claims, rules);
    todo!("resolve OIDC claims to RBAC roles and branches")
}

#[cfg(test)]
mod tests {
    use super::*;
    use jsonwebtoken::{Algorithm, EncodingKey, Header};

    #[test]
    fn totp_rfc6238_generates_exact_6_digit_codes_and_verifies_with_skew() {
        // RFC 6238 Appendix B SHA1 seed: ASCII "12345678901234567890"
        let seed_b32 = encode_base32(b"12345678901234567890");
        assert_eq!(seed_b32, "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ");
        let secret = SecretString::new(seed_b32).unwrap();

        // RFC 6238 test vector for T=59s (SHA1 8-digit = 94287082 -> 6-digit = 287082)
        let code_59 = generate_totp_code(&secret, 59, 30, 6).unwrap();
        assert_eq!(code_59, "287082");

        // Verify exact step and +/- 1 step skew
        assert_eq!(verify_totp_code(&secret, "287082", 59, 1).unwrap(), Some(1));
        assert_eq!(verify_totp_code(&secret, "287082", 89, 1).unwrap(), Some(1));
        assert_eq!(verify_totp_code(&secret, "287082", 120, 1).unwrap(), None);

        let uri = build_otpauth_uri("Telcore", "admin@telcore.id", &secret);
        assert!(uri.starts_with("otpauth://totp/Telcore:admin@telcore.id?secret="));
    }

    #[test]
    fn mandatory_2fa_policy_targets_super_admin_finance_and_noc_only() {
        assert!(requires_mandatory_2fa(&["super_admin".into()]));
        assert!(requires_mandatory_2fa(&["finance_billing".into()]));
        assert!(requires_mandatory_2fa(&["finance_manager".into()]));
        assert!(requires_mandatory_2fa(&["noc_engineer".into()]));
        assert!(!requires_mandatory_2fa(&["sales_cs".into()]));
        assert!(!requires_mandatory_2fa(&["field_technician".into()]));
        assert!(!requires_mandatory_2fa(&["auditor".into()]));
    }

    #[test]
    fn recovery_codes_generate_unique_formatted_codes_and_encrypt_roundtrip() {
        let codes = generate_recovery_codes(8);
        assert_eq!(codes.len(), 8);
        assert!(codes.iter().all(|c| c.len() == 11 && c.contains('-')));
        assert_eq!(
            hash_recovery_code(&codes[0]),
            hash_recovery_code(&codes[0].to_lowercase().replace('-', ""))
        );

        let key = MasterKey::from_bytes([7u8; 32]);
        let (ct, nonce) = encrypt_mfa_material(&key, &codes[0]).unwrap();
        let dec = decrypt_mfa_material(&key, &ct, &nonce).unwrap();
        assert_eq!(dec.expose_secret(), codes[0]);
    }

    #[test]
    fn oidc_id_token_verifies_claims_hosted_domain_and_maps_rbac_roles_and_branches() {
        let now = Utc::now();
        let signing_secret = "oidc-google-workspace-test-secret-0123456789";
        let claims = OidcIdTokenClaims {
            iss: "https://accounts.google.com".into(),
            sub: "google-sub-12345".into(),
            aud: "telcore-web-client".into(),
            exp: (now.timestamp() + 600) as usize,
            email: "lead.noc@telcore.co.id".into(),
            email_verified: true,
            name: Some("Lead NOC".into()),
            hd: Some("telcore.co.id".into()),
            groups: vec!["noc-engineers@telcore.co.id".into()],
        };
        let token = jsonwebtoken::encode(
            &Header::new(Algorithm::HS256),
            &claims,
            &EncodingKey::from_secret(signing_secret.as_bytes()),
        )
        .unwrap();

        let cfg = OidcProviderVerificationConfig {
            issuer: "https://accounts.google.com".into(),
            client_id: "telcore-web-client".into(),
            hosted_domain: Some("telcore.co.id".into()),
            signing_alg: OidcSigningAlg::Hs256,
            verification_key: SecretString::new(signing_secret.to_string()).unwrap(),
        };

        let verified = verify_oidc_id_token(&token, &cfg, now).unwrap();
        assert_eq!(verified.email, "lead.noc@telcore.co.id");

        let br_jkt = Uuid::new_v4();
        let rules = vec![
            OidcRoleMappingRule {
                match_type: OidcMatchType::Group,
                match_value: "noc-engineers@telcore.co.id".into(),
                role_slug: "noc_engineer".into(),
                branch_id: Some(br_jkt),
                all_branches: false,
            },
            OidcRoleMappingRule {
                match_type: OidcMatchType::Domain,
                match_value: "telcore.co.id".into(),
                role_slug: "auditor".into(),
                branch_id: None,
                all_branches: false,
            },
        ];
        let access = resolve_oidc_rbac_mapping(&verified, &rules).unwrap();
        assert!(access.role_slugs.contains(&"noc_engineer".to_string()));
        assert!(access.role_slugs.contains(&"auditor".to_string()));
        assert_eq!(access.branch_ids, vec![br_jkt]);
        assert!(!access.all_branches);

        // Wrong hosted domain must fail
        let bad_cfg = OidcProviderVerificationConfig {
            hosted_domain: Some("other-isp.co.id".into()),
            ..cfg
        };
        assert!(matches!(
            verify_oidc_id_token(&token, &bad_cfg, now),
            Err(MfaSsoError::HostedDomainMismatch { .. })
        ));
    }
}
