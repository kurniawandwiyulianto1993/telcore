use sqlx::PgPool;
use telcore_core::BranchCode;
use telcore_db::platform::branches::*;
use telcore_db::DbError;

#[sqlx::test(migrations = "./migrations")]
async fn branch_crud_enforces_unique_code_and_active_status(pool: PgPool) {
    let created = BranchRepo::create(
        &pool,
        CreateBranchInput {
            code: BranchCode::parse("mdn-01").expect("code"),
            name: "POP Medan Maimun".to_string(),
            region: Some("Sumatera Utara".to_string()),
            address: Some("Jl. Brigjen Katamso No. 1".to_string()),
        },
    )
    .await
    .expect("create branch");

    assert_eq!(created.code, "MDN-01");
    assert!(created.is_active);

    // Duplicate code must fail with Conflict
    let dup = BranchRepo::create(
        &pool,
        CreateBranchInput {
            code: BranchCode::parse("MDN-01").expect("dup code"),
            name: "Duplicate Branch".to_string(),
            region: None,
            address: None,
        },
    )
    .await;
    assert!(matches!(dup, Err(DbError::Conflict(_))));

    // Deactivate and verify active_only filtering
    let deactivated = BranchRepo::set_active(&pool, created.id, false)
        .await
        .expect("deactivate")
        .expect("branch exists");
    assert!(!deactivated.is_active);

    let active_list = BranchRepo::list(&pool, Some(true))
        .await
        .expect("list active");
    assert!(active_list.is_empty());

    let inactive_list = BranchRepo::list(&pool, Some(false))
        .await
        .expect("list inactive");
    assert_eq!(inactive_list.len(), 1);
    assert_eq!(inactive_list[0].id, created.id);

    // Update name and re-activate
    let updated = BranchRepo::update(
        &pool,
        created.id,
        UpdateBranchInput {
            name: Some("POP Medan Pusat".to_string()),
            is_active: Some(true),
            ..Default::default()
        },
    )
    .await
    .expect("update")
    .expect("branch exists");
    assert_eq!(updated.name, "POP Medan Pusat");
    assert!(updated.is_active);

    // Delete
    let deleted = BranchRepo::delete(&pool, created.id).await.expect("delete");
    assert!(deleted);
    assert!(BranchRepo::get_by_id(&pool, created.id)
        .await
        .expect("get")
        .is_none());
}

use telcore_core::{MasterKey, SecretKind, SecretString};
use telcore_db::platform::secrets::EncryptedSecretStore;

#[sqlx::test(migrations = "./migrations")]
async fn deleting_branch_with_referenced_secret_returns_conflict(pool: PgPool) {
    let branch = BranchRepo::create(
        &pool,
        CreateBranchInput {
            code: BranchCode::parse("POP-FK").expect("code"),
            name: "POP With Secret".to_string(),
            region: None,
            address: None,
        },
    )
    .await
    .expect("create branch");

    let key = MasterKey::parse("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
        .expect("key");
    let store = EncryptedSecretStore::new(pool.clone(), key);
    store
        .put_secret(
            Some(branch.id),
            "radius-fk-test",
            SecretKind::RadiusSecret,
            &SecretString::new("secret-value").expect("secret"),
        )
        .await
        .expect("put secret");

    let res = BranchRepo::delete(&pool, branch.id).await;
    assert!(
        matches!(res, Err(DbError::Conflict(_))),
        "expected DbError::Conflict on FK violation (23503), got: {res:?}"
    );
}
