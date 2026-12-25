use anyhow::{bail, Context, Result};
use serde::Serialize;
use sqlx::{PgPool, Row};
use telcore_core::{
    decrypt_mfa_material, encrypt_mfa_material, hash_password, EncryptedPayload, MasterKey,
    SecretCipher, SecretError, SecretString, AES_GCM_NONCE_LEN,
};
use telcore_db::platform::auth::{AuthRepo, CreateUserInput};
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliCommand {
    BootstrapAdmin {
        username: String,
        email: String,
        password: String,
        full_name: String,
    },
    RotateMasterKey,
    HealthAudit,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum BootstrapAdminOutcome {
    Created { user_id: Uuid, username: String },
    AlreadyExists { username: String, email: String },
}

#[derive(Debug, Default, Clone, Serialize, PartialEq, Eq)]
pub struct KeyRotationReport {
    pub encrypted_secrets_rotated: usize,
    pub mfa_totp_rotated: usize,
    pub mfa_recovery_codes_rotated: usize,
    pub oidc_providers_rotated: usize,
    pub webhook_subscriptions_rotated: usize,
}

impl KeyRotationReport {
    pub fn total(&self) -> usize {
        self.encrypted_secrets_rotated
            + self.mfa_totp_rotated
            + self.mfa_recovery_codes_rotated
            + self.oidc_providers_rotated
            + self.webhook_subscriptions_rotated
    }
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct HealthAuditReport {
    pub database_ok: bool,
    pub applied_migrations: i64,
    pub outbox_pending: i64,
    pub outbox_dead_letter: i64,
    pub outbox_published: i64,
}

fn secret_aad(branch_id: Option<Uuid>, name: &str, kind: &str) -> Vec<u8> {
    let branch_part = branch_id
        .map(|id| id.to_string())
        .unwrap_or_else(|| "global".to_string());
    format!("telcore:secret:v1:{branch_part}:{kind}:{name}").into_bytes()
}

fn take_flag(args: &[String], flag: &str) -> Option<String> {
    let mut i = 0;
    while i < args.len() {
        if args[i] == flag {
            return args.get(i + 1).cloned();
        }
        if let Some(val) = args[i].strip_prefix(&format!("{flag}=")) {
            return Some(val.to_string());
        }
        i += 1;
    }
    None
}

pub fn parse_cli_command<F>(args: &[String], env_lookup: F) -> Result<CliCommand>
where
    F: Fn(&str) -> Option<String>,
{
    let Some(subcommand) = args.first().map(String::as_str) else {
        bail!("usage: telcore-ctl <bootstrap-admin|rotate-master-key|health-audit> [options]");
    };
    let rest = &args[1..];

    match subcommand {
        "bootstrap-admin" => {
            let username = take_flag(rest, "--username")
                .or_else(|| env_lookup("ADMIN_USERNAME"))
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| anyhow::anyhow!("missing --username or ADMIN_USERNAME"))?;
            let email = take_flag(rest, "--email")
                .or_else(|| env_lookup("ADMIN_EMAIL"))
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| anyhow::anyhow!("missing --email or ADMIN_EMAIL"))?;
            let password = take_flag(rest, "--password")
                .or_else(|| env_lookup("ADMIN_PASSWORD"))
                .filter(|s| s.len() >= 8)
                .ok_or_else(|| {
                    anyhow::anyhow!("missing --password or ADMIN_PASSWORD (min 8 chars)")
                })?;
            let full_name = take_flag(rest, "--full-name")
                .or_else(|| env_lookup("ADMIN_FULL_NAME"))
                .unwrap_or_else(|| "Super Administrator".to_string());

            Ok(CliCommand::BootstrapAdmin {
                username: username.trim().to_string(),
                email: email.trim().to_string(),
                password,
                full_name: full_name.trim().to_string(),
            })
        }
        "rotate-master-key" => Ok(CliCommand::RotateMasterKey),
        "health-audit" => Ok(CliCommand::HealthAudit),
        other => bail!("unknown subcommand '{other}'. Expected: bootstrap-admin, rotate-master-key, or health-audit"),
    }
}

/// Idempotently creates the initial `super_admin` account if no user with the same
/// username or email already exists.
pub async fn bootstrap_admin(
    pool: &PgPool,
    username: &str,
    email: &str,
    password: &str,
    full_name: &str,
) -> Result<BootstrapAdminOutcome> {
    let existing: Option<(Uuid,)> =
        sqlx::query_as("SELECT id FROM users WHERE LOWER(username) = LOWER($1) OR LOWER(email) = LOWER($2) LIMIT 1")
            .bind(username.trim())
            .bind(email.trim())
            .fetch_optional(pool)
            .await
            .context("check existing admin user")?;

    if existing.is_some() {
        return Ok(BootstrapAdminOutcome::AlreadyExists {
            username: username.trim().to_string(),
            email: email.trim().to_string(),
        });
    }

    let secret = SecretString::new(password.to_string()).context("validate admin password")?;
    let password_hash = hash_password(&secret).context("hash admin password with argon2id")?;

    let created = AuthRepo::create_user(
        pool,
        CreateUserInput {
            username: username.trim().to_string(),
            email: email.trim().to_string(),
            password_hash,
            full_name: full_name.trim().to_string(),
            role_slugs: vec!["super_admin".to_string()],
            branch_ids: vec![],
            all_branches: true,
        },
    )
    .await
    .context("create super_admin user")?;

    Ok(BootstrapAdminOutcome::Created {
        user_id: created.id,
        username: created.username,
    })
}

/// Re-encrypts every master-key-protected secret across all 5 encrypted tables
/// inside a single atomic PostgreSQL transaction.
pub async fn rotate_master_key(
    pool: &PgPool,
    old_key: &MasterKey,
    new_key: &MasterKey,
) -> Result<KeyRotationReport> {
    let old_cipher = SecretCipher::new(old_key.clone());
    let new_cipher = SecretCipher::new(new_key.clone());
    let mut tx = pool.begin().await.context("begin rotation transaction")?;
    let mut report = KeyRotationReport::default();

    // 1. encrypted_secrets
    let secret_rows =
        sqlx::query("SELECT id, branch_id, name, kind, ciphertext, nonce FROM encrypted_secrets")
            .fetch_all(&mut *tx)
            .await
            .context("fetch encrypted_secrets")?;
    for row in secret_rows {
        let id: Uuid = row.try_get("id")?;
        let branch_id: Option<Uuid> = row.try_get("branch_id")?;
        let name: String = row.try_get("name")?;
        let kind: String = row.try_get("kind")?;
        let ciphertext: Vec<u8> = row.try_get("ciphertext")?;
        let nonce_vec: Vec<u8> = row.try_get("nonce")?;
        let nonce: [u8; AES_GCM_NONCE_LEN] = nonce_vec
            .try_into()
            .map_err(|_| SecretError::InvalidNonce)
            .context("invalid nonce in encrypted_secrets")?;
        let aad = secret_aad(branch_id, &name, &kind);
        let plaintext = old_cipher
            .decrypt(&EncryptedPayload { ciphertext, nonce }, &aad)
            .with_context(|| format!("decrypt encrypted_secrets row {id}"))?;
        let reencrypted = new_cipher
            .encrypt_random(&plaintext, &aad)
            .with_context(|| format!("re-encrypt encrypted_secrets row {id}"))?;
        sqlx::query(
            "UPDATE encrypted_secrets SET ciphertext = $1, nonce = $2, key_version = key_version + 1, updated_at = NOW() WHERE id = $3",
        )
        .bind(&reencrypted.ciphertext)
        .bind(reencrypted.nonce.as_slice())
        .bind(id)
        .execute(&mut *tx)
        .await?;
        report.encrypted_secrets_rotated += 1;
    }

    // 2. user_mfa_totp
    let totp_rows =
        sqlx::query("SELECT user_id, secret_ciphertext, secret_nonce FROM user_mfa_totp")
            .fetch_all(&mut *tx)
            .await
            .context("fetch user_mfa_totp")?;
    for row in totp_rows {
        let user_id: Uuid = row.try_get("user_id")?;
        let ct: Vec<u8> = row.try_get("secret_ciphertext")?;
        let nonce: Vec<u8> = row.try_get("secret_nonce")?;
        let plaintext = decrypt_mfa_material(old_key, &ct, &nonce)
            .with_context(|| format!("decrypt user_mfa_totp row for user {user_id}"))?;
        let (new_ct, new_nonce) = encrypt_mfa_material(new_key, plaintext.expose_secret())
            .with_context(|| format!("re-encrypt user_mfa_totp row for user {user_id}"))?;
        sqlx::query(
            "UPDATE user_mfa_totp SET secret_ciphertext = $1, secret_nonce = $2, updated_at = NOW() WHERE user_id = $3",
        )
        .bind(&new_ct)
        .bind(&new_nonce)
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
        report.mfa_totp_rotated += 1;
    }

    // 3. user_mfa_recovery_codes
    let rec_rows =
        sqlx::query("SELECT id, code_ciphertext, code_nonce FROM user_mfa_recovery_codes")
            .fetch_all(&mut *tx)
            .await
            .context("fetch user_mfa_recovery_codes")?;
    for row in rec_rows {
        let id: Uuid = row.try_get("id")?;
        let ct: Vec<u8> = row.try_get("code_ciphertext")?;
        let nonce: Vec<u8> = row.try_get("code_nonce")?;
        let plaintext = decrypt_mfa_material(old_key, &ct, &nonce)
            .with_context(|| format!("decrypt user_mfa_recovery_codes row {id}"))?;
        let (new_ct, new_nonce) = encrypt_mfa_material(new_key, plaintext.expose_secret())
            .with_context(|| format!("re-encrypt user_mfa_recovery_codes row {id}"))?;
        sqlx::query(
            "UPDATE user_mfa_recovery_codes SET code_ciphertext = $1, code_nonce = $2 WHERE id = $3",
        )
        .bind(&new_ct)
        .bind(&new_nonce)
        .bind(id)
        .execute(&mut *tx)
        .await?;
        report.mfa_recovery_codes_rotated += 1;
    }

    // 4. oidc_providers
    let oidc_rows = sqlx::query(
        "SELECT id, verification_key_ciphertext, verification_key_nonce FROM oidc_providers",
    )
    .fetch_all(&mut *tx)
    .await
    .context("fetch oidc_providers")?;
    for row in oidc_rows {
        let id: Uuid = row.try_get("id")?;
        let ct: Vec<u8> = row.try_get("verification_key_ciphertext")?;
        let nonce: Vec<u8> = row.try_get("verification_key_nonce")?;
        let plaintext = decrypt_mfa_material(old_key, &ct, &nonce)
            .with_context(|| format!("decrypt oidc_providers row {id}"))?;
        let (new_ct, new_nonce) = encrypt_mfa_material(new_key, plaintext.expose_secret())
            .with_context(|| format!("re-encrypt oidc_providers row {id}"))?;
        sqlx::query(
            "UPDATE oidc_providers SET verification_key_ciphertext = $1, verification_key_nonce = $2 WHERE id = $3",
        )
        .bind(&new_ct)
        .bind(&new_nonce)
        .bind(id)
        .execute(&mut *tx)
        .await?;
        report.oidc_providers_rotated += 1;
    }

    // 5. webhook_subscriptions
    let webhook_rows = sqlx::query(
        "SELECT id, signing_secret_ciphertext, signing_secret_nonce FROM webhook_subscriptions",
    )
    .fetch_all(&mut *tx)
    .await
    .context("fetch webhook_subscriptions")?;
    for row in webhook_rows {
        let id: Uuid = row.try_get("id")?;
        let ciphertext: Vec<u8> = row.try_get("signing_secret_ciphertext")?;
        let nonce_vec: Vec<u8> = row.try_get("signing_secret_nonce")?;
        let nonce: [u8; AES_GCM_NONCE_LEN] = nonce_vec
            .try_into()
            .map_err(|_| SecretError::InvalidNonce)
            .context("invalid nonce in webhook_subscriptions")?;
        let plaintext = old_cipher
            .decrypt(
                &EncryptedPayload { ciphertext, nonce },
                b"telcore:webhook-secret",
            )
            .with_context(|| format!("decrypt webhook_subscriptions row {id}"))?;
        let reencrypted = new_cipher
            .encrypt_random(&plaintext, b"telcore:webhook-secret")
            .with_context(|| format!("re-encrypt webhook_subscriptions row {id}"))?;
        sqlx::query(
            "UPDATE webhook_subscriptions SET signing_secret_ciphertext = $1, signing_secret_nonce = $2 WHERE id = $3",
        )
        .bind(&reencrypted.ciphertext)
        .bind(reencrypted.nonce.as_slice())
        .bind(id)
        .execute(&mut *tx)
        .await?;
        report.webhook_subscriptions_rotated += 1;
    }

    tx.commit().await.context("commit rotation transaction")?;
    Ok(report)
}

/// Checks database connectivity, applied migration count, and outbox event status counts.
pub async fn health_audit(pool: &PgPool) -> Result<HealthAuditReport> {
    let ping: (i32,) = sqlx::query_as("SELECT 1")
        .fetch_one(pool)
        .await
        .context("database ping")?;

    let applied_migrations: (i64,) =
        sqlx::query_as("SELECT COUNT(*)::BIGINT FROM _sqlx_migrations WHERE success = true")
            .fetch_one(pool)
            .await
            .unwrap_or((0,));

    let outbox_rows =
        sqlx::query("SELECT status, COUNT(*)::BIGINT AS cnt FROM outbox_events GROUP BY status")
            .fetch_all(pool)
            .await
            .context("query outbox_events status counts")?;

    let mut outbox_pending = 0_i64;
    let mut outbox_dead_letter = 0_i64;
    let mut outbox_published = 0_i64;

    for row in outbox_rows {
        let status: String = row.try_get("status")?;
        let cnt: i64 = row.try_get("cnt")?;
        match status.as_str() {
            "pending" => outbox_pending += cnt,
            "dead_letter" | "failed" => outbox_dead_letter += cnt,
            "published" => outbox_published += cnt,
            _ => {}
        }
    }

    Ok(HealthAuditReport {
        database_ok: ping.0 == 1,
        applied_migrations: applied_migrations.0,
        outbox_pending,
        outbox_dead_letter,
        outbox_published,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_bootstrap_admin_from_flags_and_env() {
        let args = vec![
            "bootstrap-admin".to_string(),
            "--username".to_string(),
            "rootadmin".to_string(),
            "--email=root@telcore.id".to_string(),
        ];
        let cmd = parse_cli_command(&args, |key| match key {
            "ADMIN_PASSWORD" => Some("SuperStrong!2026".to_string()),
            _ => None,
        })
        .expect("parse bootstrap-admin");

        assert_eq!(
            cmd,
            CliCommand::BootstrapAdmin {
                username: "rootadmin".to_string(),
                email: "root@telcore.id".to_string(),
                password: "SuperStrong!2026".to_string(),
                full_name: "Super Administrator".to_string(),
            }
        );
    }

    #[test]
    fn parses_rotate_master_key_and_health_audit_and_rejects_unknown() {
        assert_eq!(
            parse_cli_command(&["rotate-master-key".to_string()], |_| None).unwrap(),
            CliCommand::RotateMasterKey
        );
        assert_eq!(
            parse_cli_command(&["health-audit".to_string()], |_| None).unwrap(),
            CliCommand::HealthAudit
        );
        assert!(parse_cli_command(&["unknown".to_string()], |_| None).is_err());
        assert!(parse_cli_command(&[], |_| None).is_err());
    }
}
