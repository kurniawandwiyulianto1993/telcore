use crate::{MasterKey, SecretCipher, SecretString};
use argon2::password_hash::rand_core::{OsRng, RngCore};
use chrono::{DateTime, Utc};
use jsonwebtoken::{Algorithm, DecodingKey, Validation};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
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

const BASE32_ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

pub fn encode_base32(data: &[u8]) -> String {
    if data.is_empty() {
        return String::new();
    }
    let mut out = String::with_capacity((data.len() * 8).div_ceil(5));
    let mut buffer: u32 = 0;
    let mut bits_left: u32 = 0;
    for &byte in data {
        buffer = (buffer << 8) | u32::from(byte);
        bits_left += 8;
        while bits_left >= 5 {
            bits_left -= 5;
            let idx = ((buffer >> bits_left) & 0x1f) as usize;
            out.push(BASE32_ALPHABET[idx] as char);
        }
    }
    if bits_left > 0 {
        let idx = ((buffer << (5 - bits_left)) & 0x1f) as usize;
        out.push(BASE32_ALPHABET[idx] as char);
    }
    out
}

pub fn decode_base32(input: &str) -> Result<Vec<u8>, MfaSsoError> {
    let cleaned = input.trim().replace([' ', '-'], "").to_ascii_uppercase();
    let trimmed = cleaned.trim_end_matches('=');
    if trimmed.is_empty() {
        return Err(MfaSsoError::InvalidBase32Secret);
    }
    let mut out = Vec::with_capacity((trimmed.len() * 5) / 8);
    let mut buffer: u32 = 0;
    let mut bits_left: u32 = 0;
    for ch in trimmed.bytes() {
        let val = match ch {
            b'A'..=b'Z' => u32::from(ch - b'A'),
            b'2'..=b'7' => u32::from(ch - b'2') + 26,
            _ => return Err(MfaSsoError::InvalidBase32Secret),
        };
        buffer = (buffer << 5) | val;
        bits_left += 5;
        if bits_left >= 8 {
            bits_left -= 8;
            out.push(((buffer >> bits_left) & 0xff) as u8);
        }
    }
    Ok(out)
}

/// FIPS 180-4 SHA-1 implementation strictly for RFC 6238 TOTP / RFC 4226 HOTP compatibility.
fn sha1_digest(data: &[u8]) -> [u8; 20] {
    let mut h0: u32 = 0x6745_2301;
    let mut h1: u32 = 0xEFCD_AB89;
    let mut h2: u32 = 0x98BA_DCFE;
    let mut h3: u32 = 0x1032_5476;
    let mut h4: u32 = 0xC3D2_E1F0;

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = data.to_vec();
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0x00);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in msg.as_chunks::<64>().0 {
        let mut w = [0u32; 80];
        for (i, word) in w.iter_mut().take(16).enumerate() {
            let offset = i * 4;
            *word = u32::from_be_bytes([
                chunk[offset],
                chunk[offset + 1],
                chunk[offset + 2],
                chunk[offset + 3],
            ]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }

        let (mut a, mut b, mut c, mut d, mut e) = (h0, h1, h2, h3, h4);
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h0 = h0.wrapping_add(a);
        h1 = h1.wrapping_add(b);
        h2 = h2.wrapping_add(c);
        h3 = h3.wrapping_add(d);
        h4 = h4.wrapping_add(e);
    }

    let mut out = [0u8; 20];
    out[0..4].copy_from_slice(&h0.to_be_bytes());
    out[4..8].copy_from_slice(&h1.to_be_bytes());
    out[8..12].copy_from_slice(&h2.to_be_bytes());
    out[12..16].copy_from_slice(&h3.to_be_bytes());
    out[16..20].copy_from_slice(&h4.to_be_bytes());
    out
}

fn hmac_sha1(key: &[u8], message: &[u8]) -> [u8; 20] {
    let mut key_block = [0u8; 64];
    if key.len() > 64 {
        let hashed = sha1_digest(key);
        key_block[..20].copy_from_slice(&hashed);
    } else {
        key_block[..key.len()].copy_from_slice(key);
    }

    let mut ipad = [0x36u8; 64];
    let mut opad = [0x5cu8; 64];
    for i in 0..64 {
        ipad[i] ^= key_block[i];
        opad[i] ^= key_block[i];
    }

    let mut inner = Vec::with_capacity(64 + message.len());
    inner.extend_from_slice(&ipad);
    inner.extend_from_slice(message);
    let inner_hash = sha1_digest(&inner);

    let mut outer = Vec::with_capacity(64 + 20);
    outer.extend_from_slice(&opad);
    outer.extend_from_slice(&inner_hash);
    sha1_digest(&outer)
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub fn generate_totp_secret() -> SecretString {
    let mut raw = [0u8; 20];
    OsRng.fill_bytes(&mut raw);
    SecretString::new(encode_base32(&raw)).expect("base32 totp secret is non-empty")
}

pub fn build_otpauth_uri(issuer: &str, account_name: &str, secret: &SecretString) -> String {
    let clean_issuer = issuer.trim();
    let clean_account = account_name.trim();
    format!(
        "otpauth://totp/{clean_issuer}:{clean_account}?secret={}&issuer={clean_issuer}&algorithm=SHA1&digits={DEFAULT_TOTP_DIGITS}&period={DEFAULT_TOTP_PERIOD_SECS}",
        secret.expose_secret()
    )
}

pub fn totp_time_step(unix_timestamp: i64, period_secs: u64) -> Result<i64, MfaSsoError> {
    if unix_timestamp < 0 {
        return Err(MfaSsoError::InvalidTotpParams(
            "unix_timestamp must be non-negative",
        ));
    }
    if period_secs == 0 {
        return Err(MfaSsoError::InvalidTotpParams(
            "period_secs must be positive",
        ));
    }
    Ok(unix_timestamp / (period_secs as i64))
}

fn hotp_code_for_step(secret_bytes: &[u8], step: u64, digits: u32) -> Result<String, MfaSsoError> {
    if !(6..=8).contains(&digits) {
        return Err(MfaSsoError::InvalidTotpParams(
            "digits must be between 6 and 8",
        ));
    }
    let counter = step.to_be_bytes();
    let digest = hmac_sha1(secret_bytes, &counter);
    let offset = (digest[19] & 0x0f) as usize;
    let bin_code = ((u32::from(digest[offset]) & 0x7f) << 24)
        | (u32::from(digest[offset + 1]) << 16)
        | (u32::from(digest[offset + 2]) << 8)
        | u32::from(digest[offset + 3]);
    let modulo = 10u32.pow(digits);
    let code = bin_code % modulo;
    Ok(format!("{code:0width$}", width = digits as usize))
}

pub fn generate_totp_code(
    secret: &SecretString,
    unix_timestamp: i64,
    period_secs: u64,
    digits: u32,
) -> Result<String, MfaSsoError> {
    let secret_bytes = decode_base32(secret.expose_secret())?;
    let step = totp_time_step(unix_timestamp, period_secs)? as u64;
    hotp_code_for_step(&secret_bytes, step, digits)
}

pub fn verify_totp_code(
    secret: &SecretString,
    code: &str,
    unix_timestamp: i64,
    skew_steps: i64,
) -> Result<Option<i64>, MfaSsoError> {
    let trimmed = code.trim();
    if trimmed.len() != DEFAULT_TOTP_DIGITS as usize || !trimmed.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(MfaSsoError::InvalidTotpCode);
    }
    if skew_steps < 0 {
        return Err(MfaSsoError::InvalidTotpParams(
            "skew_steps must be non-negative",
        ));
    }
    let secret_bytes = decode_base32(secret.expose_secret())?;
    let base_step = totp_time_step(unix_timestamp, DEFAULT_TOTP_PERIOD_SECS)?;

    for delta in -skew_steps..=skew_steps {
        let candidate_step = base_step + delta;
        if candidate_step < 0 {
            continue;
        }
        let expected =
            hotp_code_for_step(&secret_bytes, candidate_step as u64, DEFAULT_TOTP_DIGITS)?;
        if constant_time_eq(trimmed.as_bytes(), expected.as_bytes()) {
            return Ok(Some(candidate_step));
        }
    }
    Ok(None)
}

pub fn requires_mandatory_2fa(roles: &[String]) -> bool {
    roles.iter().any(|r| {
        matches!(
            r.as_str(),
            "super_admin" | "finance_billing" | "finance_manager" | "noc_engineer"
        )
    })
}

pub fn generate_recovery_codes(count: usize) -> Vec<String> {
    const CHARSET: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let mut codes = Vec::with_capacity(count);
    let mut seen = BTreeSet::new();
    let mut buf = [0u8; 10];
    while codes.len() < count {
        OsRng.fill_bytes(&mut buf);
        let raw: String = buf
            .iter()
            .map(|b| CHARSET[(*b as usize) % CHARSET.len()] as char)
            .collect();
        let formatted = format!("{}-{}", &raw[0..5], &raw[5..10]);
        if seen.insert(formatted.clone()) {
            codes.push(formatted);
        }
    }
    codes
}

pub fn hash_recovery_code(raw_code: &str) -> String {
    let normalized: String = raw_code
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .collect();
    let mut hasher = Sha256::new();
    hasher.update(normalized.as_bytes());
    hex::encode(hasher.finalize())
}

pub fn encrypt_mfa_material(
    key: &MasterKey,
    plaintext: &str,
) -> Result<(Vec<u8>, Vec<u8>), MfaSsoError> {
    let secret = SecretString::new(plaintext.to_string())
        .map_err(|e| MfaSsoError::CryptoError(e.to_string()))?;
    let cipher = SecretCipher::new(key.clone());
    let encrypted = cipher
        .encrypt_random(&secret, b"telcore-mfa-sso")
        .map_err(|e| MfaSsoError::CryptoError(e.to_string()))?;
    Ok((encrypted.ciphertext, encrypted.nonce.to_vec()))
}

pub fn decrypt_mfa_material(
    key: &MasterKey,
    ciphertext: &[u8],
    nonce: &[u8],
) -> Result<SecretString, MfaSsoError> {
    let nonce_arr: [u8; crate::AES_GCM_NONCE_LEN] = nonce
        .try_into()
        .map_err(|_| MfaSsoError::CryptoError("invalid nonce length".to_string()))?;
    let cipher = SecretCipher::new(key.clone());
    cipher
        .decrypt(
            &crate::EncryptedPayload {
                ciphertext: ciphertext.to_vec(),
                nonce: nonce_arr,
            },
            b"telcore-mfa-sso",
        )
        .map_err(|e| MfaSsoError::CryptoError(e.to_string()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum OidcSigningAlg {
    Hs256,
    Rs256,
}

impl OidcSigningAlg {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Hs256 => "HS256",
            Self::Rs256 => "RS256",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, MfaSsoError> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "HS256" => Ok(Self::Hs256),
            "RS256" => Ok(Self::Rs256),
            other => Err(MfaSsoError::InvalidOidcToken(format!(
                "unsupported signing alg: {other}"
            ))),
        }
    }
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

impl OidcMatchType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Email => "email",
            Self::Group => "group",
            Self::Domain => "domain",
        }
    }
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
    let alg = match config.signing_alg {
        OidcSigningAlg::Hs256 => Algorithm::HS256,
        OidcSigningAlg::Rs256 => Algorithm::RS256,
    };
    let decoding_key = match config.signing_alg {
        OidcSigningAlg::Hs256 => {
            DecodingKey::from_secret(config.verification_key.expose_secret().as_bytes())
        }
        OidcSigningAlg::Rs256 => {
            DecodingKey::from_rsa_pem(config.verification_key.expose_secret().as_bytes())
                .map_err(|e| MfaSsoError::InvalidOidcToken(format!("invalid rsa pem: {e}")))?
        }
    };

    let mut validation = Validation::new(alg);
    validation.set_issuer(&[config.issuer.as_str()]);
    validation.set_audience(&[config.client_id.as_str()]);
    validation.validate_exp = false; // checked explicitly against injected `now` for determinism

    let token_data =
        jsonwebtoken::decode::<OidcIdTokenClaims>(id_token, &decoding_key, &validation)
            .map_err(|e| MfaSsoError::InvalidOidcToken(e.to_string()))?;
    let claims = token_data.claims;

    if (claims.exp as i64) + 5 < now.timestamp() {
        return Err(MfaSsoError::InvalidOidcToken(
            "id_token expired".to_string(),
        ));
    }
    if !claims.email_verified {
        return Err(MfaSsoError::UnverifiedEmail);
    }
    if let Some(expected_hd) = config
        .hosted_domain
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let actual_hd = claims.hd.as_deref().map(str::trim);
        if actual_hd.map(|s| s.eq_ignore_ascii_case(expected_hd)) != Some(true) {
            return Err(MfaSsoError::HostedDomainMismatch {
                expected: expected_hd.to_string(),
                actual: claims.hd.clone(),
            });
        }
    }

    Ok(claims)
}

pub fn resolve_oidc_rbac_mapping(
    claims: &OidcIdTokenClaims,
    rules: &[OidcRoleMappingRule],
) -> Result<ResolvedOidcAccess, MfaSsoError> {
    let email_lower = claims.email.trim().to_ascii_lowercase();
    let email_domain = email_lower
        .split('@')
        .nth(1)
        .unwrap_or_default()
        .to_string();
    let hd_lower = claims.hd.as_deref().map(|s| s.trim().to_ascii_lowercase());
    let groups_lower: BTreeSet<String> = claims
        .groups
        .iter()
        .map(|g| g.trim().to_ascii_lowercase())
        .collect();

    let mut roles = BTreeSet::new();
    let mut branches = BTreeSet::new();
    let mut all_branches = false;

    for rule in rules {
        let target = rule.match_value.trim().to_ascii_lowercase();
        let matched = match rule.match_type {
            OidcMatchType::Email => email_lower == target,
            OidcMatchType::Group => groups_lower.contains(&target),
            OidcMatchType::Domain => {
                email_domain == target || hd_lower.as_deref() == Some(target.as_str())
            }
        };
        if matched {
            roles.insert(rule.role_slug.clone());
            if rule.all_branches {
                all_branches = true;
            }
            if let Some(bid) = rule.branch_id {
                branches.insert(bid);
            }
        }
    }

    if roles.is_empty() {
        return Err(MfaSsoError::NoRoleMappingMatched);
    }

    Ok(ResolvedOidcAccess {
        role_slugs: roles.into_iter().collect(),
        branch_ids: branches.into_iter().collect(),
        all_branches,
    })
}

pub fn encode_oidc_hs256_token(
    claims: &OidcIdTokenClaims,
    secret: &str,
) -> Result<String, MfaSsoError> {
    jsonwebtoken::encode(
        &jsonwebtoken::Header::new(Algorithm::HS256),
        claims,
        &jsonwebtoken::EncodingKey::from_secret(secret.as_bytes()),
    )
    .map_err(|e| MfaSsoError::InvalidOidcToken(e.to_string()))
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
