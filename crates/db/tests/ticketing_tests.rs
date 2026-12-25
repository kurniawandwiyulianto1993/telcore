use chrono::Duration;
use sqlx::PgPool;
use telcore_core::{
    CommentVisibility, ImpactLevel, SlaEscalationLevel, TicketStatus, TicketType, UrgencyLevel,
};
use telcore_db::ticketing::*;
use telcore_db::DbError;

#[sqlx::test(migrations = "./migrations")]
async fn ticketing_sla_pause_escalation_and_internal_note_isolation(pool: PgPool) {
    // Create P1 Incident (High x High -> P1 -> 24x7, 240 min resolution)
    let inc = create_ticket(
        &pool,
        CreateTicketInput {
            ticket_type: TicketType::Incident,
            category: "fiber_cut".into(),
            subject: "Putus kabel feeder ODC-01".into(),
            description: "LOS merah pada ONT pelanggan".into(),
            impact: ImpactLevel::High,
            urgency: UrgencyLevel::High,
            branch_id: None,
            customer_id: None,
            subscription_id: None,
            serialized_device_id: None,
            sla_policy_code: None,
            assigned_to: None,
            created_by: None,
        },
    )
    .await
    .expect("incident");
    assert_eq!(inc.priority, "p1");
    assert_eq!(inc.resolution_target_minutes, 240);
    assert!(inc.ticket_number.starts_with("INC-"));

    // Reject cross-type category (ServiceRequest using fiber_cut)
    let bad_sr = create_ticket(
        &pool,
        CreateTicketInput {
            ticket_type: TicketType::ServiceRequest,
            category: "fiber_cut".into(),
            subject: "Salah kategori".into(),
            description: "Harus ditolak".into(),
            impact: ImpactLevel::Low,
            urgency: UrgencyLevel::Low,
            branch_id: None,
            customer_id: None,
            subscription_id: None,
            serialized_device_id: None,
            sla_policy_code: None,
            assigned_to: None,
            created_by: None,
        },
    )
    .await;
    assert!(matches!(bad_sr, Err(DbError::Validation(_))));

    // Add INTERNAL note -> MUST NOT enqueue customer notification outbox event!
    let internal = add_ticket_comment(
        &pool,
        inc.id,
        AddTicketCommentInput {
            visibility: CommentVisibility::Internal,
            body: "Internal NOC: OTDR menunjukkan putus di 420m, jangan info vendor dulu".into(),
            author_id: None,
            trace_id: "trace-internal-1".into(),
        },
    )
    .await
    .expect("internal note");
    assert!(!internal.customer_notified);

    let notif_count_after_internal: i64 = sqlx::query_scalar!(
        r#"
            SELECT COUNT(*)::bigint AS "cnt!"
            FROM outbox_events
            WHERE aggregate_id = $1 AND subject = 'telcore.ticketing.customer_notification'
            "#,
        inc.id.to_string()
    )
    .fetch_one(&pool)
    .await
    .expect("count");
    assert_eq!(notif_count_after_internal, 0);

    // Add PUBLIC comment -> MUST enqueue customer notification outbox event
    let public = add_ticket_comment(
        &pool,
        inc.id,
        AddTicketCommentInput {
            visibility: CommentVisibility::Public,
            body: "Tim teknisi sedang menuju lokasi untuk penyambungan kabel.".into(),
            author_id: None,
            trace_id: "trace-public-1".into(),
        },
    )
    .await
    .expect("public comment");
    assert!(public.customer_notified);

    let notif_count_after_public: i64 = sqlx::query_scalar!(
        r#"
            SELECT COUNT(*)::bigint AS "cnt!"
            FROM outbox_events
            WHERE aggregate_id = $1 AND subject = 'telcore.ticketing.customer_notification'
            "#,
        inc.id.to_string()
    )
    .fetch_one(&pool)
    .await
    .expect("count");
    assert_eq!(notif_count_after_public, 1);

    // Customer-facing comment list excludes internal notes
    let public_only = list_ticket_comments(&pool, inc.id, false)
        .await
        .expect("public only");
    assert_eq!(public_only.len(), 1);
    assert_eq!(public_only[0].visibility, "public");

    // Transition to InProgress -> PendingCustomer (pauses SLA) -> InProgress (resumes SLA)
    transition_ticket(
        &pool,
        inc.id,
        TransitionTicketInput {
            to_status: TicketStatus::InProgress,
            assigned_to: None,
            pause_reason: None,
            actor_id: None,
        },
    )
    .await
    .expect("in_progress");
    transition_ticket(
        &pool,
        inc.id,
        TransitionTicketInput {
            to_status: TicketStatus::PendingCustomer,
            assigned_to: None,
            pause_reason: Some("Menunggu akses masuk ke rumah pelanggan".into()),
            actor_id: None,
        },
    )
    .await
    .expect("pending_customer");
    transition_ticket(
        &pool,
        inc.id,
        TransitionTicketInput {
            to_status: TicketStatus::InProgress,
            assigned_to: None,
            pause_reason: None,
            actor_id: None,
        },
    )
    .await
    .expect("resume");

    // Evaluate SLA at +190 minutes (190/240 = 79.17% -> triggers 75% escalation once)
    let eval75 = evaluate_and_record_ticket_sla(
        &pool,
        inc.id,
        Some(inc.created_at + Duration::minutes(190)),
        "trace-sla-75",
    )
    .await
    .expect("eval75");
    assert_eq!(
        eval75.resolution_sla.escalation_level,
        SlaEscalationLevel::Warning75
    );
    assert!(eval75.escalation_75_triggered_now);
    assert!(!eval75.escalation_90_triggered_now);

    // Evaluate SLA at +220 minutes (220/240 = 91.67% -> triggers 90% escalation once, 75% not duplicated)
    let eval90 = evaluate_and_record_ticket_sla(
        &pool,
        inc.id,
        Some(inc.created_at + Duration::minutes(220)),
        "trace-sla-90",
    )
    .await
    .expect("eval90");
    assert_eq!(
        eval90.resolution_sla.escalation_level,
        SlaEscalationLevel::Critical90
    );
    assert!(!eval90.escalation_75_triggered_now);
    assert!(eval90.escalation_90_triggered_now);

    // Attachment upload
    let att = add_ticket_attachment(
        &pool,
        inc.id,
        AddTicketAttachmentInput {
            comment_id: Some(public.id),
            file_name: "otdr-trace.png".into(),
            content_type: "image/png".into(),
            storage_key: "tickets/2026/otdr-trace.png".into(),
            size_bytes: 24576,
            uploaded_by: None,
        },
    )
    .await
    .expect("attachment");
    assert_eq!(att.file_name, "otdr-trace.png");
}
