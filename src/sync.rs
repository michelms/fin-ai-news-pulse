//! Native ingestion-to-Worker sync helpers (`fin-ai-news-pulse sync`).

pub use fin_ai_news_pulse_core::sync::{
    SyncIngestionRun, SyncMarketSnapshot, SyncPayload, SyncResponse,
};

use crate::{
    ai::{
        editorial::{EditionType, generate_editorial_post},
        llm::LlmClient,
    },
    config::{Settings, SourcesConfig},
    db::{init_pool, repo},
    ingestion::{IngestionOutcome, refresh_feeds},
    market::{Quote, market_board},
};
use anyhow::{Context, Result, bail};
use chrono::{DateTime, Timelike, Utc};
use serde_json::json;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncEdition {
    Auto,
    MorningCall,
    ClosingBell,
    None,
}

impl SyncEdition {
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim() {
            "auto" => Some(Self::Auto),
            "morning-call" => Some(Self::MorningCall),
            "closing-bell" => Some(Self::ClosingBell),
            "none" => Some(Self::None),
            _ => None,
        }
    }

    #[must_use]
    pub fn resolve(self, now: DateTime<Utc>) -> Option<EditionType> {
        match self {
            Self::Auto => Some(if now.hour() < 12 {
                EditionType::MorningCall
            } else {
                EditionType::ClosingBell
            }),
            Self::MorningCall => Some(EditionType::MorningCall),
            Self::ClosingBell => Some(EditionType::ClosingBell),
            Self::None => None,
        }
    }
}

/// Normalize a Worker base URL into the full `/internal/sync` endpoint.
pub fn sync_endpoint(worker_url: &str) -> Result<String> {
    let trimmed = worker_url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        bail!("worker URL must not be empty");
    }
    let parsed = reqwest::Url::parse(trimmed).context("invalid worker URL")?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        bail!("worker URL must be an absolute HTTP(S) URL with a host");
    }
    Ok(format!("{trimmed}/internal/sync"))
}

/// Run ingestion, enrichment, clustering, optional live market fetch and
/// optional editorial generation locally in an in-memory SQLite database.
pub async fn build_sync_payload(
    settings: &Settings,
    sources: &SourcesConfig,
    edition: SyncEdition,
    now: DateTime<Utc>,
) -> Result<SyncPayload> {
    let pool = init_pool("sqlite::memory:")
        .await
        .context("failed to initialize in-memory database")?;
    let outcome = refresh_feeds(&pool, sources, settings)
        .await
        .context("ingestion failed")?;

    let board = if settings.market_enabled {
        Some(
            market_board(&pool, settings, false)
                .await
                .context("failed to resolve the market board")?,
        )
    } else {
        None
    };
    let market_snapshot = board.as_ref().map(|board| SyncMarketSnapshot {
        captured_at: now,
        payload: json!({
            "quotes": &board.quotes,
            "mood": &board.mood,
        }),
    });
    let quotes: Vec<Quote> = board
        .as_ref()
        .map_or_else(Vec::new, |board| board.quotes.clone());

    let mut editorial_posts = Vec::new();
    if let Some(edition_type) = edition.resolve(now) {
        let articles = repo::query_feed(
            &pool,
            &repo::FeedFilters {
                limit: 60,
                ..repo::FeedFilters::default()
            },
            now,
        )
        .await
        .context("failed to query the feed")?;
        let feedback = repo::list_editorial_feedback(&pool, 25)
            .await
            .context("failed to load feedback")?
            .into_iter()
            .rev()
            .map(|record| record.feedback_note)
            .collect::<Vec<_>>();
        let learned = repo::list_style_rules(&pool, Some(edition_type.as_str()), 20)
            .await
            .context("failed to load style rules")?
            .into_iter()
            .rev()
            .map(|rule| rule.rule)
            .collect::<Vec<_>>();
        let client = LlmClient::new(settings);
        let draft = generate_editorial_post(
            &client,
            edition_type,
            &articles,
            &feedback,
            &quotes,
            &learned,
            now,
        )
        .await;
        editorial_posts.push(draft.to_post_draft());
    }

    let IngestionOutcome {
        run,
        articles,
        clusters,
        ..
    } = outcome;
    let ingestion_run = SyncIngestionRun {
        started_at: run.started_at,
        finished_at: run.finished_at.unwrap_or(now),
        fetched: run.fetched,
        inserted: run.inserted,
        status: run.status,
        detail: run.detail,
        items_in_window: run.items_in_window,
        items_dropped_age: run.items_dropped_age,
        items_dropped_relevance: run.items_dropped_relevance,
    };

    Ok(SyncPayload {
        generated_at: now,
        articles,
        story_clusters: clusters,
        market_snapshot,
        ingestion_run,
        editorial_posts,
    })
}

pub async fn post_sync_payload(
    payload: &SyncPayload,
    endpoint: &str,
    token: &str,
    settings: &Settings,
) -> Result<SyncResponse> {
    let client = reqwest::Client::builder()
        .user_agent(&settings.user_agent)
        .timeout(Duration::from_secs(60))
        .build()
        .context("failed to build HTTP client")?;
    let response = client
        .post(endpoint)
        .bearer_auth(token)
        .json(payload)
        .send()
        .await
        .with_context(|| format!("failed to POST sync payload to {endpoint}"))?;
    let status = response.status();
    let body = response.text().await.unwrap_or_default();
    if !status.is_success() {
        bail!("worker sync failed with HTTP {status}: {body}");
    }
    serde_json::from_str::<SyncResponse>(&body)
        .with_context(|| format!("worker returned invalid sync response: {body}"))
}

pub async fn run_sync(
    settings: &Settings,
    sources: &SourcesConfig,
    url: &str,
    edition: SyncEdition,
    token_env: &str,
    dry_run: bool,
) -> Result<()> {
    let now = Utc::now();
    let payload = build_sync_payload(settings, sources, edition, now).await?;
    if dry_run {
        println!(
            "dry run: articles={} clusters={} editorials={} market_snapshot={}",
            payload.articles.len(),
            payload.story_clusters.len(),
            payload.editorial_posts.len(),
            if payload.market_snapshot.is_some() {
                "yes"
            } else {
                "no"
            }
        );
        return Ok(());
    }
    let endpoint = sync_endpoint(url)?;
    let token = std::env::var(token_env)
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .with_context(|| format!("{token_env} environment variable is not set"))?;
    let response = post_sync_payload(&payload, &endpoint, &token, settings).await?;
    println!(
        "sync ok: articles_upserted={} clusters_upserted={} editorials_upserted={}",
        response.articles_upserted, response.clusters_upserted, response.editorials_upserted
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn utc(hour: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2027, 1, 2, hour, 0, 0)
            .single()
            .expect("valid timestamp")
    }

    #[test]
    fn endpoint_normalization_appends_sync_path() {
        assert_eq!(
            sync_endpoint("https://example.com/").expect("valid URL"),
            "https://example.com/internal/sync"
        );
        assert_eq!(
            sync_endpoint("http://127.0.0.1:8787").expect("valid URL"),
            "http://127.0.0.1:8787/internal/sync"
        );
        for invalid in ["", "/relative", "ftp://example.com", "https://"] {
            assert!(sync_endpoint(invalid).is_err(), "invalid URL {invalid:?}");
        }
    }

    #[test]
    fn edition_choices_resolve_around_utc_schedule() {
        assert_eq!(SyncEdition::parse("auto"), Some(SyncEdition::Auto));
        assert_eq!(
            SyncEdition::parse("morning-call"),
            Some(SyncEdition::MorningCall)
        );
        assert_eq!(
            SyncEdition::parse("closing-bell"),
            Some(SyncEdition::ClosingBell)
        );
        assert_eq!(SyncEdition::parse("none"), Some(SyncEdition::None));
        assert_eq!(SyncEdition::parse("bad"), None);

        assert_eq!(
            SyncEdition::Auto.resolve(utc(9)),
            Some(EditionType::MorningCall)
        );
        assert_eq!(
            SyncEdition::Auto.resolve(utc(20)),
            Some(EditionType::ClosingBell)
        );
        assert_eq!(
            SyncEdition::MorningCall.resolve(utc(20)),
            Some(EditionType::MorningCall)
        );
        assert_eq!(SyncEdition::None.resolve(utc(9)), None);
    }
}
