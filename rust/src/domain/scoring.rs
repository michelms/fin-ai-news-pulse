//! Explainable pulse (freshness/attention) and impact (Brazilian-investor) scores.

use super::{
    entities::{EntityKind, entity_for_symbol},
    models::{EnrichedArticle, RegionCode},
    text::{read_minutes, round_to, take_chars, tokenize},
    themes::theme_for_key,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const DEFAULT_RECENCY_HALF_LIFE_HOURS: f64 = 18.0;

/// Source name, configured region base weight, and editorial priority. Keeping
/// this static table in the domain avoids file I/O during enrichment.
const SOURCE_PROFILES: &[(&str, f64, f64)] = &[
    ("InfoMoney - Mercados", 1.50, 1.30),
    ("InfoMoney - Economia", 1.50, 1.30),
    ("Brazil Journal", 1.50, 1.35),
    ("NeoFeed", 1.50, 1.25),
    ("Money Times", 1.50, 1.20),
    ("InfoMoney - Geral", 1.50, 1.25),
    ("G1 Economia", 1.50, 1.10),
    ("CanalTech", 1.50, 1.15),
    ("CNBC - Finance & Markets", 1.15, 1.20),
    ("CNBC - Economy", 1.15, 1.20),
    ("TechCrunch - AI", 1.15, 1.25),
    ("Financial Times - World", 1.00, 1.10),
    ("MIT Technology Review - AI", 1.00, 1.15),
];

/// Return `(authority, tier)` using the same source weights and regional fallbacks
/// as the Python source-authority model.
#[must_use]
pub fn source_authority(source_name: &str, region: RegionCode) -> (f64, String) {
    if let Some((_, region_weight, priority)) = SOURCE_PROFILES
        .iter()
        .find(|(name, _, _)| *name == source_name)
    {
        let authority = round_to((region_weight * priority / 2.05).clamp(0.45, 1.0), 3);
        let tier = if *priority >= 1.3 {
            "Tier 1"
        } else if *priority >= 1.15 {
            "Tier 2"
        } else {
            "Tier 3"
        };
        return (authority, tier.to_owned());
    }
    let (authority, tier) = match region {
        RegionCode::Br => (0.85, "Tier 2"),
        RegionCode::Us => (0.72, "Tier 2"),
        RegionCode::Global => (0.65, "Tier 3"),
    };
    (authority, tier.to_owned())
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScoreBreakdown {
    pub pulse_score: f64,
    pub impact_score: f64,
    pub recency: f64,
    pub authority: f64,
    pub corroboration: f64,
    pub salience: f64,
    pub density: f64,
    pub importance: f64,
    pub tier: String,
    pub reasons: Vec<String>,
}

/// Clamp any score to the public `0..=100` contract, mapping NaN to zero.
#[must_use]
pub fn clamp_score(value: f64) -> f64 {
    if value.is_nan() {
        0.0
    } else {
        value.clamp(0.0, 100.0)
    }
}

fn hours_since(published_at: DateTime<Utc>, now: DateTime<Utc>) -> f64 {
    let milliseconds = now.signed_duration_since(published_at).num_milliseconds();
    (milliseconds as f64 / 3_600_000.0).max(0.0)
}

/// Score with the default 18-hour recency half-life.
#[must_use]
pub fn score_article(
    article: &EnrichedArticle,
    corroboration: i64,
    now: DateTime<Utc>,
) -> ScoreBreakdown {
    score_article_with_half_life(article, corroboration, now, DEFAULT_RECENCY_HALF_LIFE_HOURS)
}

/// Compute a transparent score breakdown without consulting the clock, filesystem,
/// network, or environment. All time-dependent behavior is derived from `now`.
#[must_use]
pub fn score_article_with_half_life(
    article: &EnrichedArticle,
    corroboration: i64,
    now: DateTime<Utc>,
    half_life_hours: f64,
) -> ScoreBreakdown {
    let half_life = if half_life_hours.is_finite() && half_life_hours > 0.0 {
        half_life_hours
    } else {
        DEFAULT_RECENCY_HALF_LIFE_HOURS
    };
    let recency = round_to(
        0.5_f64.powf(hours_since(article.published_at, now) / half_life),
        4,
    );
    let (authority, tier) = source_authority(&article.source_name, article.region);
    let corroboration_factor = round_to(1.0 + 0.28 * (1.0 + corroboration.max(0) as f64).log2(), 4);
    let sentiment_score = if article.sentiment_score.is_finite() {
        article.sentiment_score
    } else {
        0.0
    };
    let confidence = if article.sentiment_confidence.is_finite() {
        article.sentiment_confidence
    } else {
        0.0
    };
    let salience = round_to(1.0 + 1.15 * sentiment_score.abs() * confidence.max(0.35), 4);
    let density = round_to(
        (article.summary_raw.split_whitespace().count() as f64 / 90.0).min(1.0),
        4,
    );
    let theme_importance = if article.theme.is_empty() {
        1.0
    } else {
        theme_for_key(&article.theme).importance
    };
    let relevance = if article.market_relevance.is_finite() {
        article.market_relevance
    } else {
        0.0
    };
    let relevance_factor = 0.6 + 0.4 * (relevance / 0.45).min(1.0);
    let importance = round_to((theme_importance * relevance_factor / 1.45).min(1.0), 4);

    let authority_norm = ((authority - 0.50) / 0.50).clamp(0.0, 1.0);
    let corroboration_norm = 0.30 + 0.70 * ((corroboration_factor - 1.0) / 3.0).clamp(0.0, 1.0);
    let salience_norm = 0.45 + 0.55 * (sentiment_score.abs() * 1.3).min(1.0);
    let factors = [
        (recency, 1.4),
        (authority_norm, 1.1),
        (corroboration_norm, 1.4),
        (salience_norm, 1.0),
        (density.clamp(0.0, 1.0), 0.6),
        (importance.clamp(0.0, 1.0), 2.2),
    ];
    let total_weight: f64 = factors.iter().map(|(_, weight)| weight).sum();
    let log_sum: f64 = factors
        .iter()
        .map(|(value, weight)| weight * value.max(0.05).ln())
        .sum();
    let geometric = (log_sum / total_weight).exp();
    let pulse_score = round_to(
        clamp_score(100.0 * ((geometric - 0.25) / 0.55).clamp(0.0, 1.0)),
        1,
    );

    let region_boost = match article.region {
        RegionCode::Br => 1.30,
        RegionCode::Us => 1.06,
        RegionCode::Global => 0.94,
    };
    let mut entity_weight: f64 = 1.0;
    for symbol in &article.entities {
        let Some(entity) = entity_for_symbol(symbol) else {
            continue;
        };
        let candidate =
            if entity.kind == EntityKind::Index && matches!(entity.symbol, "IBOV" | "IBOV11") {
                1.35
            } else if entity.kind == EntityKind::Rate
                && matches!(entity.symbol, "SELIC" | "IPCA" | "DI")
            {
                1.30
            } else {
                entity.weight
            };
        entity_weight = entity_weight.max(candidate);
    }
    let impact = 100.0
        * theme_importance
        * region_boost
        * entity_weight
        * authority
        * (0.35 + 0.65 * recency)
        / 2.64;
    let impact_score = round_to(clamp_score(impact), 1);

    let mut reasons = Vec::new();
    if corroboration >= 2 {
        reasons.push(format!("Confirmado por {corroboration} veículos"));
    }
    if tier == "Tier 1" {
        reasons.push("Fonte Tier 1".to_owned());
    }
    if sentiment_score.abs() >= 0.3 {
        reasons.push(if sentiment_score > 0.0 {
            "Tom direcional forte".to_owned()
        } else {
            "Pressão direcional relevante".to_owned()
        });
    }
    if entity_weight >= 1.3 {
        reasons.push("Ativo âncora do Ibovespa/macro".to_owned());
    }
    if recency >= 0.75 {
        reasons.push("Frescor alto".to_owned());
    }

    ScoreBreakdown {
        pulse_score,
        impact_score,
        recency,
        authority,
        corroboration: corroboration_factor,
        salience,
        density,
        importance,
        tier,
        reasons,
    }
}

#[must_use]
pub fn reading_time_minutes(article: &EnrichedArticle) -> i64 {
    read_minutes(&article.title, &article.summary_raw)
}

/// Salient keyword chips, ordered by frequency and then lexicographically.
#[must_use]
pub fn keywords_for(title: &str, summary: &str, limit: usize) -> Vec<String> {
    let excerpt = take_chars(summary, 200);
    let tokens = tokenize(&format!("{title} {excerpt}"));
    let mut counts = BTreeMap::new();
    for token in tokens {
        *counts.entry(token).or_insert(0_usize) += 1;
    }
    let mut ordered: Vec<_> = counts.into_iter().collect();
    ordered.sort_by(|(left_token, left_count), (right_token, right_count)| {
        right_count
            .cmp(left_count)
            .then_with(|| left_token.cmp(right_token))
    });
    ordered
        .into_iter()
        .take(limit)
        .map(|(token, _)| token)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-12-13T12:00:00Z")
            .expect("valid test timestamp")
            .with_timezone(&Utc)
    }

    fn article() -> EnrichedArticle {
        EnrichedArticle {
            title: "Copom reduz a Selic".to_owned(),
            source_name: "Brazil Journal".to_owned(),
            summary_raw: "mercado ".repeat(100),
            published_at: now(),
            theme: "monetary".to_owned(),
            sentiment_score: 0.6,
            sentiment_confidence: 0.9,
            entities: vec!["SELIC".to_owned()],
            market_relevance: 1.0,
            ..EnrichedArticle::default()
        }
    }

    #[test]
    fn corroboration_boosts_pulse_and_is_explained() {
        let base = EnrichedArticle {
            source_name: "Unknown".to_owned(),
            summary_raw: "mercado ".repeat(30),
            published_at: now() - chrono::Duration::hours(9),
            sentiment_score: 0.3,
            sentiment_confidence: 0.6,
            ..article()
        };
        let single = score_article(&base, 1, now());
        let confirmed = score_article(&base, 3, now());
        assert!(
            confirmed.pulse_score > single.pulse_score,
            "single={single:?} confirmed={confirmed:?}"
        );
        assert!(confirmed.corroboration > single.corroboration);
        assert!(
            confirmed
                .reasons
                .contains(&"Confirmado por 3 veículos".to_owned())
        );
    }

    #[test]
    fn scores_and_public_clamp_stay_within_zero_to_one_hundred() {
        let scored = score_article(&article(), 20, now());
        assert!((0.0..=100.0).contains(&scored.pulse_score));
        assert!((0.0..=100.0).contains(&scored.impact_score));
        assert!(scored.impact_score < 100.0);
        assert_eq!(clamp_score(-10.0), 0.0);
        assert_eq!(clamp_score(1000.0), 100.0);
        assert_eq!(clamp_score(f64::NAN), 0.0);
        assert_eq!(clamp_score(f64::INFINITY), 100.0);
    }

    #[test]
    fn source_tiers_and_keywords_match_domain_contract() {
        assert_eq!(
            source_authority("Brazil Journal", RegionCode::Br),
            (0.988, "Tier 1".to_owned())
        );
        assert_eq!(
            source_authority("Unknown", RegionCode::Us),
            (0.72, "Tier 2".to_owned())
        );
        assert_eq!(score_article(&article(), 1, now()).tier, "Tier 1");
        assert_eq!(
            keywords_for("Selic Selic IPCA", "Copom e juros", 3),
            vec!["selic", "copom", "ipca"]
        );
    }
}
