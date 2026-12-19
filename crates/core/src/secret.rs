use aes_gcm::{
    aead::{rand_core::RngCore, Aead, KeyInit, OsRng, Payload},
    Aes256Gcm, Nonce,
};
use base64::Engine;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;
use thiserror::Error;
use zeroize::{Zeroize, ZeroizeOnDrop};

pub const MASTER_KEY_LEN: usize = 32;
pub const AES_GCM_NONCE_LEN: usize = 12;
pub const REDACTED_PLACEHOLDER: &str = "[REDACTED]";

#[derive(Debug, Error, PartialEq, Eq)]
pub enum SecretError {
    #[error("secret plaintext cannot be empty")]
    EmptySecret,
    #[error("invalid master key format or length (expected 32 bytes as hex or base64)")]
    InvalidMasterKey,
    #[error("invalid nonce length (expected 12 bytes)")]
    InvalidNonce,
    #[error("encryption failed")]
    EncryptionFailed,
    #[error("decryption failed (invalid key, nonce, AAD, or corrupted ciphertext)")]
    DecryptionFailed,
    #[error("invalid secret kind: {0}")]
    InvalidKind(String),
}

/// Zeroizing secret wrapper that never leaks plaintext via `Debug`, `Display`, or `tracing`.
#[derive(Clone, PartialEq, Eq, Zeroize, ZeroizeOnDrop)]
pub struct SecretString(String);

impl SecretString {
    pub fn new(value: impl Into<String>) -> Result<Self, SecretError> {
        let s = value.into();
        if s.is_empty() {
            return Err(SecretError::EmptySecret);
        }
        Ok(Self(s))
    }

    pub fn expose_secret(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(REDACTED_PLACEHOLDER)
    }
}

impl fmt::Display for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(REDACTED_PLACEHOLDER)
    }
}

/// 256-bit master key for AES-256-GCM encryption, redacted in Debug/Display and zeroized on drop.
#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct MasterKey([u8; MASTER_KEY_LEN]);

impl MasterKey {
    pub fn from_bytes(bytes: [u8; MASTER_KEY_LEN]) -> Self {
        Self(bytes)
    }

    /// Parses a 32-byte key encoded as 64-character hex or standard base64.
    pub fn parse(raw: &str) -> Result<Self, SecretError> {
        let trimmed = raw.trim();
        let decoded = if trimmed.len() == MASTER_KEY_LEN * 2 {
            hex::decode(trimmed).map_err(|_| SecretError::InvalidMasterKey)?
        } else {
            base64::engine::general_purpose::STANDARD
                .decode(trimmed)
                .map_err(|_| SecretError::InvalidMasterKey)?
        };

        let bytes: [u8; MASTER_KEY_LEN] = decoded
            .try_into()
            .map_err(|_| SecretError::InvalidMasterKey)?;
        Ok(Self(bytes))
    }

    pub fn as_bytes(&self) -> &[u8; MASTER_KEY_LEN] {
        &self.0
    }
}

impl fmt::Debug for MasterKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(REDACTED_PLACEHOLDER)
    }
}

impl fmt::Display for MasterKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(REDACTED_PLACEHOLDER)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncryptedPayload {
    pub ciphertext: Vec<u8>,
    pub nonce: [u8; AES_GCM_NONCE_LEN],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SecretKind {
    RadiusSecret,
    BrasSshKey,
    BrasApiCredential,
    OltCredential,
    PaymentGatewayApiKey,
    Other,
}

impl SecretKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::RadiusSecret => "radius_secret",
            Self::BrasSshKey => "bras_ssh_key",
            Self::BrasApiCredential => "bras_api_credential",
            Self::OltCredential => "olt_credential",
            Self::PaymentGatewayApiKey => "payment_gateway_api_key",
            Self::Other => "other",
        }
    }
}

impl FromStr for SecretKind {
    type Err = SecretError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "radius_secret" => Ok(Self::RadiusSecret),
            "bras_ssh_key" => Ok(Self::BrasSshKey),
            "bras_api_credential" => Ok(Self::BrasApiCredential),
            "olt_credential" => Ok(Self::OltCredential),
            "payment_gateway_api_key" => Ok(Self::PaymentGatewayApiKey),
            "other" => Ok(Self::Other),
            other => Err(SecretError::InvalidKind(other.to_string())),
        }
    }
}

/// Pure AES-256-GCM cipher for Telcore Encrypted Secret Store.
#[derive(Clone)]
pub struct SecretCipher {
    key: MasterKey,
}

impl fmt::Debug for SecretCipher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SecretCipher")
            .field("key", &REDACTED_PLACEHOLDER)
            .finish()
    }
}

impl SecretCipher {
    pub fn new(key: MasterKey) -> Self {
        Self { key }
    }

    pub fn encrypt_with_nonce(
        &self,
        plaintext: &SecretString,
        nonce: [u8; AES_GCM_NONCE_LEN],
        aad: &[u8],
    ) -> Result<EncryptedPayload, SecretError> {
        let cipher = Aes256Gcm::new_from_slice(self.key.as_bytes())
            .map_err(|_| SecretError::InvalidMasterKey)?;
        let gcm_nonce = Nonce::from_slice(&nonce);
        let ciphertext = cipher
            .encrypt(
                gcm_nonce,
                Payload {
                    msg: plaintext.expose_secret().as_bytes(),
                    aad,
                },
            )
            .map_err(|_| SecretError::EncryptionFailed)?;

        Ok(EncryptedPayload { ciphertext, nonce })
    }

    pub fn encrypt_random(
        &self,
        plaintext: &SecretString,
        aad: &[u8],
    ) -> Result<EncryptedPayload, SecretError> {
        let mut nonce = [0u8; AES_GCM_NONCE_LEN];
        OsRng.fill_bytes(&mut nonce);
        self.encrypt_with_nonce(plaintext, nonce, aad)
    }

    pub fn decrypt(
        &self,
        payload: &EncryptedPayload,
        aad: &[u8],
    ) -> Result<SecretString, SecretError> {
        let cipher = Aes256Gcm::new_from_slice(self.key.as_bytes())
            .map_err(|_| SecretError::InvalidMasterKey)?;
        let gcm_nonce = Nonce::from_slice(&payload.nonce);
        let plaintext_bytes = cipher
            .decrypt(
                gcm_nonce,
                Payload {
                    msg: &payload.ciphertext,
                    aad,
                },
            )
            .map_err(|_| SecretError::DecryptionFailed)?;

        let plaintext =
            String::from_utf8(plaintext_bytes).map_err(|_| SecretError::DecryptionFailed)?;
        SecretString::new(plaintext)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::sync::{Arc, Mutex};
    use tracing_subscriber::fmt::MakeWriter;

    #[derive(Clone, Default)]
    struct BufferWriter(Arc<Mutex<Vec<u8>>>);

    impl Write for BufferWriter {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().expect("lock").extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl<'a> MakeWriter<'a> for BufferWriter {
        type Writer = BufferWriter;
        fn make_writer(&'a self) -> Self::Writer {
            self.clone()
        }
    }

    fn test_master_key() -> MasterKey {
        MasterKey::parse("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
            .expect("valid 32-byte hex key")
    }

    #[test]
    fn secret_string_and_master_key_never_leak_plaintext_in_debug_display_or_tracing() {
        let raw_secret = "radius-super-secret-998877";
        let secret = SecretString::new(raw_secret).expect("valid secret");
        let key = test_master_key();

        assert_eq!(format!("{secret:?}"), REDACTED_PLACEHOLDER);
        assert_eq!(format!("{secret}"), REDACTED_PLACEHOLDER);
        assert!(!format!("{secret:?}").contains(raw_secret));
        assert!(!format!("{secret}").contains(raw_secret));

        assert_eq!(format!("{key:?}"), REDACTED_PLACEHOLDER);
        assert_eq!(format!("{key}"), REDACTED_PLACEHOLDER);
        assert!(!format!("{key:?}").contains("0123456789abcdef"));

        let buf = BufferWriter::default();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(buf.clone())
            .json()
            .finish();

        tracing::subscriber::with_default(subscriber, || {
            tracing::info!(secret_dbg = ?secret, secret_disp = %secret, key_dbg = ?key, "audit check");
        });

        let log_out = String::from_utf8(buf.0.lock().expect("lock").clone()).expect("utf8");
        assert!(
            !log_out.contains(raw_secret),
            "tracing leaked secret: {log_out}"
        );
        assert!(log_out.contains(REDACTED_PLACEHOLDER));
    }

    #[test]
    fn aes_256_gcm_encrypt_decrypt_roundtrip_and_tamper_detection() {
        let cipher = SecretCipher::new(test_master_key());
        let plaintext = SecretString::new("mikrotik-api-pass-2026!").expect("secret");
        let aad = b"branch:mdn-01:bras_api_credential";

        let encrypted = cipher
            .encrypt_random(&plaintext, aad)
            .expect("encryption should succeed");
        assert_ne!(encrypted.ciphertext, plaintext.expose_secret().as_bytes());
        assert_eq!(encrypted.nonce.len(), AES_GCM_NONCE_LEN);

        let decrypted = cipher
            .decrypt(&encrypted, aad)
            .expect("decryption should succeed");
        assert_eq!(decrypted.expose_secret(), "mikrotik-api-pass-2026!");

        // Wrong AAD must fail
        assert!(matches!(
            cipher.decrypt(&encrypted, b"wrong-aad"),
            Err(SecretError::DecryptionFailed)
        ));

        // Tampered ciphertext must fail
        let mut tampered = encrypted.clone();
        tampered.ciphertext[0] ^= 0xFF;
        assert!(matches!(
            cipher.decrypt(&tampered, aad),
            Err(SecretError::DecryptionFailed)
        ));

        // Wrong key must fail
        let other_key =
            MasterKey::parse("fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210")
                .expect("other key");
        let other_cipher = SecretCipher::new(other_key);
        assert!(matches!(
            other_cipher.decrypt(&encrypted, aad),
            Err(SecretError::DecryptionFailed)
        ));
    }

    #[test]
    fn master_key_supports_base64_and_rejects_short_keys() {
        // 32 zero bytes in standard base64
        let b64 = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";
        let parsed = MasterKey::parse(b64).expect("valid base64 32-byte key");
        assert_eq!(parsed.as_bytes(), &[0u8; 32]);

        assert!(matches!(
            MasterKey::parse("too-short"),
            Err(SecretError::InvalidMasterKey)
        ));
    }
}
