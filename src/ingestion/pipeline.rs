//! Native persistence wrappers for the shared RSS parsing/enrichment pipeline.

pub(crate) use fin_ai_news_pulse_core::ingestion::assemble_ingestion;
pub use fin_ai_news_pulse_core::ingestion::{
    FeedDocument, FeedHealth, IngestionBatch, IngestionMetrics, ParsedFeed, classify_topic,
    clean_html, ingest_feed_documents, parse_feed, title_key,
};

use crate::{
    config::{Settings, SourcesConfig},
    db::{DbError, repo},
    domain::{
        analyzer::enrich_articles,
        models::{EnrichedArticle, IngestionRun, IngestionRunCompletion, StoryCluster},
        text::take_chars,
    },
};
use chrono::{DateTime, Utc};
use sqlx::SqlitePool;

#[derive(Debug)]
pub struct IngestionOutcome {
    pub run: IngestionRun,
    pub articles: Vec<EnrichedArticle>,
    pub clusters: Vec<StoryCluster>,
    pub health: Vec<FeedHealth>,
    pub newly_inserted: u64,
}

/// Enrich and persist an offline or network-ingested batch and finish its health run.
pub async fn persist_ingestion_batch(
    pool: &SqlitePool,
    settings: &Settings,
    batch: IngestionBatch,
    started_at: DateTime<Utc>,
    finished_at: DateTime<Utc>,
) -> Result<IngestionOutcome, DbError> {
    let run = repo::start_ingestion_run(pool, started_at).await?;
    let fetched = i64::try_from(batch.articles.len()).unwrap_or(i64::MAX);
    let detail = health_detail(&batch.health);
    let enriched = enrich_articles(&batch.articles, settings, finished_at);
    let dropped_relevance = enriched
        .articles
        .iter()
        .filter(|article| !article.on_topic)
        .count();
    let metrics = IngestionMetrics {
        items_dropped_relevance: i64::try_from(dropped_relevance).unwrap_or(i64::MAX),
        ..batch.metrics
    };

    let persistence = async {
        let inserted = repo::upsert_articles(pool, &enriched.articles).await?;
        repo::upsert_story_clusters(pool, &enriched.clusters).await?;
        Ok::<u64, DbError>(inserted)
    }
    .await;

    let inserted = match persistence {
        Ok(inserted) => inserted,
        Err(error) => {
            let completion = IngestionRunCompletion {
                finished_at,
                fetched,
                inserted: 0,
                status: "error".to_owned(),
                detail: error.to_string(),
                items_in_window: metrics.items_in_window,
                items_dropped_age: metrics.items_dropped_age,
                items_dropped_relevance: metrics.items_dropped_relevance,
            };
            let _ = repo::finish_ingestion_run(pool, run.id, &completion).await;
            return Err(error);
        }
    };
    let completion = IngestionRunCompletion {
        finished_at,
        fetched,
        inserted: i64::try_from(inserted).unwrap_or(i64::MAX),
        status: "ok".to_owned(),
        detail,
        items_in_window: metrics.items_in_window,
        items_dropped_age: metrics.items_dropped_age,
        items_dropped_relevance: metrics.items_dropped_relevance,
    };
    let finished = repo::finish_ingestion_run(pool, run.id, &completion)
        .await?
        .ok_or_else(|| DbError::InvalidValue {
            field: "ingestion_run_id",
            value: run.id.to_string(),
        })?;
    Ok(IngestionOutcome {
        run: finished,
        articles: enriched.articles,
        clusters: enriched.clusters,
        health: batch.health,
        newly_inserted: inserted,
    })
}

fn health_detail(health: &[FeedHealth]) -> String {
    let healthy = health.iter().filter(|feed| feed.ok).count();
    let failures = health
        .iter()
        .filter(|feed| !feed.ok)
        .map(|feed| {
            format!(
                "{}[{}]",
                take_chars(&feed.source, 24),
                take_chars(&feed.error, 32)
            )
        })
        .collect::<Vec<_>>()
        .join("; ");
    if failures.is_empty() {
        format!("feeds ok {healthy}/{}", health.len())
    } else {
        format!("feeds ok {healthy}/{}; failures: {failures}", health.len())
    }
}

/// Fetch, enrich, and persist all configured feeds as one fault-tolerant run.
pub async fn refresh_feeds(
    pool: &SqlitePool,
    config: &SourcesConfig,
    settings: &Settings,
) -> Result<IngestionOutcome, DbError> {
    let started_at = Utc::now();
    let batch = super::fetcher::ingest_all_feeds_detailed(config, settings, started_at).await;
    persist_ingestion_batch(pool, settings, batch, started_at, Utc::now()).await
}
