//! Scheduled ingestion, market snapshot and editorial jobs.

use chrono::{DateTime, Timelike, Utc};
use fin_ai_news_pulse_core::{
    ai::{
        editorial::{EditionType, generate_editorial_post},
        llm::LlmClient,
    },
    config::{ConfigError, Settings, SourcesConfig},
    domain::{analyzer::enrich_articles, text::take_chars},
    dto::EditorialResponse,
    ingestion::{FeedHealth, IngestionMetrics, assemble_ingestion},
    market::{fetch_quotes, market_mood},
};
use futures_util::future::join_all;
use reqwest::header;
use serde_json::json;
use worker::{Env, Result};

use crate::store;

const SOURCES_YAML: &str = include_str!("../../../config/sources.yaml");

fn env_value(env: &Env, name: &str) -> Option<String> {
    env.var(name)
        .ok()
        .map(|value| value.to_string())
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

/// Build settings from Cloudflare `[vars]` and secrets.
///
/// Secrets such as `GEMINI_API_KEY` are read through the Worker environment;
/// there are no hardcoded credentials. A missing LLM credential degrades to
/// the deterministic offline editorial renderer instead of failing requests.
pub fn settings(env: &Env) -> Result<Settings> {
    match Settings::from_lookup(|name| env_value(env, name)) {
        Ok(settings) => Ok(settings),
        Err(ConfigError::MissingCredential { provider, variable }) => {
            worker::console_warn!(
                "{provider} provider selected but {variable} is not configured; using the offline editorial renderer"
            );
            Settings::from_lookup(|name| {
                if name == "LLM_PROVIDER" {
                    Some("none".to_owned())
                } else {
                    env_value(env, name)
                }
            })
            .map_err(|error| worker::Error::from(error.to_string()))
        }
        Err(error) => Err(worker::Error::from(error.to_string())),
    }
}

fn sources() -> Result<SourcesConfig> {
    SourcesConfig::from_yaml_str(SOURCES_YAML)
        .map_err(|error| worker::Error::from(error.to_string()))
}

pub struct RefreshReport {
    pub fetched: usize,
    pub inserted: u64,
    pub health: Vec<FeedHealth>,
}

async fn fetch_feeds(
    sources: &SourcesConfig,
    settings: &Settings,
) -> Vec<std::result::Result<String, String>> {
    let client = match reqwest::Client::builder()
        .user_agent(&settings.user_agent)
        .build()
    {
        Ok(client) => client,
        Err(error) => {
            return sources
                .feeds
                .iter()
                .map(|_| Err(format!("HttpClientError: {error}")))
                .collect();
        }
    };

    let requests = sources.feeds.iter().map(|source| {
        let client = client.clone();
        let url = source.url.clone();
        async move {
            let response = client
                .get(&url)
                .header(
                    header::ACCEPT,
                    "application/rss+xml, application/atom+xml, application/xml, text/xml;q=0.9, */*;q=0.1",
                )
                .send()
                .await
                .map_err(|error| format!("HttpError: {error}"))?;
            let status = response.status();
            if !status.is_success() {
                return Err(format!("HttpStatusError: {status}"));
            }
            let bytes = response
                .bytes()
                .await
                .map_err(|error| format!("HttpBodyError: {error}"))?;
            Ok(String::from_utf8_lossy(&bytes).into_owned())
        }
    });
    join_all(requests)
        .await
        .into_iter()
        .map(|result| result.map_err(|error| take_chars(&error, 200)))
        .collect()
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

/// Fetch every configured feed, enrich articles, persist them to D1 and refresh
/// the cached market snapshot.
pub async fn refresh_all(env: &Env, now: DateTime<Utc>) -> Result<RefreshReport> {
    let settings = settings(env)?;
    let sources = sources()?;
    let db = env.d1("DB")?;

    let outcomes = fetch_feeds(&sources, &settings).await;
    let batch = assemble_ingestion(&sources, &settings, now, outcomes);
    let fetched = batch.articles.len();
    let health = batch.health.clone();
    let run_id = store::start_ingestion_run(&db, now).await?;

    let finished_at = Utc::now();
    let enriched = enrich_articles(&batch.articles, &settings, finished_at);
    let dropped_relevance = enriched
        .articles
        .iter()
        .filter(|article| !article.on_topic)
        .count();
    let metrics = IngestionMetrics {
        items_dropped_relevance: i64::try_from(dropped_relevance).unwrap_or(i64::MAX),
        ..batch.metrics
    };
    let detail = health_detail(&health);
    let fetched_i64 = i64::try_from(fetched).unwrap_or(i64::MAX);

    let persistence = async {
        let inserted = store::upsert_articles(&db, &enriched.articles).await?;
        store::upsert_story_clusters(&db, &enriched.clusters).await?;
        Ok::<u64, worker::Error>(inserted)
    }
    .await;

    let inserted = match persistence {
        Ok(inserted) => inserted,
        Err(error) => {
            let error_detail = error.to_string();
            let completion = store::IngestionCompletion {
                finished_at,
                fetched: fetched_i64,
                inserted: 0,
                status: "error",
                detail: &error_detail,
                items_in_window: metrics.items_in_window,
                items_dropped_age: metrics.items_dropped_age,
                items_dropped_relevance: metrics.items_dropped_relevance,
            };
            let _ = store::finish_ingestion_run(&db, run_id, &completion).await;
            return Err(error);
        }
    };

    let completion = store::IngestionCompletion {
        finished_at,
        fetched: fetched_i64,
        inserted: i64::try_from(inserted).unwrap_or(i64::MAX),
        status: "ok",
        detail: &detail,
        items_in_window: metrics.items_in_window,
        items_dropped_age: metrics.items_dropped_age,
        items_dropped_relevance: metrics.items_dropped_relevance,
    };
    store::finish_ingestion_run(&db, run_id, &completion).await?;

    if settings.market_enabled {
        let quotes = fetch_quotes(&settings).await;
        if !quotes.is_empty() {
            let mood = market_mood(&quotes);
            let payload = json!({
                "quotes": &quotes,
                "mood": &mood,
            });
            if let Err(error) = store::save_market_snapshot(&db, &payload, finished_at).await {
                worker::console_warn!("market snapshot save failed: {error}");
            }
        }
    }

    Ok(RefreshReport {
        fetched,
        inserted,
        health,
    })
}

fn tail(items: &[String], limit: usize) -> Vec<String> {
    items.iter().rev().take(limit).rev().cloned().collect()
}

/// Generate and persist one Morning Call or Closing Bell edition in D1.
pub async fn generate_edition(
    env: &Env,
    edition: EditionType,
    use_market: bool,
    now: DateTime<Utc>,
) -> Result<EditorialResponse> {
    let settings = settings(env)?;
    let db = env.d1("DB")?;

    let articles = store::query_feed(
        &db,
        &store::FeedFilters {
            limit: 60,
            ..store::FeedFilters::default()
        },
        now,
    )
    .await?;

    let mut feedback = store::list_editorial_feedback(&db, 25).await?;
    feedback.reverse();
    let mut learned = store::list_style_rules(&db, Some(edition.as_str()), 20).await?;
    learned.reverse();

    let quotes = if use_market {
        store::latest_market_snapshot(&db)
            .await?
            .map_or_else(Vec::new, |(_, quotes)| quotes)
    } else {
        Vec::new()
    };

    let client = LlmClient::new(&settings);
    let draft = generate_editorial_post(
        &client, edition, &articles, &feedback, &quotes, &learned, now,
    )
    .await;
    let saved = store::save_editorial_post(&db, &draft.to_post_draft(), now).await?;

    Ok(EditorialResponse {
        id: saved.id,
        edition_type: saved.edition_type,
        edition_date: saved.edition_date,
        headline: saved.headline,
        body_markdown: saved.body_markdown,
        feedback_rules: tail(&feedback, 12),
        learned_rules: tail(&learned, 12),
        provider: saved.provider,
        quality_issues: draft.quality_issues,
        market_snapshot: draft.market_snapshot,
        sections: draft.sections,
        version: saved.version.max(1),
        updated_at: saved.updated_at.to_rfc3339(),
    })
}

/// Cron entry point: refresh feeds/market, then generate the edition matching
/// the São Paulo trading day. Times are UTC: 09:00 -> Morning Call, 20:00 ->
/// Closing Bell.
pub async fn run_scheduled(env: &Env, now: DateTime<Utc>) {
    let edition = if now.hour() < 12 {
        EditionType::MorningCall
    } else {
        EditionType::ClosingBell
    };

    match refresh_all(env, now).await {
        Ok(report) => worker::console_log!(
            "Scheduled ingestion finished: fetched {} · inserted {} · {} feeds checked",
            report.fetched,
            report.inserted,
            report.health.len()
        ),
        Err(error) => worker::console_error!("Scheduled ingestion failed: {error}"),
    }

    match generate_edition(env, edition, true, now).await {
        Ok(response) => worker::console_log!(
            "Scheduled editorial generated: {} (v{})",
            response.headline,
            response.version
        ),
        Err(error) => worker::console_error!("Scheduled editorial failed: {error}"),
    }
}
