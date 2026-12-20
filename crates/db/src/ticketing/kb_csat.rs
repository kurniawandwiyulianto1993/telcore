use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Row};
use telcore_core::{
    aggregate_csat_nps, suggest_kb_articles, CsatNpsAnalytics, CsatNpsSample, KbArticleCandidate,
};
use uuid::Uuid;

use crate::DbError;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateKbArticleInput {
    pub slug: String,
    pub title: String,
    pub category: String,
    pub body_markdown: String,
    pub tags: Vec<String>,
    pub created_by: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KbArticleRecord {
    pub id: Uuid,
    pub slug: String,
    pub title: String,
    pub category: String,
    pub body_markdown: String,
    pub tags: Vec<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubmitCsatNpsInput {
    pub ticket_id: Uuid,
    pub technician_id: Option<Uuid>,
    pub customer_id: Uuid,
    pub channel: String,
    pub csat_score: i32,
    pub nps_score: i32,
    pub feedback: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CsatNpsSurveyRecord {
    pub id: Uuid,
    pub ticket_id: Uuid,
    pub technician_id: Option<Uuid>,
    pub customer_id: Uuid,
    pub channel: String,
    pub csat_score: i32,
    pub nps_score: i32,
    pub feedback: String,
    pub submitted_at: DateTime<Utc>,
}

pub async fn create_kb_article(
    pool: &PgPool,
    input: CreateKbArticleInput,
) -> Result<KbArticleRecord, DbError> {
    let slug = input.slug.trim().to_ascii_lowercase();
    if slug.is_empty() || input.title.trim().is_empty() || input.body_markdown.trim().is_empty() {
        return Err(DbError::Validation(
            "slug, title, dan body_markdown KB wajib diisi".into(),
        ));
    }
    let row = sqlx::query(
        r#"
        INSERT INTO kb_articles (slug, title, category, body_markdown, tags, created_by)
        VALUES ($1, $2, $3, $4, $5, $6)
        RETURNING id, slug, title, category, body_markdown, tags, created_at
        "#,
    )
    .bind(&slug)
    .bind(input.title.trim())
    .bind(input.category.trim().to_ascii_lowercase())
    .bind(input.body_markdown.trim())
    .bind(&input.tags)
    .bind(input.created_by)
    .fetch_one(pool)
    .await
    .map_err(|e| match &e {
        sqlx::Error::Database(db) if db.is_unique_violation() => {
            DbError::Conflict("slug artikel KB sudah terdaftar".into())
        }
        _ => DbError::Sqlx(e),
    })?;

    Ok(KbArticleRecord {
        id: row.get("id"),
        slug: row.get("slug"),
        title: row.get("title"),
        category: row.get("category"),
        body_markdown: row.get("body_markdown"),
        tags: row.get("tags"),
        created_at: row.get("created_at"),
    })
}

pub async fn suggest_kb_for_ticket(
    pool: &PgPool,
    category: &str,
    query_text: &str,
    limit: usize,
) -> Result<Vec<KbArticleCandidate>, DbError> {
    let rows = sqlx::query(
        "SELECT id, slug, title, category, tags FROM kb_articles WHERE is_published = TRUE",
    )
    .fetch_all(pool)
    .await?;

    let articles: Vec<KbArticleCandidate> = rows
        .into_iter()
        .map(|r| KbArticleCandidate {
            id: r.get("id"),
            slug: r.get("slug"),
            title: r.get("title"),
            category: r.get("category"),
            tags: r.get("tags"),
        })
        .collect();

    Ok(suggest_kb_articles(category, query_text, &articles, limit))
}

pub async fn submit_csat_nps_survey(
    pool: &PgPool,
    input: SubmitCsatNpsInput,
) -> Result<CsatNpsSurveyRecord, DbError> {
    let channel = input.channel.trim().to_ascii_lowercase();
    if !matches!(channel.as_str(), "whatsapp" | "email" | "portal") {
        return Err(DbError::Validation(
            "channel survei harus whatsapp, email, atau portal".into(),
        ));
    }
    let _ = aggregate_csat_nps(&[CsatNpsSample {
        csat_score: input.csat_score,
        nps_score: input.nps_score,
    }])
    .map_err(|e| DbError::Validation(e.to_string()))?;

    let row = sqlx::query(
        r#"
        INSERT INTO csat_nps_surveys (ticket_id, technician_id, customer_id, channel, csat_score, nps_score, feedback)
        VALUES ($1, $2, $3, $4, $5, $6, $7)
        RETURNING id, ticket_id, technician_id, customer_id, channel, csat_score, nps_score, feedback, submitted_at
        "#,
    )
    .bind(input.ticket_id)
    .bind(input.technician_id)
    .bind(input.customer_id)
    .bind(&channel)
    .bind(input.csat_score)
    .bind(input.nps_score)
    .bind(input.feedback.trim())
    .fetch_one(pool)
    .await
    .map_err(|e| match &e {
        sqlx::Error::Database(db) if db.is_unique_violation() => {
            DbError::Conflict("survei CSAT/NPS untuk tiket ini sudah tercatat".into())
        }
        _ => DbError::Sqlx(e),
    })?;

    Ok(CsatNpsSurveyRecord {
        id: row.get("id"),
        ticket_id: row.get("ticket_id"),
        technician_id: row.get("technician_id"),
        customer_id: row.get("customer_id"),
        channel: row.get("channel"),
        csat_score: row.get("csat_score"),
        nps_score: row.get("nps_score"),
        feedback: row.get("feedback"),
        submitted_at: row.get("submitted_at"),
    })
}

pub async fn get_csat_nps_analytics(
    pool: &PgPool,
    technician_id: Option<Uuid>,
) -> Result<CsatNpsAnalytics, DbError> {
    let rows = match technician_id {
        Some(tid) => {
            sqlx::query(
                "SELECT csat_score, nps_score FROM csat_nps_surveys WHERE technician_id = $1",
            )
            .bind(tid)
            .fetch_all(pool)
            .await?
        }
        None => {
            sqlx::query("SELECT csat_score, nps_score FROM csat_nps_surveys")
                .fetch_all(pool)
                .await?
        }
    };

    let samples: Vec<CsatNpsSample> = rows
        .into_iter()
        .map(|r| CsatNpsSample {
            csat_score: r.get("csat_score"),
            nps_score: r.get("nps_score"),
        })
        .collect();

    aggregate_csat_nps(&samples).map_err(|e| DbError::Validation(e.to_string()))
}
