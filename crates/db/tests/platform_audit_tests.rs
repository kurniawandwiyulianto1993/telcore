use serde_json::json;
use sqlx::PgPool;
use telcore_db::platform::audit::*;
use uuid::Uuid;

#[sqlx::test(migrations = "./migrations")]
async fn audit_logs_are_append_only_and_reject_update_delete_and_truncate(pool: PgPool) {
    let entry = AuditRepo::append(
        &pool,
        NewAuditLog {
            actor_id: Some(Uuid::new_v4()),
            actor_username: Some("superadmin".to_string()),
            branch_id: None,
            action: "branch.created".to_string(),
            resource_type: "branch".to_string(),
            resource_id: "MDN-01".to_string(),
            ip_address: Some("127.0.0.1".to_string()),
            request_id: "trace-audit-001".to_string(),
            before_payload: None,
            after_payload: Some(json!({"code": "MDN-01", "name": "POP Medan"})),
        },
    )
    .await
    .expect("append audit log");

    assert_eq!(entry.request_id, "trace-audit-001");
    assert_eq!(entry.action, "branch.created");

    // UPDATE must be blocked by DB trigger
    let upd = sqlx::query("UPDATE audit_logs SET action = 'tampered' WHERE id = $1")
        .bind(entry.id)
        .execute(&pool)
        .await;
    assert!(upd.is_err(), "UPDATE on audit_logs must be forbidden");

    // DELETE must be blocked by DB trigger
    let del = sqlx::query("DELETE FROM audit_logs WHERE id = $1")
        .bind(entry.id)
        .execute(&pool)
        .await;
    assert!(del.is_err(), "DELETE on audit_logs must be forbidden");

    // TRUNCATE must be blocked by DB trigger
    let trunc = sqlx::query("TRUNCATE TABLE audit_logs")
        .execute(&pool)
        .await;
    assert!(trunc.is_err(), "TRUNCATE on audit_logs must be forbidden");

    let rows = AuditRepo::list(
        &pool,
        AuditLogFilter {
            request_id: Some("trace-audit-001".to_string()),
            limit: 10,
            ..Default::default()
        },
    )
    .await
    .expect("list audit logs");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, entry.id);
}
