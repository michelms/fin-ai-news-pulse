//! End-to-end deterministic article enrichment.
//!
//! Four passes mirror the Python pipeline: single-article enrichment, clustering,
//! corroboration assignment, and final pulse/impact scoring.

use super::{
    clustering::cluster_articles_with_threshold,
    entities::detect_entities,
    models::{Article, EnrichedArticle, StoryCluster},
    relevance::{DEFAULT_RELEVANCE_THRESHOLD, market_relevance_with_threshold},
    scoring::{DEFAULT_RECENCY_HALF_LIFE_HOURS, keywords_for, score_article_with_half_life},
    sentiment,
    text::{article_id, first_sentence, read_minutes, take_chars},
    themes::classify_theme,
    time::{DayBucket, published_day_sp},
};
use crate::config::Settings;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AnalysisConfig {
    pub relevance_threshold: f64,
    pub cluster_similarity_threshold: f64,
    pub recency_half_life_hours: f64,
}

impl Default for AnalysisConfig {
    fn default() -> Self {
        Self {
            relevance_threshold: DEFAULT_RELEVANCE_THRESHOLD,
            cluster_similarity_threshold: super::clustering::DEFAULT_CLUSTER_SIMILARITY_THRESHOLD,
            recency_half_life_hours: DEFAULT_RECENCY_HALF_LIFE_HOURS,
        }
    }
}

impl From<&Settings> for AnalysisConfig {
    fn from(settings: &Settings) -> Self {
        Self {
            relevance_threshold: DEFAULT_RELEVANCE_THRESHOLD,
            cluster_similarity_threshold: settings.cluster_similarity_threshold,
            recency_half_life_hours: settings.recency_half_life_hours,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct EnrichmentBatch {
    pub articles: Vec<EnrichedArticle>,
    pub clusters: Vec<StoryCluster>,
}

impl EnrichmentBatch {
    #[must_use]
    pub fn into_parts(self) -> (Vec<EnrichedArticle>, Vec<StoryCluster>) {
        (self.articles, self.clusters)
    }
}

pub type EnrichmentResult = EnrichmentBatch;

/// Enrich a batch using runtime settings. `Settings.cluster_similarity_threshold`
/// is passed all the way into pairwise clustering, fixing the legacy unwired knob.
#[must_use]
pub fn enrich_articles(
    articles: &[Article],
    settings: &Settings,
    now: DateTime<Utc>,
) -> EnrichmentBatch {
    enrich_articles_with_config(articles, &AnalysisConfig::from(settings), now)
}

/// Pure pipeline variant useful for deterministic jobs and isolated tests.
#[must_use]
pub fn enrich_articles_with_config(
    articles: &[Article],
    config: &AnalysisConfig,
    now: DateTime<Utc>,
) -> EnrichmentBatch {
    if articles.is_empty() {
        return EnrichmentBatch::default();
    }
    let mut enriched: Vec<_> = articles
        .iter()
        .map(|article| heuristic_enrich(article, config.relevance_threshold))
        .collect();
    let clustering =
        cluster_articles_with_threshold(&enriched, config.cluster_similarity_threshold, now);

    for (index, article) in enriched.iter_mut().enumerate() {
        if let Some(assignment) = clustering.assignments.get(index) {
            article.cluster_id = assignment.cluster_id.clone();
            article.corroboration_count = assignment.corroboration_count.max(1);
        }
        let breakdown = score_article_with_half_life(
            article,
            article.corroboration_count,
            now,
            config.recency_half_life_hours,
        );
        article.pulse_score = breakdown.pulse_score;
        article.impact_score = breakdown.impact_score;
        article.source_tier = breakdown.tier;
        article.score_reasons = breakdown.reasons;
    }

    enriched.sort_by(|left, right| {
        day_rank(left.day_bucket)
            .cmp(&day_rank(right.day_bucket))
            .then_with(|| right.pulse_score.total_cmp(&left.pulse_score))
            .then_with(|| right.published_at.cmp(&left.published_at))
    });
    EnrichmentBatch {
        articles: enriched,
        clusters: clustering.clusters,
    }
}

const fn day_rank(bucket: DayBucket) -> u8 {
    match bucket {
        DayBucket::Today => 0,
        DayBucket::Yesterday => 1,
        DayBucket::TwoDaysAgo => 2,
    }
}

fn heuristic_enrich(article: &Article, relevance_threshold: f64) -> EnrichedArticle {
    let sentiment_text = format!("{}. {}", article.title, article.summary_raw);
    let sentiment = sentiment::analyze(sentiment_text.trim());
    let theme = classify_theme(&article.title, &article.summary_raw, article.topic);
    let verdict =
        market_relevance_with_threshold(&article.title, &article.summary_raw, relevance_threshold);
    let entities = detect_entities(&format!("{} {}", article.title, article.summary_raw), 6)
        .into_iter()
        .map(|entity| entity.symbol.to_owned())
        .collect();

    EnrichedArticle {
        article_id: article_id(&article.url),
        title: article.title.clone(),
        url: article.url.clone(),
        source_name: article.source_name.clone(),
        region: article.region,
        topic: article.topic,
        summary_raw: article.summary_raw.clone(),
        executive_summary: executive_summary(article),
        sentiment: sentiment.label,
        sentiment_score: sentiment.score,
        entities,
        relevance_score: article.relevance_score,
        published_at: article.published_at,
        published_epoch: article.published_at.timestamp(),
        published_day_sp: published_day_sp(article.published_at),
        day_bucket: article.day_bucket,
        theme: theme.key.to_owned(),
        theme_label: theme.label.to_owned(),
        pulse_score: 0.0,
        impact_score: 0.0,
        corroboration_count: 1,
        cluster_id: String::new(),
        sentiment_confidence: sentiment.confidence,
        read_minutes: read_minutes(&article.title, &article.summary_raw),
        source_tier: "Tier 3".to_owned(),
        keywords: keywords_for(&article.title, &article.summary_raw, 6),
        score_reasons: Vec::new(),
        bullet_summary: first_sentence(&article.summary_raw, 190),
        market_relevance: verdict.score,
        on_topic: verdict.on_topic,
        relevance_reason: verdict.reason,
    }
}

fn executive_summary(article: &Article) -> String {
    let clean_summary = article.summary_raw.trim();
    if clean_summary.is_empty() {
        return format!(
            "[{} - {}] {}.",
            article.region, article.topic, article.title
        );
    }
    let sentences: Vec<_> = split_sentences(clean_summary)
        .into_iter()
        .filter(|sentence| sentence.chars().count() > 20)
        .take(2)
        .collect();
    if sentences.is_empty() {
        take_chars(clean_summary, 280)
    } else {
        take_chars(&sentences.join(" "), 280)
    }
}

/// Split after sentence punctuation followed by whitespace, retaining punctuation
/// in the sentence just like Python's `(?<=[.!?])\s+` expression.
fn split_sentences(text: &str) -> Vec<String> {
    let mut sentences = Vec::new();
    let mut start = 0;
    let mut characters = text.char_indices().peekable();
    while let Some((index, character)) = characters.next() {
        if !matches!(character, '.' | '!' | '?') {
            continue;
        }
        if !characters
            .peek()
            .is_some_and(|(_, next)| next.is_whitespace())
        {
            continue;
        }
        let end = index + character.len_utf8();
        sentences.push(text[start..end].trim().to_owned());
        while characters
            .peek()
            .is_some_and(|(_, next)| next.is_whitespace())
        {
            if let Some((space_index, space)) = characters.next() {
                start = space_index + space.len_utf8();
            }
        }
    }
    if start < text.len() {
        sentences.push(text[start..].trim().to_owned());
    }
    sentences
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::models::{RegionCode, TopicCode};

    fn now() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-12-13T12:00:00Z")
            .expect("valid test timestamp")
            .with_timezone(&Utc)
    }

    fn article(id: &str, title: &str, summary: &str, source: &str) -> Article {
        Article {
            title: title.to_owned(),
            url: format!("HTTPS://Example.COM/{id}/"),
            source_name: source.to_owned(),
            region: RegionCode::Br,
            topic: TopicCode::EconomicsAndFinance,
            summary_raw: summary.to_owned(),
            published_at: now(),
            relevance_score: 0.9,
            day_bucket: DayBucket::Today,
            ..Article::default()
        }
    }

    #[test]
    fn full_pipeline_produces_repository_ready_articles_and_clusters() {
        let input = vec![
            article(
                "a",
                "PETR4 apresenta lucro recorde apos corte de juros",
                "A Petrobras apresentou lucro recorde no trimestre. O mercado reagiu com alta.",
                "InfoMoney - Mercados",
            ),
            article(
                "b",
                "Petrobras apresenta lucro recorde apos corte de juros",
                "PETR4 apresentou lucro recorde no trimestre. As acoes reagiram com alta.",
                "Brazil Journal",
            ),
        ];
        let output = enrich_articles_with_config(&input, &AnalysisConfig::default(), now());
        assert_eq!(output.articles.len(), 2);
        assert_eq!(output.clusters.len(), 1);
        assert_eq!(output.clusters[0].source_count, 2);
        assert_eq!(output.clusters[0].updated_at, now());

        for article in &output.articles {
            assert_eq!(article.article_id.len(), 16);
            assert_eq!(article.article_id, article_id(&article.url));
            assert_eq!(article.cluster_id, output.clusters[0].cluster_id);
            assert_eq!(article.corroboration_count, 2);
            assert!(["monetary", "equities"].contains(&article.theme.as_str()));
            assert_eq!(
                article.theme_label,
                super::super::themes::theme_for_key(&article.theme).label
            );
            assert!(article.on_topic);
            assert!(!article.executive_summary.is_empty());
            assert!(!article.bullet_summary.is_empty());
            assert!(!article.source_tier.is_empty());
            assert!(!article.score_reasons.is_empty());
            assert!((0.0..=100.0).contains(&article.pulse_score));
            assert!((0.0..=100.0).contains(&article.impact_score));
            assert_eq!(article.published_epoch, now().timestamp());
            assert_eq!(article.published_day_sp, "2026-12-13");
        }

        let repeated = enrich_articles_with_config(&input, &AnalysisConfig::default(), now());
        assert_eq!(
            serde_json::to_value(&output).expect("batch serialization"),
            serde_json::to_value(&repeated).expect("repeated batch serialization")
        );
    }

    #[test]
    fn empty_batch_and_missing_summary_have_deterministic_fallbacks() {
        assert!(
            enrich_articles_with_config(&[], &AnalysisConfig::default(), now())
                .articles
                .is_empty()
        );
        let output = enrich_articles_with_config(
            &[article("single", "Copom mantem Selic", "", "Unknown")],
            &AnalysisConfig::default(),
            now(),
        );
        assert_eq!(output.articles.len(), 1);
        assert_eq!(output.clusters.len(), 1);
        assert_eq!(output.articles[0].corroboration_count, 1);
        assert_eq!(
            output.articles[0].executive_summary,
            "[BR - Economics and Finance] Copom mantem Selic."
        );
        assert_eq!(output.articles[0].read_minutes, 1);
        assert_eq!(output.articles[0].bullet_summary, "");
    }
}
