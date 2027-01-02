//! Native persistence wrappers for the shared editorial engine.
//!
//! Planning, prompting, validation and deterministic rendering live in
//! `fin-ai-news-pulse-core` so the Cloudflare Worker can reuse them. This
//! module keeps the SQLx-backed save/generate entry points exposed by the
//! native crate.

pub use fin_ai_news_pulse_core::ai::editorial::*;

use crate::{
    ai::llm::LlmClient,
    config::Settings,
    db::{DbError, repo},
    domain::models::{EditorialPost, EnrichedArticle},
    market::Quote,
};
use chrono::{DateTime, Utc};
use sqlx::SqlitePool;

pub async fn save_editorial_draft(
    pool: &SqlitePool,
    draft: &EditorialDraft,
    now: DateTime<Utc>,
) -> Result<EditorialPost, DbError> {
    repo::save_editorial_post(pool, &draft.to_post_draft(), now).await
}

#[derive(Debug)]
pub struct GeneratedEditorial {
    pub draft: EditorialDraft,
    pub post: EditorialPost,
}

/// Load active SQLite style rules oldest-first, generate one edition, and save it.
/// Repeated saves for the same edition/date use the repository's transactional
/// revision archive and version increment.
pub async fn generate_and_save_editorial(
    pool: &SqlitePool,
    client: &LlmClient,
    edition_type: EditionType,
    articles: &[EnrichedArticle],
    feedback_notes: &[String],
    market_quotes: &[Quote],
    now: DateTime<Utc>,
) -> Result<GeneratedEditorial, DbError> {
    let mut learned = repo::list_style_rules(pool, Some(edition_type.as_str()), 20).await?;
    learned.reverse();
    let learned_rules: Vec<String> = learned.into_iter().map(|rule| rule.rule).collect();
    let draft = generate_editorial_post(
        client,
        edition_type,
        articles,
        feedback_notes,
        market_quotes,
        &learned_rules,
        now,
    )
    .await;
    let post = save_editorial_draft(pool, &draft, now).await?;
    Ok(GeneratedEditorial { draft, post })
}

pub async fn generate_and_save_with_settings(
    pool: &SqlitePool,
    settings: &Settings,
    edition_type: EditionType,
    articles: &[EnrichedArticle],
    feedback_notes: &[String],
    market_quotes: &[Quote],
    now: DateTime<Utc>,
) -> Result<GeneratedEditorial, DbError> {
    let client = LlmClient::new(settings);
    generate_and_save_editorial(
        pool,
        &client,
        edition_type,
        articles,
        feedback_notes,
        market_quotes,
        now,
    )
    .await
}
