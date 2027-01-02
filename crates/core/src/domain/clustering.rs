//! Cross-source story clustering using title IDF and canonical entity overlap.

use super::{
    entities::detect_entities,
    models::{EnrichedArticle, SentimentLabel, StoryCluster},
    sentiment,
    text::{build_idf, cluster_id, cosine, take_chars, tokenize, weighted_vector},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const DEFAULT_CLUSTER_SIMILARITY_THRESHOLD: f64 = 0.22;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClusterAssignment {
    pub article_id: String,
    pub cluster_id: String,
    pub corroboration_count: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ClusteringResult {
    /// Assignments are returned in the same order as the input articles.
    pub assignments: Vec<ClusterAssignment>,
    /// Persistence-ready projections accepted by `db::repo::upsert_story_clusters`.
    pub clusters: Vec<StoryCluster>,
}

struct UnionFind {
    parents: Vec<usize>,
}

impl UnionFind {
    fn new(length: usize) -> Self {
        Self {
            parents: (0..length).collect(),
        }
    }

    fn find(&mut self, index: usize) -> usize {
        let mut current = index;
        while self.parents[current] != current {
            self.parents[current] = self.parents[self.parents[current]];
            current = self.parents[current];
        }
        current
    }

    fn union(&mut self, left: usize, right: usize) {
        let left_root = self.find(left);
        let right_root = self.find(right);
        if left_root != right_root {
            self.parents[right_root] = left_root;
        }
    }
}

struct ClusterBuild {
    cluster: StoryCluster,
    members: Vec<usize>,
    lead_relevance: f64,
}

fn average_sentiment(articles: &[EnrichedArticle], members: &[usize]) -> SentimentLabel {
    if members.is_empty() {
        return SentimentLabel::Neutral;
    }
    let average = members
        .iter()
        .map(|index| {
            let article = &articles[*index];
            sentiment::analyze(&format!("{} {}", article.title, article.summary_raw)).score
        })
        .sum::<f64>()
        / members.len() as f64;
    if average > 0.15 {
        SentimentLabel::Bullish
    } else if average < -0.15 {
        SentimentLabel::Bearish
    } else {
        SentimentLabel::Neutral
    }
}

/// Cluster with the product default threshold (`0.22`).
#[must_use]
pub fn cluster_articles(
    articles: &[EnrichedArticle],
    updated_at: DateTime<Utc>,
) -> ClusteringResult {
    cluster_articles_with_threshold(articles, DEFAULT_CLUSTER_SIMILARITY_THRESHOLD, updated_at)
}

/// Group stories when IDF-weighted title/summary similarity and at least one
/// canonical entity overlap, or when textual similarity alone is very high.
/// The configurable threshold is used directly (unlike the legacy Python call
/// site, which accidentally left its environment setting unwired).
#[must_use]
pub fn cluster_articles_with_threshold(
    articles: &[EnrichedArticle],
    threshold: f64,
    updated_at: DateTime<Utc>,
) -> ClusteringResult {
    if articles.is_empty() {
        return ClusteringResult::default();
    }
    let threshold = if threshold.is_finite() && threshold >= 0.0 {
        threshold
    } else {
        DEFAULT_CLUSTER_SIMILARITY_THRESHOLD
    };
    let documents: Vec<_> = articles
        .iter()
        .map(|article| {
            tokenize(&format!(
                "{} {}",
                article.title,
                take_chars(&article.summary_raw, 160)
            ))
        })
        .collect();
    let idf = build_idf(&documents);
    let vectors: Vec<_> = documents
        .iter()
        .map(|document| weighted_vector(document, &idf))
        .collect();
    let entity_sets: Vec<BTreeSet<String>> = articles
        .iter()
        .map(|article| {
            detect_entities(
                &format!(
                    "{} {}",
                    article.title,
                    take_chars(&article.summary_raw, 220)
                ),
                8,
            )
            .into_iter()
            .map(|entity| entity.symbol.to_owned())
            .collect()
        })
        .collect();

    let mut union_find = UnionFind::new(articles.len());
    for left in 0..articles.len() {
        for right in left + 1..articles.len() {
            let similarity = cosine(&vectors[left], &vectors[right]);
            if similarity < threshold * 0.55 {
                continue;
            }
            let shared_entity = !entity_sets[left].is_disjoint(&entity_sets[right]);
            if shared_entity || similarity >= threshold * 1.5 {
                union_find.union(left, right);
            }
        }
    }

    let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    let mut group_order = Vec::new();
    for index in 0..articles.len() {
        let root = union_find.find(index);
        if !groups.contains_key(&root) {
            group_order.push(root);
        }
        groups.entry(root).or_default().push(index);
    }

    let mut builds = Vec::new();
    for root in group_order {
        let Some(members) = groups.get(&root).cloned() else {
            continue;
        };
        let mut sorted_members = members.clone();
        sorted_members.sort_by(|left, right| {
            let left_article = &articles[*left];
            let right_article = &articles[*right];
            right_article
                .relevance_score
                .total_cmp(&left_article.relevance_score)
                .then_with(|| right_article.published_at.cmp(&left_article.published_at))
        });
        let lead_index = sorted_members[0];
        let lead = &articles[lead_index];

        let mut sources = Vec::new();
        for index in &members {
            let source = &articles[*index].source_name;
            if !source.is_empty() && !sources.contains(source) {
                sources.push(source.clone());
            }
        }
        let mut entities = Vec::new();
        for index in &members {
            for symbol in &articles[*index].entities {
                if !entities.contains(symbol) {
                    entities.push(symbol.clone());
                }
            }
        }
        entities.truncate(8);

        builds.push(ClusterBuild {
            cluster: StoryCluster {
                cluster_id: cluster_id(&lead.title, &lead.url),
                lead_article_id: lead.article_id.clone(),
                theme: lead.theme.clone(),
                source_count: sources.len() as i64,
                entity_symbols: entities,
                avg_sentiment: average_sentiment(articles, &sorted_members),
                updated_at,
            },
            members: sorted_members,
            lead_relevance: lead.relevance_score,
        });
    }

    builds.sort_by(|left, right| {
        right
            .cluster
            .source_count
            .cmp(&left.cluster.source_count)
            .then_with(|| right.lead_relevance.total_cmp(&left.lead_relevance))
    });
    let mut indexed_assignments = Vec::with_capacity(articles.len());
    for build in &builds {
        for index in &build.members {
            indexed_assignments.push((
                *index,
                ClusterAssignment {
                    article_id: articles[*index].article_id.clone(),
                    cluster_id: build.cluster.cluster_id.clone(),
                    corroboration_count: build.cluster.source_count.max(1),
                },
            ));
        }
    }
    indexed_assignments.sort_by_key(|(index, _)| *index);
    ClusteringResult {
        assignments: indexed_assignments
            .into_iter()
            .map(|(_, assignment)| assignment)
            .collect(),
        clusters: builds.into_iter().map(|build| build.cluster).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::entities::entity_symbols;

    fn now() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-12-13T12:00:00Z")
            .expect("valid test timestamp")
            .with_timezone(&Utc)
    }

    fn article(id: &str, title: &str, source: &str) -> EnrichedArticle {
        EnrichedArticle {
            article_id: id.to_owned(),
            title: title.to_owned(),
            url: format!("https://example.com/{id}"),
            source_name: source.to_owned(),
            published_at: now(),
            entities: entity_symbols(title, 6),
            ..EnrichedArticle::default()
        }
    }

    #[test]
    fn canonical_alias_overlap_clusters_ticker_and_company_mentions() {
        let articles = vec![
            article(
                "a",
                "PETR4 apresenta lucro recorde no trimestre",
                "InfoMoney",
            ),
            article(
                "b",
                "Petrobras apresenta lucro recorde no trimestre",
                "Brazil Journal",
            ),
        ];
        let result = cluster_articles(&articles, now());
        assert_eq!(result.clusters.len(), 1);
        assert_eq!(result.clusters[0].source_count, 2);
        assert_eq!(result.clusters[0].entity_symbols, vec!["PETR4"]);
        assert!(result.assignments.iter().all(|assignment| {
            assignment.cluster_id == result.clusters[0].cluster_id
                && assignment.corroboration_count == 2
        }));
    }

    #[test]
    fn custom_similarity_threshold_changes_pair_links() {
        let articles = vec![
            article("a", "PETR4 lucro recorde no trimestre", "InfoMoney"),
            article(
                "b",
                "Petrobras lucro dividendos balanco anual",
                "Brazil Journal",
            ),
        ];
        let default = cluster_articles(&articles, now());
        assert_eq!(
            default.clusters.len(),
            1,
            "the low-similarity canonical-entity link should survive the default cutoff"
        );
        let strict = cluster_articles_with_threshold(&articles, 0.95, now());
        assert_eq!(strict.clusters.len(), 2);
        assert_ne!(
            strict.assignments[0].cluster_id,
            strict.assignments[1].cluster_id
        );
        assert!(
            strict
                .assignments
                .iter()
                .all(|assignment| assignment.corroboration_count == 1)
        );
    }

    #[test]
    fn unrelated_stories_keep_independent_cluster_ids() {
        let articles = vec![
            article("a", "Copom mantem juros e IPCA", "InfoMoney"),
            article("b", "Nvidia apresenta GPU para data center", "TechCrunch"),
        ];
        let result = cluster_articles(&articles, now());
        assert_eq!(result.clusters.len(), 2);
        assert_eq!(result.assignments.len(), 2);
        assert_ne!(
            result.assignments[0].cluster_id,
            result.assignments[1].cluster_id
        );
    }
}
