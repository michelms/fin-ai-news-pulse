use crate::{
    config::{FeedSource, Settings, SourcesConfig},
    db::{DbError, repo},
    domain::{
        analyzer::enrich_articles,
        models::{
            Article, EnrichedArticle, IngestionRun, IngestionRunCompletion, RegionCode,
            StoryCluster, TopicCode,
        },
        text::{article_id, find_word_span, strip_html, take_chars},
        time::{DayBucket, resolve_day_bucket},
    },
};
use chrono::{DateTime, Utc};
use chrono_tz::America::Sao_Paulo;
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use std::collections::{BTreeMap, BTreeSet};

pub const AI_KEYWORDS: &[&str] = &[
    "ai",
    "artificial intelligence",
    "inteligencia artificial",
    "llm",
    "openai",
    "anthropic",
    "gemini",
    "nvidia",
    "gpu",
    "machine learning",
    "agent",
    "chatgpt",
    "deepseek",
    "copilot",
    "semiconductor",
    "data center",
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FeedHealth {
    pub source: String,
    pub region: RegionCode,
    pub ok: bool,
    pub count: usize,
    pub error: String,
}

impl FeedHealth {
    #[must_use]
    pub fn pending(source: &FeedSource) -> Self {
        Self {
            source: source.name.clone(),
            region: source.region,
            ok: false,
            count: 0,
            error: String::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IngestionMetrics {
    pub items_in_window: i64,
    pub items_dropped_age: i64,
    pub items_dropped_relevance: i64,
}

#[derive(Debug, Clone, Default)]
pub struct IngestionBatch {
    pub articles: Vec<Article>,
    pub health: Vec<FeedHealth>,
    pub metrics: IngestionMetrics,
}

#[derive(Debug, Clone, Default)]
pub struct ParsedFeed {
    pub articles: Vec<Article>,
    pub items_in_window: i64,
    pub items_dropped_age: i64,
}

#[derive(Debug, Clone)]
pub struct FeedDocument {
    pub url: String,
    pub result: Result<String, String>,
}

impl FeedDocument {
    #[must_use]
    pub fn success(url: impl Into<String>, xml: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            result: Ok(xml.into()),
        }
    }

    #[must_use]
    pub fn failure(url: impl Into<String>, error: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            result: Err(error.into()),
        }
    }
}

#[derive(Debug)]
pub struct IngestionOutcome {
    pub run: IngestionRun,
    pub articles: Vec<EnrichedArticle>,
    pub clusters: Vec<StoryCluster>,
    pub health: Vec<FeedHealth>,
    pub newly_inserted: u64,
}

/// Strip tags, decode common XML/HTML entities, and collapse whitespace.
#[must_use]
pub fn clean_html(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    let stripped = strip_html(text);
    decode_entities(&stripped)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn decode_entities(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut remaining = text;
    while let Some(start) = remaining.find('&') {
        output.push_str(&remaining[..start]);
        let after_start = &remaining[start..];
        let Some(end) = after_start.find(';') else {
            output.push_str(after_start);
            return output;
        };
        if end > 32 {
            output.push('&');
            remaining = &after_start[1..];
            continue;
        }
        let entity = &after_start[1..end];
        if let Some(decoded) = named_entity(entity) {
            output.push_str(decoded);
            remaining = &after_start[end + 1..];
        } else if let Some(decoded) = numeric_entity(entity) {
            output.push(decoded);
            remaining = &after_start[end + 1..];
        } else {
            output.push_str(&after_start[..=end]);
            remaining = &after_start[end + 1..];
        }
    }
    output.push_str(remaining);
    output
}

fn numeric_entity(entity: &str) -> Option<char> {
    let value = entity.strip_prefix('#')?;
    let code = if let Some(hex) = value.strip_prefix(['x', 'X']) {
        u32::from_str_radix(hex, 16).ok()?
    } else {
        value.parse::<u32>().ok()?
    };
    char::from_u32(code)
}

fn named_entity(entity: &str) -> Option<&'static str> {
    Some(match entity {
        "amp" => "&",
        "lt" => "<",
        "gt" => ">",
        "quot" => "\"",
        "apos" => "'",
        "nbsp" => " ",
        "ccedil" => "ç",
        "Ccedil" => "Ç",
        "atilde" => "ã",
        "Atilde" => "Ã",
        "otilde" => "õ",
        "Otilde" => "Õ",
        "aacute" => "á",
        "Aacute" => "Á",
        "eacute" => "é",
        "Eacute" => "É",
        "iacute" => "í",
        "Iacute" => "Í",
        "oacute" => "ó",
        "Oacute" => "Ó",
        "uacute" => "ú",
        "Uacute" => "Ú",
        "agrave" => "à",
        "Agrave" => "À",
        "acirc" => "â",
        "Acirc" => "Â",
        "ecirc" => "ê",
        "Ecirc" => "Ê",
        "ocirc" => "ô",
        "Ocirc" => "Ô",
        "uuml" => "ü",
        "Uuml" => "Ü",
        "ndash" => "–",
        "mdash" => "—",
        "hellip" => "…",
        "lsquo" => "‘",
        "rsquo" => "’",
        "ldquo" => "“",
        "rdquo" => "”",
        _ => return None,
    })
}

#[must_use]
pub fn classify_topic(title: &str, summary: &str, fallback: TopicCode) -> TopicCode {
    let blob = format!("{title} {summary}").to_lowercase();
    let keyword_match = AI_KEYWORDS
        .iter()
        .any(|keyword| find_word_span(&blob, keyword, 0, true).is_some());
    if keyword_match || fallback == TopicCode::Ai {
        TopicCode::Ai
    } else {
        TopicCode::EconomicsAndFinance
    }
}

/// Parse one RSS/Atom document and apply the São Paulo calendar-day age gate.
/// The entry cap is intentionally applied before validation and age filtering.
pub fn parse_feed(
    xml: &str,
    source: &FeedSource,
    region_weight: f64,
    max_items: usize,
    window_days: u8,
    now: DateTime<Utc>,
) -> Result<ParsedFeed, String> {
    let feed = feed_rs::parser::parse(xml.as_bytes()).map_err(|error| error.to_string())?;
    let mut parsed = ParsedFeed::default();
    for entry in feed.entries.iter().take(max_items) {
        let title = entry
            .title
            .as_ref()
            .map_or_else(String::new, |title| clean_html(&title.content));
        let link = entry
            .links
            .iter()
            .map(|link| link.href.trim())
            .find(|href| !href.is_empty())
            .unwrap_or_default();
        if title.is_empty() || link.is_empty() {
            continue;
        }
        let published_at = entry.published.or(entry.updated).unwrap_or(now);
        let Some(day_bucket) = in_configured_window(published_at, now, window_days) else {
            parsed.items_dropped_age += 1;
            continue;
        };
        let summary = entry
            .summary
            .as_ref()
            .map(|summary| summary.content.as_str())
            .or_else(|| {
                entry
                    .content
                    .as_ref()
                    .and_then(|content| content.body.as_deref())
            })
            .map(clean_html)
            .map(|summary| take_chars(&summary, 600))
            .unwrap_or_default();
        let topic = classify_topic(&title, &summary, source.default_topic);
        let topic_boost = if topic == TopicCode::Ai || source.region == RegionCode::Br {
            1.15
        } else {
            1.0
        };
        let relevance_score =
            (region_weight * source.priority * topic_boost * 1000.0).round() / 1000.0;
        parsed.items_in_window += 1;
        parsed.articles.push(Article {
            article_id: article_id(link),
            title,
            url: link.to_owned(),
            source_name: source.name.clone(),
            region: source.region,
            topic,
            summary_raw: summary,
            published_at,
            relevance_score,
            day_bucket,
        });
    }
    Ok(parsed)
}

fn in_configured_window(
    published_at: DateTime<Utc>,
    now: DateTime<Utc>,
    window_days: u8,
) -> Option<DayBucket> {
    if window_days == 0 {
        return None;
    }
    let bucket = resolve_day_bucket(published_at, now)?;
    let published_day = published_at.with_timezone(&Sao_Paulo).date_naive();
    let current_day = now.with_timezone(&Sao_Paulo).date_naive();
    let age = current_day.signed_duration_since(published_day).num_days();
    if age < i64::from(window_days) {
        Some(bucket)
    } else {
        None
    }
}

#[must_use]
pub fn title_key(title: &str) -> String {
    let mut key = String::with_capacity(title.len().min(120));
    let mut in_separator = false;
    for character in title.chars().flat_map(char::to_lowercase) {
        if character.is_ascii_alphanumeric() {
            if in_separator && !key.is_empty() {
                key.push(' ');
            }
            in_separator = false;
            key.push(character);
        } else {
            in_separator = true;
        }
        if key.chars().count() >= 120 {
            break;
        }
    }
    take_chars(key.trim(), 120)
}

/// Offline composition entry point. Documents are matched to configured feeds by
/// URL; missing and malformed documents become isolated feed-health failures.
#[must_use]
pub fn ingest_feed_documents(
    config: &SourcesConfig,
    settings: &Settings,
    now: DateTime<Utc>,
    documents: &[FeedDocument],
) -> IngestionBatch {
    let documents: BTreeMap<_, _> = documents
        .iter()
        .map(|document| (document.url.as_str(), &document.result))
        .collect();
    let outcomes = config
        .feeds
        .iter()
        .map(|source| {
            documents.get(source.url.as_str()).map_or_else(
                || Err("no document supplied".to_owned()),
                |result| (*result).clone(),
            )
        })
        .collect();
    assemble_ingestion(config, settings, now, outcomes)
}

pub(crate) fn assemble_ingestion(
    config: &SourcesConfig,
    settings: &Settings,
    now: DateTime<Utc>,
    outcomes: Vec<Result<String, String>>,
) -> IngestionBatch {
    let mut batch = IngestionBatch::default();
    let mut seen_ids = BTreeSet::new();
    let mut seen_titles = BTreeSet::new();

    for (source, outcome) in config.feeds.iter().zip(outcomes) {
        let mut health = FeedHealth::pending(source);
        match outcome {
            Ok(xml) => {
                let region_weight = config
                    .regions
                    .get(&source.region)
                    .map_or(1.0, |region| region.base_weight);
                match parse_feed(
                    &xml,
                    source,
                    region_weight,
                    settings.max_items_per_feed,
                    settings.window_days,
                    now,
                ) {
                    Ok(parsed) => {
                        batch.metrics.items_in_window += parsed.items_in_window;
                        batch.metrics.items_dropped_age += parsed.items_dropped_age;
                        health.count = parsed.articles.len();
                        for article in parsed.articles {
                            let key = title_key(&article.title);
                            if seen_ids.contains(&article.article_id)
                                || (!key.is_empty() && seen_titles.contains(&key))
                            {
                                continue;
                            }
                            seen_ids.insert(article.article_id.clone());
                            if !key.is_empty() {
                                seen_titles.insert(key);
                            }
                            batch.articles.push(article);
                        }
                        health.ok = true;
                    }
                    Err(error) => {
                        health.error = take_chars(&format!("FeedParseError: {error}"), 200)
                    }
                }
            }
            Err(error) => health.error = take_chars(&error, 200),
        }
        batch.health.push(health);
    }

    batch.articles.sort_by(|left, right| {
        day_rank(left.day_bucket)
            .cmp(&day_rank(right.day_bucket))
            .then_with(|| right.relevance_score.total_cmp(&left.relevance_score))
            .then_with(|| right.published_at.cmp(&left.published_at))
    });
    batch
}

const fn day_rank(bucket: DayBucket) -> u8 {
    match bucket {
        DayBucket::Today => 0,
        DayBucket::Yesterday => 1,
        DayBucket::TwoDaysAgo => 2,
    }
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
