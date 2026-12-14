use crate::{
    ai::editorial::EditorialSection,
    domain::{
        models::{EnrichedArticle, SentimentLabel},
        themes::ThemeSummary,
    },
    ingestion::FeedHealth,
    market::MarketMood,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

// ---------------------------------------------------------------------------
// Query strings
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Deserialize)]
pub struct FeedQuery {
    pub region: Option<String>,
    pub topic: Option<String>,
    pub theme: Option<String>,
    pub sentiment: Option<String>,
    pub q: Option<String>,
    pub min_pulse: Option<String>,
    pub window_days: Option<String>,
    pub order_by: Option<String>,
    pub off_topic: Option<String>,
    pub limit: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub struct WindowQuery {
    pub window_days: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub struct ClustersQuery {
    pub window_days: Option<String>,
    pub limit: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub struct BoardQuery {
    pub refresh: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub struct EditionQuery {
    pub edition_type: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub struct GenerateQuery {
    pub edition_type: Option<String>,
    pub use_market: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub struct ListQuery {
    pub limit: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub struct VersionQuery {
    pub limit: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub struct RulesQuery {
    pub edition_type: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub struct ExportQuery {
    pub edition_type: Option<String>,
}

// ---------------------------------------------------------------------------
// Request bodies
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
pub struct EditorialEditRequest {
    pub edition_type: String,
    pub edition_date: String,
    pub headline: String,
    pub body_markdown: String,
    #[serde(default)]
    pub feedback_note: Option<String>,
    #[serde(default = "default_true")]
    pub learn: bool,
}

#[derive(Debug, Deserialize)]
pub struct FeedbackCreateRequest {
    pub feedback_note: String,
    #[serde(default = "default_all")]
    pub edition_type: String,
}

#[derive(Debug, Deserialize)]
pub struct CreateStyleRuleRequest {
    pub rule: String,
    #[serde(default = "default_all")]
    pub edition_type: String,
    #[serde(default = "default_learned")]
    pub source: String,
}

const fn default_true() -> bool {
    true
}

fn default_all() -> String {
    "ALL".to_owned()
}

fn default_learned() -> String {
    "learned".to_owned()
}

// ---------------------------------------------------------------------------
// Responses
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize)]
pub struct HealthResponse {
    pub status: &'static str,
    pub version: String,
    pub llm_provider: &'static str,
    pub articles_cached: usize,
    pub market_enabled: bool,
    pub last_ingestion: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct RefreshResponse {
    pub fetched: usize,
    pub newly_inserted: u64,
    pub healthy_feeds: usize,
    pub total_feeds: usize,
    pub sources: Vec<FeedHealth>,
}

#[derive(Debug, Serialize)]
pub struct ClusterMemberView {
    pub title: String,
    pub url: String,
    pub source_name: String,
    pub region: String,
    pub published_at: DateTime<Utc>,
    pub relevance_score: f64,
}

#[derive(Debug, Serialize)]
pub struct ClusterView {
    pub cluster_id: String,
    pub theme: String,
    pub title: String,
    pub summary: String,
    pub url: String,
    pub sources: Vec<String>,
    pub regions: Vec<String>,
    pub entities: Vec<String>,
    pub corroboration: i64,
    pub sentiment: SentimentLabel,
    pub published_at: DateTime<Utc>,
    pub members: Vec<ClusterMemberView>,
}

#[derive(Debug, Serialize)]
pub struct ClustersResponse {
    pub total_stories: usize,
    pub corroborated_stories: usize,
    pub clusters: Vec<ClusterView>,
}

#[derive(Debug, Serialize)]
pub struct ThemesResponse {
    pub themes: Vec<ThemeSummary>,
}

#[derive(Debug, Serialize)]
pub struct BriefingResponse {
    pub total_articles: usize,
    pub day_breakdown: BTreeMap<String, usize>,
    pub region_breakdown: BTreeMap<String, usize>,
    pub topic_breakdown: BTreeMap<String, usize>,
    pub sentiment_breakdown: BTreeMap<String, usize>,
    pub top_brazil_headlines: Vec<EnrichedArticle>,
    pub top_us_global_headlines: Vec<EnrichedArticle>,
    pub themes: Vec<ThemeSummary>,
    pub market_mood: MarketMood,
    pub lead: Option<EnrichedArticle>,
    pub generated_at: String,
}

#[derive(Debug, Serialize)]
pub struct EditorialResponse {
    pub id: i64,
    pub edition_type: String,
    pub edition_date: String,
    pub headline: String,
    pub body_markdown: String,
    pub feedback_rules: Vec<String>,
    pub learned_rules: Vec<String>,
    pub provider: String,
    pub quality_issues: Vec<String>,
    pub market_snapshot: Value,
    pub sections: Vec<EditorialSection>,
    pub version: i64,
    pub updated_at: String,
}

#[derive(Debug, Serialize)]
pub struct EditorialListItem {
    pub id: i64,
    pub edition_type: String,
    pub edition_date: String,
    pub headline: String,
    pub provider: String,
    pub version: i64,
    pub updated_at: String,
}

#[derive(Debug, Serialize)]
pub struct EditorialListResponse {
    pub posts: Vec<EditorialListItem>,
}

#[derive(Debug, Serialize)]
pub struct EditorialVersionItem {
    pub id: i64,
    pub headline: String,
    pub provider: String,
    pub created_at: String,
    pub body_markdown: String,
}

#[derive(Debug, Serialize)]
pub struct EditorialVersionsResponse {
    pub versions: Vec<EditorialVersionItem>,
}

#[derive(Debug, Serialize)]
pub struct FeedbackResponse {
    pub status: &'static str,
    pub feedback_note: String,
}

#[derive(Debug, Serialize)]
pub struct StyleRuleItem {
    pub id: i64,
    pub rule: String,
    pub edition_type: String,
    pub source: String,
    pub created_at: String,
}

#[derive(Debug, Serialize)]
pub struct StyleRulesResponse {
    pub rules: Vec<StyleRuleItem>,
}

#[derive(Debug, Serialize)]
pub struct DeleteRuleResponse {
    pub status: &'static str,
    pub id: i64,
}
