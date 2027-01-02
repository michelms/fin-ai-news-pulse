use crate::domain::time::DayBucket;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::{fmt, str::FromStr};

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default,
)]
pub enum RegionCode {
    #[serde(rename = "BR")]
    #[default]
    Br,
    #[serde(rename = "US")]
    Us,
    #[serde(rename = "GLOBAL")]
    Global,
}

impl RegionCode {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Br => "BR",
            Self::Us => "US",
            Self::Global => "GLOBAL",
        }
    }
}

impl fmt::Display for RegionCode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for RegionCode {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "BR" => Ok(Self::Br),
            "US" => Ok(Self::Us),
            "GLOBAL" => Ok(Self::Global),
            _ => Err(format!("unknown region code {value:?}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum TopicCode {
    #[serde(rename = "Economics and Finance")]
    #[default]
    EconomicsAndFinance,
    #[serde(rename = "AI")]
    Ai,
}

impl TopicCode {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::EconomicsAndFinance => "Economics and Finance",
            Self::Ai => "AI",
        }
    }

    /// Normalize the legacy topic values accepted by the Python feed API.
    #[must_use]
    pub fn from_db(value: &str) -> Self {
        match value {
            "Economics and Finance" | "Economy" | "Finance" => Self::EconomicsAndFinance,
            _ => Self::Ai,
        }
    }
}

impl fmt::Display for TopicCode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum SentimentLabel {
    Bullish,
    Bearish,
    #[default]
    Neutral,
}

impl SentimentLabel {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Bullish => "Bullish",
            Self::Bearish => "Bearish",
            Self::Neutral => "Neutral",
        }
    }
}

impl fmt::Display for SentimentLabel {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for SentimentLabel {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "Bullish" => Ok(Self::Bullish),
            "Bearish" => Ok(Self::Bearish),
            "Neutral" => Ok(Self::Neutral),
            _ => Err(format!("unknown sentiment label {value:?}")),
        }
    }
}

/// Raw article shape used by ingestion before intelligence enrichment.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Article {
    pub article_id: String,
    pub title: String,
    pub url: String,
    pub source_name: String,
    pub region: RegionCode,
    pub topic: TopicCode,
    pub summary_raw: String,
    pub published_at: DateTime<Utc>,
    pub relevance_score: f64,
    pub day_bucket: DayBucket,
}

impl Default for Article {
    fn default() -> Self {
        Self {
            article_id: String::new(),
            title: String::new(),
            url: String::new(),
            source_name: String::new(),
            region: RegionCode::Br,
            topic: TopicCode::EconomicsAndFinance,
            summary_raw: String::new(),
            published_at: DateTime::<Utc>::UNIX_EPOCH,
            relevance_score: 1.0,
            day_bucket: DayBucket::Today,
        }
    }
}

/// Fully enriched article, including the persisted UTC/calendar-day projection.
///
/// `published_epoch` and `published_day_sp` are populated by the repository.
/// They are storage projections of `published_at`, not rolling day-bucket labels.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnrichedArticle {
    pub article_id: String,
    pub title: String,
    pub url: String,
    pub source_name: String,
    pub region: RegionCode,
    pub topic: TopicCode,
    pub summary_raw: String,
    pub executive_summary: String,
    pub sentiment: SentimentLabel,
    pub sentiment_score: f64,
    pub entities: Vec<String>,
    pub relevance_score: f64,
    pub published_at: DateTime<Utc>,
    pub published_epoch: i64,
    pub published_day_sp: String,
    pub day_bucket: DayBucket,
    pub theme: String,
    pub theme_label: String,
    pub pulse_score: f64,
    pub impact_score: f64,
    pub corroboration_count: i64,
    pub cluster_id: String,
    pub sentiment_confidence: f64,
    pub read_minutes: i64,
    pub source_tier: String,
    pub keywords: Vec<String>,
    pub score_reasons: Vec<String>,
    pub bullet_summary: String,
    pub market_relevance: f64,
    pub on_topic: bool,
    pub relevance_reason: String,
}

impl Default for EnrichedArticle {
    fn default() -> Self {
        Self {
            article_id: String::new(),
            title: String::new(),
            url: String::new(),
            source_name: String::new(),
            region: RegionCode::Br,
            topic: TopicCode::EconomicsAndFinance,
            summary_raw: String::new(),
            executive_summary: String::new(),
            sentiment: SentimentLabel::Neutral,
            sentiment_score: 0.0,
            entities: Vec::new(),
            relevance_score: 1.0,
            published_at: DateTime::<Utc>::UNIX_EPOCH,
            published_epoch: 0,
            published_day_sp: String::new(),
            day_bucket: DayBucket::Today,
            theme: "equities".to_owned(),
            theme_label: "Bolsas & Resultados".to_owned(),
            pulse_score: 0.0,
            impact_score: 0.0,
            corroboration_count: 1,
            cluster_id: String::new(),
            sentiment_confidence: 0.0,
            read_minutes: 1,
            source_tier: "Tier 3".to_owned(),
            keywords: Vec::new(),
            score_reasons: Vec::new(),
            bullet_summary: String::new(),
            market_relevance: 0.0,
            on_topic: true,
            relevance_reason: String::new(),
        }
    }
}

/// Persisted, pre-computed projection of a cross-source story cluster.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoryCluster {
    pub cluster_id: String,
    pub lead_article_id: String,
    pub theme: String,
    pub source_count: i64,
    pub entity_symbols: Vec<String>,
    pub avg_sentiment: SentimentLabel,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EditorialPost {
    pub id: i64,
    pub edition_type: String,
    pub edition_date: String,
    pub headline: String,
    pub body_markdown: String,
    pub updated_at: DateTime<Utc>,
    pub provider: String,
    pub quality_json: String,
    pub market_snapshot_json: String,
    pub version: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EditorialPostDraft {
    pub edition_type: String,
    pub edition_date: String,
    pub headline: String,
    pub body_markdown: String,
    pub provider: String,
    pub quality: Vec<String>,
    pub market_snapshot: serde_json::Value,
}

impl Default for EditorialPostDraft {
    fn default() -> Self {
        Self {
            edition_type: "Morning Call".to_owned(),
            edition_date: String::new(),
            headline: String::new(),
            body_markdown: String::new(),
            provider: "offline".to_owned(),
            quality: Vec::new(),
            market_snapshot: serde_json::json!({}),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EditorialPostVersion {
    pub id: i64,
    pub post_id: i64,
    pub headline: String,
    pub body_markdown: String,
    pub provider: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EditorialFeedback {
    pub id: i64,
    pub edition_type: String,
    pub feedback_note: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EditorialStyleRule {
    pub id: i64,
    pub rule: String,
    pub edition_type: String,
    pub source: String,
    pub active: bool,
    pub created_at: DateTime<Utc>,
}

pub type EditorialRule = EditorialStyleRule;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IngestionRun {
    pub id: i64,
    pub started_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
    pub fetched: i64,
    pub inserted: i64,
    pub status: String,
    pub detail: String,
    pub items_in_window: i64,
    pub items_dropped_age: i64,
    pub items_dropped_relevance: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IngestionRunCompletion {
    pub finished_at: DateTime<Utc>,
    pub fetched: i64,
    pub inserted: i64,
    pub status: String,
    pub detail: String,
    pub items_in_window: i64,
    pub items_dropped_age: i64,
    pub items_dropped_relevance: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MarketSnapshot {
    pub id: i64,
    pub captured_at: DateTime<Utc>,
    pub payload_json: String,
}
