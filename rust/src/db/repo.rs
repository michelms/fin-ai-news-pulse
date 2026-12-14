use super::{
    DbError,
    timestamp::{format_utc, parse_utc},
};
use crate::domain::{
    models::{
        EditorialFeedback, EditorialPost, EditorialPostDraft, EditorialPostVersion,
        EditorialStyleRule, EnrichedArticle, IngestionRun, IngestionRunCompletion, MarketSnapshot,
        RegionCode, SentimentLabel, StoryCluster, TopicCode,
    },
    time::{DayBucket, published_day_sp, resolve_day_bucket, window_days_sp},
};
use chrono::{DateTime, Utc};
use serde::{Serialize, de::DeserializeOwned};
use sqlx::{FromRow, QueryBuilder, Sqlite, SqlitePool};

const ARTICLE_COLUMNS: &str = r#"
    article_id, title, url, source_name, region, topic, summary_raw,
    executive_summary, sentiment, sentiment_score, entities_json, relevance_score,
    published_at, published_epoch, published_day_sp, theme, pulse_score, impact_score,
    corroboration_count, cluster_id, sentiment_confidence, read_minutes, source_tier,
    keywords_json, score_reasons_json, bullet_summary, market_relevance, on_topic,
    relevance_reason
"#;

const EDITORIAL_COLUMNS: &str = r#"
    id, edition_type, edition_date, headline, body_markdown, updated_at,
    provider, quality_json, market_snapshot_json, version
"#;

const INGESTION_COLUMNS: &str = r#"
    id, started_at, finished_at, fetched, inserted, status, detail,
    items_in_window, items_dropped_age, items_dropped_relevance
"#;

fn decode_json<T: DeserializeOwned>(value: &str, field: &'static str) -> Result<T, DbError> {
    serde_json::from_str(value).map_err(|source| DbError::InvalidJson { field, source })
}

fn encode_json<T: Serialize>(value: &T, field: &'static str) -> Result<String, DbError> {
    serde_json::to_string(value).map_err(|source| DbError::InvalidJson { field, source })
}

fn invalid_value(field: &'static str, value: impl Into<String>) -> DbError {
    DbError::InvalidValue {
        field,
        value: value.into(),
    }
}

// ---------------------------------------------------------------------------
// Articles
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FeedOrder {
    #[default]
    Pulse,
    Impact,
    Recency,
}

#[derive(Debug, Clone)]
pub struct FeedFilters<'a> {
    pub region: Option<&'a str>,
    pub topic: Option<&'a str>,
    pub theme: Option<&'a str>,
    pub sentiment: Option<&'a str>,
    pub q: Option<&'a str>,
    pub min_pulse: Option<f64>,
    /// Zero queries the full archive, matching the Python API.
    pub window_days: u8,
    pub order_by: FeedOrder,
    /// Include both relevant and off-topic stories when true.
    pub off_topic: bool,
    pub limit: u32,
}

impl Default for FeedFilters<'_> {
    fn default() -> Self {
        Self {
            region: None,
            topic: None,
            theme: None,
            sentiment: None,
            q: None,
            min_pulse: None,
            window_days: 3,
            order_by: FeedOrder::Pulse,
            off_topic: false,
            limit: 100,
        }
    }
}

#[derive(FromRow)]
struct ArticleRow {
    article_id: String,
    title: String,
    url: String,
    source_name: String,
    region: String,
    topic: String,
    summary_raw: String,
    executive_summary: String,
    sentiment: String,
    sentiment_score: f64,
    entities_json: String,
    relevance_score: f64,
    published_at: String,
    published_epoch: Option<i64>,
    published_day_sp: Option<String>,
    theme: Option<String>,
    pulse_score: Option<f64>,
    impact_score: Option<f64>,
    corroboration_count: Option<i64>,
    cluster_id: Option<String>,
    sentiment_confidence: Option<f64>,
    read_minutes: Option<i64>,
    source_tier: Option<String>,
    keywords_json: Option<String>,
    score_reasons_json: Option<String>,
    bullet_summary: Option<String>,
    market_relevance: Option<f64>,
    on_topic: Option<bool>,
    relevance_reason: Option<String>,
}

impl ArticleRow {
    fn into_domain(self, now_utc: DateTime<Utc>) -> Result<EnrichedArticle, DbError> {
        let published_at = parse_utc(&self.published_at)?;
        let region = self
            .region
            .parse::<RegionCode>()
            .map_err(|_| invalid_value("region", self.region.clone()))?;
        let sentiment = self
            .sentiment
            .parse::<SentimentLabel>()
            .map_err(|_| invalid_value("sentiment", self.sentiment.clone()))?;
        let entities = decode_json(&self.entities_json, "entities_json")?;
        let keywords = decode_json(
            self.keywords_json.as_deref().unwrap_or("[]"),
            "keywords_json",
        )?;
        let score_reasons = decode_json(
            self.score_reasons_json.as_deref().unwrap_or("[]"),
            "score_reasons_json",
        )?;
        let published_day = self
            .published_day_sp
            .filter(|day| !day.is_empty())
            .unwrap_or_else(|| published_day_sp(published_at));
        let theme = self.theme.unwrap_or_else(|| "equities".to_owned());
        let theme_label = crate::domain::themes::theme_for_key(&theme)
            .label
            .to_owned();

        Ok(EnrichedArticle {
            article_id: self.article_id,
            title: self.title,
            url: self.url,
            source_name: self.source_name,
            region,
            topic: TopicCode::from_db(&self.topic),
            summary_raw: self.summary_raw,
            executive_summary: self.executive_summary,
            sentiment,
            sentiment_score: self.sentiment_score,
            entities,
            relevance_score: self.relevance_score,
            published_at,
            published_epoch: self
                .published_epoch
                .unwrap_or_else(|| published_at.timestamp()),
            published_day_sp: published_day,
            day_bucket: resolve_day_bucket(published_at, now_utc).unwrap_or(DayBucket::TwoDaysAgo),
            theme,
            theme_label,
            pulse_score: self.pulse_score.unwrap_or(0.0),
            impact_score: self.impact_score.unwrap_or(0.0),
            corroboration_count: self.corroboration_count.unwrap_or(1),
            cluster_id: self.cluster_id.unwrap_or_default(),
            sentiment_confidence: self.sentiment_confidence.unwrap_or(0.0),
            read_minutes: self.read_minutes.unwrap_or(1),
            source_tier: self.source_tier.unwrap_or_else(|| "Tier 3".to_owned()),
            keywords,
            score_reasons,
            bullet_summary: self.bullet_summary.unwrap_or_default(),
            market_relevance: self.market_relevance.unwrap_or(0.0),
            on_topic: self.on_topic.unwrap_or(true),
            relevance_reason: self.relevance_reason.unwrap_or_default(),
        })
    }
}

/// Insert enriched articles in one transaction, leaving existing IDs untouched
/// just like Python's `upsert_articles`. Returns the number inserted.
pub async fn upsert_articles(
    pool: &SqlitePool,
    articles: &[EnrichedArticle],
) -> Result<u64, DbError> {
    let mut transaction = pool.begin().await?;
    let mut inserted = 0_u64;

    for article in articles {
        let entities_json = encode_json(&article.entities, "entities_json")?;
        let keywords_json = encode_json(&article.keywords, "keywords_json")?;
        let score_reasons_json = encode_json(&article.score_reasons, "score_reasons_json")?;
        let published_epoch = article.published_at.timestamp();
        let published_day = published_day_sp(article.published_at);

        let result = sqlx::query(
            r#"
            INSERT INTO articles (
                article_id, title, url, source_name, region, topic, summary_raw,
                executive_summary, sentiment, sentiment_score, entities_json,
                relevance_score, published_at, published_epoch, published_day_sp,
                theme, pulse_score, impact_score, corroboration_count, cluster_id,
                sentiment_confidence, read_minutes, source_tier, keywords_json,
                score_reasons_json, bullet_summary, market_relevance, on_topic,
                relevance_reason
            ) VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15,
                ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27, ?28, ?29
            )
            ON CONFLICT(article_id) DO NOTHING
            "#,
        )
        .bind(&article.article_id)
        .bind(&article.title)
        .bind(&article.url)
        .bind(&article.source_name)
        .bind(article.region.as_str())
        .bind(article.topic.as_str())
        .bind(&article.summary_raw)
        .bind(&article.executive_summary)
        .bind(article.sentiment.as_str())
        .bind(article.sentiment_score)
        .bind(entities_json)
        .bind(article.relevance_score)
        .bind(format_utc(article.published_at))
        .bind(published_epoch)
        .bind(published_day)
        .bind(&article.theme)
        .bind(article.pulse_score)
        .bind(article.impact_score)
        .bind(article.corroboration_count)
        .bind(&article.cluster_id)
        .bind(article.sentiment_confidence)
        .bind(article.read_minutes)
        .bind(&article.source_tier)
        .bind(keywords_json)
        .bind(score_reasons_json)
        .bind(&article.bullet_summary)
        .bind(article.market_relevance)
        .bind(article.on_topic)
        .bind(&article.relevance_reason)
        .execute(&mut *transaction)
        .await?;
        inserted += result.rows_affected();
    }

    transaction.commit().await?;
    Ok(inserted)
}

pub async fn query_feed(
    pool: &SqlitePool,
    filters: &FeedFilters<'_>,
    now_utc: DateTime<Utc>,
) -> Result<Vec<EnrichedArticle>, DbError> {
    let days = window_days_sp(now_utc, filters.window_days);
    let windowed = filters.window_days > 0;
    let mut query = QueryBuilder::<Sqlite>::new("SELECT ");
    query.push(ARTICLE_COLUMNS);
    query.push(" FROM articles WHERE 1 = 1");

    if !filters.off_topic {
        query.push(" AND on_topic = 1");
    }
    if windowed {
        query.push(" AND published_day_sp IN (");
        let mut values = query.separated(", ");
        for day in days {
            values.push_bind(day);
        }
        values.push_unseparated(")");
    }
    if let Some(region) = active_filter(filters.region) {
        query.push(" AND region = ").push_bind(region);
    }
    if let Some(topic) = active_filter(filters.topic) {
        if topic == TopicCode::EconomicsAndFinance.as_str() {
            query.push(" AND topic IN ('Economics and Finance', 'Economy', 'Finance')");
        } else {
            query.push(" AND topic = ").push_bind(topic);
        }
    }
    if let Some(theme) = active_filter(filters.theme) {
        query.push(" AND theme = ").push_bind(theme);
    }
    if let Some(sentiment) = active_filter(filters.sentiment) {
        query.push(" AND sentiment = ").push_bind(sentiment);
    }
    if let Some(search) = filters.q.map(str::trim).filter(|value| !value.is_empty()) {
        let pattern = format!("%{search}%");
        query.push(" AND (title LIKE ");
        query.push_bind(pattern.clone());
        query.push(" OR executive_summary LIKE ");
        query.push_bind(pattern.clone());
        query.push(" OR entities_json LIKE ");
        query.push_bind(pattern);
        query.push(")");
    }
    if let Some(min_pulse) = filters.min_pulse {
        query.push(" AND pulse_score >= ").push_bind(min_pulse);
    }

    match (filters.order_by, windowed) {
        (FeedOrder::Pulse, true) => {
            query.push(" ORDER BY published_day_sp DESC, pulse_score DESC, published_epoch DESC")
        }
        (FeedOrder::Impact, true) => {
            query.push(" ORDER BY published_day_sp DESC, impact_score DESC, published_epoch DESC")
        }
        (FeedOrder::Recency, true) => {
            query.push(" ORDER BY published_day_sp DESC, published_epoch DESC")
        }
        (FeedOrder::Pulse, false) => query.push(" ORDER BY pulse_score DESC, published_epoch DESC"),
        (FeedOrder::Impact, false) => {
            query.push(" ORDER BY impact_score DESC, published_epoch DESC")
        }
        (FeedOrder::Recency, false) => query.push(" ORDER BY published_epoch DESC"),
    };
    query.push(" LIMIT ").push_bind(i64::from(filters.limit));

    let rows = query.build_query_as::<ArticleRow>().fetch_all(pool).await?;
    rows.into_iter()
        .map(|row| row.into_domain(now_utc))
        .collect()
}

pub async fn count_articles(pool: &SqlitePool) -> Result<i64, DbError> {
    let (count,) = sqlx::query_as::<_, (i64,)>("SELECT COUNT(*) FROM articles")
        .fetch_one(pool)
        .await?;
    Ok(count)
}

// ---------------------------------------------------------------------------
// Story clusters
// ---------------------------------------------------------------------------

#[derive(FromRow)]
struct StoryClusterRow {
    cluster_id: String,
    lead_article_id: String,
    theme: String,
    source_count: i64,
    entity_symbols: String,
    avg_sentiment: String,
    updated_at: String,
}

impl StoryClusterRow {
    fn into_domain(self) -> Result<StoryCluster, DbError> {
        Ok(StoryCluster {
            cluster_id: self.cluster_id,
            lead_article_id: self.lead_article_id,
            theme: self.theme,
            source_count: self.source_count,
            entity_symbols: decode_json(&self.entity_symbols, "entity_symbols")?,
            avg_sentiment: self
                .avg_sentiment
                .parse::<SentimentLabel>()
                .map_err(|_| invalid_value("avg_sentiment", self.avg_sentiment.clone()))?,
            updated_at: parse_utc(&self.updated_at)?,
        })
    }
}

pub async fn upsert_story_clusters(
    pool: &SqlitePool,
    clusters: &[StoryCluster],
) -> Result<u64, DbError> {
    let mut transaction = pool.begin().await?;
    let mut affected = 0_u64;

    for cluster in clusters {
        let entities = encode_json(&cluster.entity_symbols, "entity_symbols")?;
        let result = sqlx::query(
            r#"
            INSERT INTO story_clusters (
                cluster_id, lead_article_id, theme, source_count,
                entity_symbols, avg_sentiment, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?)
            ON CONFLICT(cluster_id) DO UPDATE SET
                lead_article_id = excluded.lead_article_id,
                theme = excluded.theme,
                source_count = excluded.source_count,
                entity_symbols = excluded.entity_symbols,
                avg_sentiment = excluded.avg_sentiment,
                updated_at = excluded.updated_at
            "#,
        )
        .bind(&cluster.cluster_id)
        .bind(&cluster.lead_article_id)
        .bind(&cluster.theme)
        .bind(cluster.source_count)
        .bind(entities)
        .bind(cluster.avg_sentiment.as_str())
        .bind(format_utc(cluster.updated_at))
        .execute(&mut *transaction)
        .await?;
        affected += result.rows_affected();
    }

    transaction.commit().await?;
    Ok(affected)
}

pub async fn query_story_clusters(
    pool: &SqlitePool,
    theme: Option<&str>,
    min_source_count: Option<i64>,
    limit: u32,
) -> Result<Vec<StoryCluster>, DbError> {
    let mut query = QueryBuilder::<Sqlite>::new(
        "SELECT cluster_id, lead_article_id, theme, source_count, entity_symbols, \
         avg_sentiment, updated_at FROM story_clusters WHERE 1 = 1",
    );
    if let Some(theme) = active_filter(theme) {
        query.push(" AND theme = ").push_bind(theme);
    }
    if let Some(minimum) = min_source_count {
        query.push(" AND source_count >= ").push_bind(minimum);
    }
    query
        .push(" ORDER BY source_count DESC, updated_at DESC LIMIT ")
        .push_bind(i64::from(limit));

    let rows = query
        .build_query_as::<StoryClusterRow>()
        .fetch_all(pool)
        .await?;
    rows.into_iter().map(StoryClusterRow::into_domain).collect()
}

fn active_filter(value: Option<&str>) -> Option<&str> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty() && *value != "ALL")
}

// ---------------------------------------------------------------------------
// Editorial posts and revisions
// ---------------------------------------------------------------------------

#[derive(FromRow)]
struct EditorialPostRow {
    id: i64,
    edition_type: String,
    edition_date: String,
    headline: String,
    body_markdown: String,
    updated_at: String,
    provider: Option<String>,
    quality_json: Option<String>,
    market_snapshot_json: Option<String>,
    version: Option<i64>,
}

impl EditorialPostRow {
    fn into_domain(self) -> Result<EditorialPost, DbError> {
        Ok(EditorialPost {
            id: self.id,
            edition_type: self.edition_type,
            edition_date: self.edition_date,
            headline: self.headline,
            body_markdown: self.body_markdown,
            updated_at: parse_utc(&self.updated_at)?,
            provider: self.provider.unwrap_or_else(|| "offline".to_owned()),
            quality_json: self.quality_json.unwrap_or_else(|| "[]".to_owned()),
            market_snapshot_json: self.market_snapshot_json.unwrap_or_else(|| "{}".to_owned()),
            version: self.version.unwrap_or(1),
        })
    }
}

/// Save one edition per type/date. Updating archives the previous content in
/// `editorial_post_versions` and increments the version in the same transaction.
pub async fn save_editorial_post(
    pool: &SqlitePool,
    draft: &EditorialPostDraft,
    now_utc: DateTime<Utc>,
) -> Result<EditorialPost, DbError> {
    let quality_json = encode_json(&draft.quality, "quality_json")?;
    let market_snapshot_json = encode_json(&draft.market_snapshot, "market_snapshot_json")?;
    let now = format_utc(now_utc);
    let mut transaction = pool.begin().await?;

    let existing = sqlx::query_as::<_, EditorialPostRow>(&format!(
        "SELECT {EDITORIAL_COLUMNS} FROM editorial_posts \
             WHERE edition_type = ? AND edition_date = ? ORDER BY id DESC LIMIT 1"
    ))
    .bind(&draft.edition_type)
    .bind(&draft.edition_date)
    .fetch_optional(&mut *transaction)
    .await?;

    let post_id = if let Some(existing) = existing {
        sqlx::query(
            r#"
            INSERT INTO editorial_post_versions (
                post_id, headline, body_markdown, provider, created_at
            ) VALUES (?, ?, ?, ?, ?)
            "#,
        )
        .bind(existing.id)
        .bind(&existing.headline)
        .bind(&existing.body_markdown)
        .bind(existing.provider.as_deref().unwrap_or("offline"))
        .bind(&now)
        .execute(&mut *transaction)
        .await?;

        sqlx::query(
            r#"
            UPDATE editorial_posts
            SET headline = ?, body_markdown = ?, updated_at = ?, provider = ?,
                quality_json = ?, market_snapshot_json = ?, version = ?
            WHERE id = ?
            "#,
        )
        .bind(&draft.headline)
        .bind(&draft.body_markdown)
        .bind(&now)
        .bind(&draft.provider)
        .bind(&quality_json)
        .bind(&market_snapshot_json)
        .bind(existing.version.unwrap_or(1) + 1)
        .bind(existing.id)
        .execute(&mut *transaction)
        .await?;
        existing.id
    } else {
        sqlx::query(
            r#"
            INSERT INTO editorial_posts (
                edition_type, edition_date, headline, body_markdown, updated_at,
                provider, quality_json, market_snapshot_json, version
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, 1)
            "#,
        )
        .bind(&draft.edition_type)
        .bind(&draft.edition_date)
        .bind(&draft.headline)
        .bind(&draft.body_markdown)
        .bind(&now)
        .bind(&draft.provider)
        .bind(&quality_json)
        .bind(&market_snapshot_json)
        .execute(&mut *transaction)
        .await?
        .last_insert_rowid()
    };

    let row = sqlx::query_as::<_, EditorialPostRow>(&format!(
        "SELECT {EDITORIAL_COLUMNS} FROM editorial_posts WHERE id = ?"
    ))
    .bind(post_id)
    .fetch_one(&mut *transaction)
    .await?;
    let post = row.into_domain()?;
    transaction.commit().await?;
    Ok(post)
}

pub async fn get_latest_editorial_post(
    pool: &SqlitePool,
    edition_type: &str,
) -> Result<Option<EditorialPost>, DbError> {
    let row = sqlx::query_as::<_, EditorialPostRow>(&format!(
        "SELECT {EDITORIAL_COLUMNS} FROM editorial_posts \
         WHERE edition_type = ? ORDER BY id DESC LIMIT 1"
    ))
    .bind(edition_type)
    .fetch_optional(pool)
    .await?;
    row.map(EditorialPostRow::into_domain).transpose()
}

pub async fn list_editorial_posts(
    pool: &SqlitePool,
    limit: u32,
) -> Result<Vec<EditorialPost>, DbError> {
    let rows = sqlx::query_as::<_, EditorialPostRow>(&format!(
        "SELECT {EDITORIAL_COLUMNS} FROM editorial_posts ORDER BY id DESC LIMIT ?"
    ))
    .bind(i64::from(limit))
    .fetch_all(pool)
    .await?;
    rows.into_iter()
        .map(EditorialPostRow::into_domain)
        .collect()
}

#[derive(FromRow)]
struct EditorialVersionRow {
    id: i64,
    post_id: i64,
    headline: String,
    body_markdown: String,
    provider: String,
    created_at: String,
}

impl EditorialVersionRow {
    fn into_domain(self) -> Result<EditorialPostVersion, DbError> {
        Ok(EditorialPostVersion {
            id: self.id,
            post_id: self.post_id,
            headline: self.headline,
            body_markdown: self.body_markdown,
            provider: self.provider,
            created_at: parse_utc(&self.created_at)?,
        })
    }
}

pub async fn list_editorial_versions(
    pool: &SqlitePool,
    post_id: i64,
    limit: u32,
) -> Result<Vec<EditorialPostVersion>, DbError> {
    let rows = sqlx::query_as::<_, EditorialVersionRow>(
        r#"
        SELECT id, post_id, headline, body_markdown, provider, created_at
        FROM editorial_post_versions
        WHERE post_id = ?
        ORDER BY id DESC
        LIMIT ?
        "#,
    )
    .bind(post_id)
    .bind(i64::from(limit))
    .fetch_all(pool)
    .await?;
    rows.into_iter()
        .map(EditorialVersionRow::into_domain)
        .collect()
}

// ---------------------------------------------------------------------------
// Editorial feedback and learned style rules
// ---------------------------------------------------------------------------

#[derive(FromRow)]
struct FeedbackRow {
    id: i64,
    edition_type: String,
    feedback_note: String,
    created_at: String,
}

impl FeedbackRow {
    fn into_domain(self) -> Result<EditorialFeedback, DbError> {
        Ok(EditorialFeedback {
            id: self.id,
            edition_type: self.edition_type,
            feedback_note: self.feedback_note,
            created_at: parse_utc(&self.created_at)?,
        })
    }
}

pub async fn add_editorial_feedback(
    pool: &SqlitePool,
    feedback_note: &str,
    edition_type: &str,
    now_utc: DateTime<Utc>,
) -> Result<EditorialFeedback, DbError> {
    let id = sqlx::query(
        "INSERT INTO editorial_feedback (edition_type, feedback_note, created_at) VALUES (?, ?, ?)",
    )
    .bind(edition_type)
    .bind(feedback_note.trim())
    .bind(format_utc(now_utc))
    .execute(pool)
    .await?
    .last_insert_rowid();

    let row = sqlx::query_as::<_, FeedbackRow>(
        "SELECT id, edition_type, feedback_note, created_at FROM editorial_feedback WHERE id = ?",
    )
    .bind(id)
    .fetch_one(pool)
    .await?;
    row.into_domain()
}

pub async fn list_editorial_feedback(
    pool: &SqlitePool,
    limit: u32,
) -> Result<Vec<EditorialFeedback>, DbError> {
    let rows = sqlx::query_as::<_, FeedbackRow>(
        "SELECT id, edition_type, feedback_note, created_at \
         FROM editorial_feedback ORDER BY id DESC LIMIT ?",
    )
    .bind(i64::from(limit))
    .fetch_all(pool)
    .await?;
    rows.into_iter().map(FeedbackRow::into_domain).collect()
}

#[derive(FromRow)]
struct StyleRuleRow {
    id: i64,
    rule: String,
    edition_type: String,
    source: String,
    active: bool,
    created_at: String,
}

impl StyleRuleRow {
    fn into_domain(self) -> Result<EditorialStyleRule, DbError> {
        Ok(EditorialStyleRule {
            id: self.id,
            rule: self.rule,
            edition_type: self.edition_type,
            source: self.source,
            active: self.active,
            created_at: parse_utc(&self.created_at)?,
        })
    }
}

pub async fn add_style_rule(
    pool: &SqlitePool,
    rule: &str,
    edition_type: &str,
    source: &str,
    now_utc: DateTime<Utc>,
) -> Result<EditorialStyleRule, DbError> {
    let id = sqlx::query(
        "INSERT INTO editorial_style_rules (rule, edition_type, source, active, created_at) \
         VALUES (?, ?, ?, 1, ?)",
    )
    .bind(rule.trim())
    .bind(edition_type)
    .bind(source)
    .bind(format_utc(now_utc))
    .execute(pool)
    .await?
    .last_insert_rowid();

    let row = sqlx::query_as::<_, StyleRuleRow>(
        "SELECT id, rule, edition_type, source, active, created_at \
         FROM editorial_style_rules WHERE id = ?",
    )
    .bind(id)
    .fetch_one(pool)
    .await?;
    row.into_domain()
}

pub async fn list_style_rules(
    pool: &SqlitePool,
    edition_type: Option<&str>,
    limit: u32,
) -> Result<Vec<EditorialStyleRule>, DbError> {
    let mut query = QueryBuilder::<Sqlite>::new(
        "SELECT id, rule, edition_type, source, active, created_at \
         FROM editorial_style_rules WHERE active = 1",
    );
    if let Some(edition_type) = active_filter(edition_type) {
        query
            .push(" AND (edition_type = ")
            .push_bind(edition_type)
            .push(" OR edition_type = 'ALL')");
    }
    query
        .push(" ORDER BY id DESC LIMIT ")
        .push_bind(i64::from(limit));

    let rows = query
        .build_query_as::<StyleRuleRow>()
        .fetch_all(pool)
        .await?;
    rows.into_iter().map(StyleRuleRow::into_domain).collect()
}

pub async fn deactivate_style_rule(pool: &SqlitePool, rule_id: i64) -> Result<bool, DbError> {
    let result = sqlx::query("UPDATE editorial_style_rules SET active = 0 WHERE id = ?")
        .bind(rule_id)
        .execute(pool)
        .await?;
    Ok(result.rows_affected() > 0)
}

// ---------------------------------------------------------------------------
// Ingestion health and market snapshots
// ---------------------------------------------------------------------------

#[derive(FromRow)]
struct IngestionRunRow {
    id: i64,
    started_at: String,
    finished_at: Option<String>,
    fetched: i64,
    inserted: i64,
    status: String,
    detail: String,
    items_in_window: Option<i64>,
    items_dropped_age: Option<i64>,
    items_dropped_relevance: Option<i64>,
}

impl IngestionRunRow {
    fn into_domain(self) -> Result<IngestionRun, DbError> {
        Ok(IngestionRun {
            id: self.id,
            started_at: parse_utc(&self.started_at)?,
            finished_at: self.finished_at.as_deref().map(parse_utc).transpose()?,
            fetched: self.fetched,
            inserted: self.inserted,
            status: self.status,
            detail: self.detail,
            items_in_window: self.items_in_window.unwrap_or(0),
            items_dropped_age: self.items_dropped_age.unwrap_or(0),
            items_dropped_relevance: self.items_dropped_relevance.unwrap_or(0),
        })
    }
}

pub async fn start_ingestion_run(
    pool: &SqlitePool,
    started_at: DateTime<Utc>,
) -> Result<IngestionRun, DbError> {
    let id = sqlx::query(
        r#"
        INSERT INTO ingestion_runs (
            started_at, finished_at, fetched, inserted, status, detail,
            items_in_window, items_dropped_age, items_dropped_relevance
        ) VALUES (?, NULL, 0, 0, 'running', '', 0, 0, 0)
        "#,
    )
    .bind(format_utc(started_at))
    .execute(pool)
    .await?
    .last_insert_rowid();

    let row = sqlx::query_as::<_, IngestionRunRow>(&format!(
        "SELECT {INGESTION_COLUMNS} FROM ingestion_runs WHERE id = ?"
    ))
    .bind(id)
    .fetch_one(pool)
    .await?;
    row.into_domain()
}

pub async fn finish_ingestion_run(
    pool: &SqlitePool,
    run_id: i64,
    completion: &IngestionRunCompletion,
) -> Result<Option<IngestionRun>, DbError> {
    let detail: String = completion.detail.chars().take(1000).collect();
    sqlx::query(
        r#"
        UPDATE ingestion_runs
        SET finished_at = ?, fetched = ?, inserted = ?, status = ?, detail = ?,
            items_in_window = ?, items_dropped_age = ?, items_dropped_relevance = ?
        WHERE id = ?
        "#,
    )
    .bind(format_utc(completion.finished_at))
    .bind(completion.fetched)
    .bind(completion.inserted)
    .bind(&completion.status)
    .bind(detail)
    .bind(completion.items_in_window)
    .bind(completion.items_dropped_age)
    .bind(completion.items_dropped_relevance)
    .bind(run_id)
    .execute(pool)
    .await?;

    let row = sqlx::query_as::<_, IngestionRunRow>(&format!(
        "SELECT {INGESTION_COLUMNS} FROM ingestion_runs WHERE id = ?"
    ))
    .bind(run_id)
    .fetch_optional(pool)
    .await?;
    row.map(IngestionRunRow::into_domain).transpose()
}

pub async fn last_ingestion_run(pool: &SqlitePool) -> Result<Option<IngestionRun>, DbError> {
    let row = sqlx::query_as::<_, IngestionRunRow>(&format!(
        "SELECT {INGESTION_COLUMNS} FROM ingestion_runs ORDER BY id DESC LIMIT 1"
    ))
    .fetch_optional(pool)
    .await?;
    row.map(IngestionRunRow::into_domain).transpose()
}

pub async fn latest_ingestion_at(pool: &SqlitePool) -> Result<Option<DateTime<Utc>>, DbError> {
    Ok(last_ingestion_run(pool)
        .await?
        .and_then(|run| run.finished_at))
}

#[derive(FromRow)]
struct MarketSnapshotRow {
    id: i64,
    captured_at: String,
    payload_json: String,
}

impl MarketSnapshotRow {
    fn into_domain(self) -> Result<MarketSnapshot, DbError> {
        Ok(MarketSnapshot {
            id: self.id,
            captured_at: parse_utc(&self.captured_at)?,
            payload_json: self.payload_json,
        })
    }
}

pub async fn save_market_snapshot(
    pool: &SqlitePool,
    payload: &serde_json::Value,
    captured_at: DateTime<Utc>,
) -> Result<MarketSnapshot, DbError> {
    let id = sqlx::query("INSERT INTO market_snapshots (captured_at, payload_json) VALUES (?, ?)")
        .bind(format_utc(captured_at))
        .bind(encode_json(payload, "payload_json")?)
        .execute(pool)
        .await?
        .last_insert_rowid();
    let row = sqlx::query_as::<_, MarketSnapshotRow>(
        "SELECT id, captured_at, payload_json FROM market_snapshots WHERE id = ?",
    )
    .bind(id)
    .fetch_one(pool)
    .await?;
    row.into_domain()
}

pub async fn latest_market_snapshot(pool: &SqlitePool) -> Result<Option<MarketSnapshot>, DbError> {
    let row = sqlx::query_as::<_, MarketSnapshotRow>(
        "SELECT id, captured_at, payload_json FROM market_snapshots ORDER BY id DESC LIMIT 1",
    )
    .fetch_optional(pool)
    .await?;
    row.map(MarketSnapshotRow::into_domain).transpose()
}
