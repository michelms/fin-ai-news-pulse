//! Shared sync wire format between the native CLI and the Cloudflare Worker.

use crate::domain::models::{EditorialPostDraft, EnrichedArticle, StoryCluster};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Compact payload POSTed by `fin-ai-news-pulse sync` to `/internal/sync`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncPayload {
    pub generated_at: DateTime<Utc>,
    pub articles: Vec<EnrichedArticle>,
    pub story_clusters: Vec<StoryCluster>,
    #[serde(default)]
    pub market_snapshot: Option<SyncMarketSnapshot>,
    pub ingestion_run: SyncIngestionRun,
    #[serde(default)]
    pub editorial_posts: Vec<EditorialPostDraft>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SyncMarketSnapshot {
    pub captured_at: DateTime<Utc>,
    pub payload: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SyncIngestionRun {
    pub started_at: DateTime<Utc>,
    pub finished_at: DateTime<Utc>,
    pub fetched: i64,
    pub inserted: i64,
    pub status: String,
    pub detail: String,
    #[serde(default)]
    pub items_in_window: i64,
    #[serde(default)]
    pub items_dropped_age: i64,
    #[serde(default)]
    pub items_dropped_relevance: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SyncResponse {
    pub ok: bool,
    pub articles_upserted: u64,
    pub clusters_upserted: u64,
    pub editorials_upserted: u64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::models::SentimentLabel;
    use chrono::TimeZone;
    use serde_json::json;

    fn timestamp(value: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(value)
            .expect("test timestamp")
            .with_timezone(&Utc)
    }

    fn sample_payload() -> SyncPayload {
        let now = timestamp("2027-01-02T09:00:00Z");
        let article = EnrichedArticle {
            article_id: "a1".to_owned(),
            title: "Copom corta Selic".to_owned(),
            published_at: now,
            published_epoch: now.timestamp(),
            published_day_sp: "2027-01-02".to_owned(),
            ..EnrichedArticle::default()
        };

        SyncPayload {
            generated_at: now,
            articles: vec![article],
            story_clusters: vec![StoryCluster {
                cluster_id: "c1".to_owned(),
                lead_article_id: "a1".to_owned(),
                theme: "monetary".to_owned(),
                source_count: 2,
                entity_symbols: vec!["SELIC".to_owned()],
                avg_sentiment: SentimentLabel::Bullish,
                updated_at: now,
            }],
            market_snapshot: Some(SyncMarketSnapshot {
                captured_at: now,
                payload: json!({"quotes": [], "mood": {"tone": "Neutro"}}),
            }),
            ingestion_run: SyncIngestionRun {
                started_at: now,
                finished_at: now,
                fetched: 12,
                inserted: 4,
                status: "ok".to_owned(),
                detail: "feeds ok 13/13".to_owned(),
                items_in_window: 10,
                items_dropped_age: 2,
                items_dropped_relevance: 1,
            },
            editorial_posts: vec![EditorialPostDraft {
                edition_type: "Morning Call".to_owned(),
                edition_date: "02/01/2027".to_owned(),
                headline: "Morning Call".to_owned(),
                body_markdown: "# Morning Call".to_owned(),
                provider: "offline".to_owned(),
                quality: vec![],
                market_snapshot: json!({}),
            }],
        }
    }

    #[test]
    fn sync_payload_round_trips_json() {
        let payload = sample_payload();
        let encoded = serde_json::to_string(&payload).expect("serialize payload");
        let decoded: SyncPayload = serde_json::from_str(&encoded).expect("deserialize payload");

        assert_eq!(decoded.generated_at, payload.generated_at);
        assert_eq!(decoded.articles.len(), 1);
        assert_eq!(decoded.articles[0].article_id, "a1");
        assert_eq!(decoded.story_clusters.len(), 1);
        assert_eq!(decoded.story_clusters[0].cluster_id, "c1");
        assert_eq!(
            decoded.story_clusters[0].updated_at,
            payload.story_clusters[0].updated_at
        );
        assert_eq!(decoded.market_snapshot, payload.market_snapshot);
        assert_eq!(decoded.ingestion_run, payload.ingestion_run);
        assert_eq!(decoded.editorial_posts.len(), 1);
        assert_eq!(decoded.editorial_posts[0].edition_type, "Morning Call");
    }

    #[test]
    fn optional_sections_default_when_omitted() {
        let generated_at: DateTime<Utc> = Utc
            .with_ymd_and_hms(2027, 1, 2, 9, 0, 0)
            .single()
            .expect("valid timestamp");
        let raw = format!(
            r#"{{"generated_at":"{}","articles":[],"story_clusters":[],"ingestion_run":{{"started_at":"{}","finished_at":"{}","fetched":1,"inserted":0,"status":"ok","detail":"","items_in_window":0,"items_dropped_age":0,"items_dropped_relevance":0}}}}"#,
            generated_at.to_rfc3339(),
            generated_at.to_rfc3339(),
            generated_at.to_rfc3339(),
        );
        let decoded: SyncPayload = serde_json::from_str(&raw).expect("minimal payload");

        assert!(decoded.market_snapshot.is_none());
        assert!(decoded.editorial_posts.is_empty());
        assert!(decoded.articles.is_empty());
        assert_eq!(decoded.ingestion_run.items_in_window, 0);
    }

    #[test]
    fn sync_response_serializes_expected_wire_shape() {
        let response = SyncResponse {
            ok: true,
            articles_upserted: 12,
            clusters_upserted: 5,
            editorials_upserted: 1,
        };
        let value = serde_json::to_value(&response).expect("serialize response");
        assert_eq!(
            value,
            json!({
                "ok": true,
                "articles_upserted": 12,
                "clusters_upserted": 5,
                "editorials_upserted": 1,
            })
        );
    }
}
