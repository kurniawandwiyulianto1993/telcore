use api_server::admin_cli::{
    bootstrap_admin, health_audit, rotate_master_key, BootstrapAdminOutcome,
};
use sqlx::PgPool;
use telcore_core::{MasterKey, SecretKind, SecretString};
use telcore_db::platform::secrets::EncryptedSecretStore;

#[sqlx::test(migrations = "../../crates/db/migrations")]
async fn bootstrap_admin_is_idempotent_and_health_audit_reports_state(pool: PgPool) {
    let first = bootstrap_admin(
        &pool,
        "ops_super",
        "ops_super@telcore.id",
        "InitialStrong!2026",
        "Ops Super Admin",
    )
    .await
    .expect("first bootstrap");
    assert!(matches!(first, BootstrapAdminOutcome::Created { .. }));

    let second = bootstrap_admin(
        &pool,
        "ops_super",
        "ops_super@telcore.id",
        "DifferentPass!2026",
        "Ops Super Admin",
    )
    .await
    .expect("second bootstrap");
    assert!(matches!(
        second,
        BootstrapAdminOutcome::AlreadyExists { .. }
    ));

    let audit = health_audit(&pool).await.expect("health audit");
    assert!(audit.database_ok);
    assert!(audit.applied_migrations >= 1);
}

#[sqlx::test(migrations = "../../crates/db/migrations")]
async fn rotate_master_key_reencrypts_secrets_atomically(pool: PgPool) {
    let old_key = MasterKey::from_bytes([0x11; 32]);
    let new_key = MasterKey::from_bytes([0x99; 32]);

    let old_store = EncryptedSecretStore::new(pool.clone(), old_key.clone());
    let new_store = EncryptedSecretStore::new(pool.clone(), new_key.clone());

    let meta = old_store
        .put_secret(
            None,
            "bras-core-01-secret",
            SecretKind::RadiusSecret,
            &SecretString::new("radius-super-secret-value").expect("secret"),
        )
        .await
        .expect("store secret with old key");
    assert_eq!(meta.key_version, 1);

    let report = rotate_master_key(&pool, &old_key, &new_key)
        .await
        .expect("rotate master key");
    assert_eq!(report.encrypted_secrets_rotated, 1);

    // Decrypting with old key must now fail
    assert!(old_store.get_secret(meta.id).await.is_err());

    // Decrypting with new key must succeed and preserve plaintext
    let decrypted = new_store
        .get_secret(meta.id)
        .await
        .expect("decrypt with new key")
        .expect("secret row exists");
    assert_eq!(decrypted.expose_secret(), "radius-super-secret-value");
}
