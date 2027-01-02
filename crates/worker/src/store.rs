//! D1-backed repository for the Cloudflare Worker.
//!
//! SQL mirrors `src/db/repo.rs` so the Cloudflare deployment shares the same
//! schema, projections and query semantics as the native SQLx backend.

use chrono::{DateTime, NaiveDateTime, SecondsFormat, Utc};
use fin_ai_news_pulse_core::{
    domain::{
        models::{
            EditorialFeedback, EditorialPost, EditorialPostDraft, EditorialPostVersion,
            EditorialStyleRule, EnrichedArticle, RegionCode, SentimentLabel, StoryCluster,
            TopicCode,
        },
        themes::theme_for_key,
        time::{DayBucket, published_day_sp, resolve_day_bucket, window_days_sp},
    },
    market::Quote,
    sync::{SyncIngestionRun, SyncMarketSnapshot, SyncPayload, SyncResponse},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use worker::{D1Database, D1PreparedStatement, D1Result, Result, wasm_bindgen::JsValue};

const ARTICLE_COLUMNS: &str = r#"
    article_id, title, url, source_name, region, topic, summary_raw,
    executive_summary, sentiment, sentiment_score, entities_json, relevance_score,
    published_at, published_epoch, published_day_sp, theme, pulse_score, impact_score,
    corroboration_count, cluster_id, sentiment_confidence, read_minutes, source_tier,
    keywords_json, score_reasons_json, bullet_summary, market_relevance,
    CAST(on_topic AS INTEGER) AS on_topic, relevance_reason
"#;

const EDITORIAL_COLUMNS: &str = r#"
    id, edition_type, edition_date, headline, body_markdown, updated_at,
    provider, quality_json, market_snapshot_json, version
"#;

fn js<T: Serialize>(value: &T) -> Result<JsValue> {
    Ok(worker::d1::serde_wasm_bindgen::to_value(value)?)
}

fn statement(db: &D1Database, sql: &str, values: &[JsValue]) -> Result<D1PreparedStatement> {
    let statement = db.prepare(sql);
    if values.is_empty() {
        Ok(statement)
    } else {
        statement.bind(values)
    }
}

fn ensure_success(result: &D1Result) -> Result<()> {
    if result.success() {
        Ok(())
    } else {
        Err(worker::Error::from(
            result
                .error()
                .unwrap_or_else(|| "D1 statement failed".to_owned()),
        ))
    }
}

fn rows_changed(result: &D1Result) -> u64 {
    result
        .meta()
        .ok()
        .flatten()
        .and_then(|meta| meta.changes)
        .and_then(|changes| u64::try_from(changes).ok())
        .unwrap_or(0)
}

pub fn format_utc(value: DateTime<Utc>) -> String {
    value.to_rfc3339_opts(SecondsFormat::Micros, false)
}

fn parse_utc(value: &str) -> Result<DateTime<Utc>> {
    if let Ok(parsed) = DateTime::parse_from_rfc3339(value) {
        return Ok(parsed.with_timezone(&Utc));
    }
    for format in ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%d %H:%M:%S%.f"] {
        if let Ok(parsed) = NaiveDateTime::parse_from_str(value, format) {
            return Ok(parsed.and_utc());
        }
    }
    Err(worker::Error::from(format!(
        "invalid UTC timestamp {value:?}"
    )))
}

fn decode_json<T: DeserializeOwned>(value: &str, field: &'static str) -> Result<T> {
    serde_json::from_str(value)
        .map_err(|error| worker::Error::from(format!("invalid JSON in {field}: {error}")))
}

// ---------------------------------------------------------------------------
// Articles and clusters
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FeedOrder {
    #[default]
    Pulse,
    Impact,
    Recency,
}

#[derive(Debug, Clone)]
pub struct FeedFilters {
    pub region: Option<String>,
    pub topic: Option<String>,
    pub theme: Option<String>,
    pub sentiment: Option<String>,
    pub q: Option<String>,
    pub min_pulse: Option<f64>,
    pub window_days: u8,
    pub order_by: FeedOrder,
    pub off_topic: bool,
    pub limit: u32,
}

impl Default for FeedFilters {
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

#[derive(Deserialize)]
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
    on_topic: Option<i64>,
    relevance_reason: Option<String>,
}

impl ArticleRow {
    fn into_domain(self, now_utc: DateTime<Utc>) -> Result<EnrichedArticle> {
        let published_at = parse_utc(&self.published_at)?;
        let region = self
            .region
            .parse::<RegionCode>()
            .map_err(worker::Error::from)?;
        let sentiment = self
            .sentiment
            .parse::<SentimentLabel>()
            .map_err(worker::Error::from)?;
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
        let theme_label = theme_for_key(&theme).label.to_owned();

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
            on_topic: self.on_topic.unwrap_or(1) != 0,
            relevance_reason: self.relevance_reason.unwrap_or_default(),
        })
    }
}

fn active_filter(value: Option<&str>) -> Option<&str> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty() && *value != "ALL")
}

pub async fn count_articles(db: &D1Database) -> Result<i64> {
    #[derive(Deserialize)]
    struct CountRow {
        count: i64,
    }
    let row = statement(
        db,
        "SELECT CAST(COUNT(*) AS INTEGER) AS count FROM articles",
        &[],
    )?
    .first::<CountRow>(None)
    .await?;
    Ok(row.map_or(0, |row| row.count))
}

pub async fn query_feed(
    db: &D1Database,
    filters: &FeedFilters,
    now_utc: DateTime<Utc>,
) -> Result<Vec<EnrichedArticle>> {
    let days = window_days_sp(now_utc, filters.window_days);
    let windowed = filters.window_days > 0;
    let mut query = format!("SELECT {ARTICLE_COLUMNS} FROM articles WHERE 1 = 1");
    let mut params: Vec<JsValue> = Vec::new();

    if !filters.off_topic {
        query.push_str(" AND on_topic = 1");
    }
    if windowed {
        query.push_str(" AND published_day_sp IN (");
        for (index, day) in days.iter().enumerate() {
            if index > 0 {
                query.push_str(", ");
            }
            query.push('?');
            params.push(js(day)?);
        }
        query.push(')');
    }
    if let Some(region) = active_filter(filters.region.as_deref()) {
        query.push_str(" AND region = ?");
        params.push(js(&region)?);
    }
    if let Some(topic) = active_filter(filters.topic.as_deref()) {
        if topic == TopicCode::EconomicsAndFinance.as_str() {
            query.push_str(" AND topic IN ('Economics and Finance', 'Economy', 'Finance')");
        } else {
            query.push_str(" AND topic = ?");
            params.push(js(&topic)?);
        }
    }
    if let Some(theme) = active_filter(filters.theme.as_deref()) {
        query.push_str(" AND theme = ?");
        params.push(js(&theme)?);
    }
    if let Some(sentiment) = active_filter(filters.sentiment.as_deref()) {
        query.push_str(" AND sentiment = ?");
        params.push(js(&sentiment)?);
    }
    if let Some(search) = filters
        .q
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
    {
        let pattern = format!("%{search}%");
        query.push_str(" AND (title LIKE ? OR executive_summary LIKE ? OR entities_json LIKE ?)");
        params.push(js(&pattern)?);
        params.push(js(&pattern)?);
        params.push(js(&pattern)?);
    }
    if let Some(min_pulse) = filters.min_pulse {
        query.push_str(" AND pulse_score >= ?");
        params.push(js(&min_pulse)?);
    }

    match (filters.order_by, windowed) {
        (FeedOrder::Pulse, true) => {
            query.push_str(
                " ORDER BY published_day_sp DESC, pulse_score DESC, published_epoch DESC",
            );
        }
        (FeedOrder::Impact, true) => {
            query.push_str(
                " ORDER BY published_day_sp DESC, impact_score DESC, published_epoch DESC",
            );
        }
        (FeedOrder::Recency, true) => {
            query.push_str(" ORDER BY published_day_sp DESC, published_epoch DESC");
        }
        (FeedOrder::Pulse, false) => {
            query.push_str(" ORDER BY pulse_score DESC, published_epoch DESC");
        }
        (FeedOrder::Impact, false) => {
            query.push_str(" ORDER BY impact_score DESC, published_epoch DESC");
        }
        (FeedOrder::Recency, false) => {
            query.push_str(" ORDER BY published_epoch DESC");
        }
    }
    query.push_str(" LIMIT ?");
    params.push(js(&i64::from(filters.limit))?);

    let result = statement(db, &query, &params)?.all().await?;
    ensure_success(&result)?;
    let rows = result.results::<ArticleRow>()?;
    let mut articles = Vec::with_capacity(rows.len());
    for row in rows {
        articles.push(row.into_domain(now_utc)?);
    }
    Ok(articles)
}

fn prepare_article_statement(
    db: &D1Database,
    article: &EnrichedArticle,
) -> Result<D1PreparedStatement> {
    let values = vec![
        js(&article.article_id)?,
        js(&article.title)?,
        js(&article.url)?,
        js(&article.source_name)?,
        js(&article.region.as_str())?,
        js(&article.topic.as_str())?,
        js(&article.summary_raw)?,
        js(&article.executive_summary)?,
        js(&article.sentiment.as_str())?,
        js(&article.sentiment_score)?,
        js(&serde_json::to_string(&article.entities)?)?,
        js(&article.relevance_score)?,
        js(&format_utc(article.published_at))?,
        js(&article.published_at.timestamp())?,
        js(&published_day_sp(article.published_at))?,
        js(&article.theme)?,
        js(&article.pulse_score)?,
        js(&article.impact_score)?,
        js(&article.corroboration_count)?,
        js(&article.cluster_id)?,
        js(&article.sentiment_confidence)?,
        js(&article.read_minutes)?,
        js(&article.source_tier)?,
        js(&serde_json::to_string(&article.keywords)?)?,
        js(&serde_json::to_string(&article.score_reasons)?)?,
        js(&article.bullet_summary)?,
        js(&article.market_relevance)?,
        js(&article.on_topic)?,
        js(&article.relevance_reason)?,
    ];
    statement(
        db,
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
            ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?,
            ?, ?, ?, ?
        )
        ON CONFLICT(article_id) DO UPDATE SET
            title = excluded.title,
            url = excluded.url,
            source_name = excluded.source_name,
            region = excluded.region,
            topic = excluded.topic,
            summary_raw = excluded.summary_raw,
            executive_summary = excluded.executive_summary,
            sentiment = excluded.sentiment,
            sentiment_score = excluded.sentiment_score,
            entities_json = excluded.entities_json,
            relevance_score = excluded.relevance_score,
            published_at = excluded.published_at,
            published_epoch = excluded.published_epoch,
            published_day_sp = excluded.published_day_sp,
            theme = excluded.theme,
            pulse_score = excluded.pulse_score,
            impact_score = excluded.impact_score,
            corroboration_count = excluded.corroboration_count,
            cluster_id = excluded.cluster_id,
            sentiment_confidence = excluded.sentiment_confidence,
            read_minutes = excluded.read_minutes,
            source_tier = excluded.source_tier,
            keywords_json = excluded.keywords_json,
            score_reasons_json = excluded.score_reasons_json,
            bullet_summary = excluded.bullet_summary,
            market_relevance = excluded.market_relevance,
            on_topic = excluded.on_topic,
            relevance_reason = excluded.relevance_reason
        "#,
        &values,
    )
}

fn prepare_cluster_statement(
    db: &D1Database,
    cluster: &StoryCluster,
) -> Result<D1PreparedStatement> {
    let values = vec![
        js(&cluster.cluster_id)?,
        js(&cluster.lead_article_id)?,
        js(&cluster.theme)?,
        js(&cluster.source_count)?,
        js(&serde_json::to_string(&cluster.entity_symbols)?)?,
        js(&cluster.avg_sentiment.as_str())?,
        js(&format_utc(cluster.updated_at))?,
    ];
    statement(
        db,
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
        &values,
    )
}

fn prepare_ingestion_run_statement(
    db: &D1Database,
    run: &SyncIngestionRun,
) -> Result<D1PreparedStatement> {
    let detail: String = run.detail.chars().take(1000).collect();
    let values = vec![
        js(&format_utc(run.started_at))?,
        js(&format_utc(run.finished_at))?,
        js(&run.fetched)?,
        js(&run.inserted)?,
        js(&run.status)?,
        js(&detail)?,
        js(&run.items_in_window)?,
        js(&run.items_dropped_age)?,
        js(&run.items_dropped_relevance)?,
    ];
    statement(
        db,
        r#"
        INSERT INTO ingestion_runs (
            started_at, finished_at, fetched, inserted, status, detail,
            items_in_window, items_dropped_age, items_dropped_relevance
        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
        "#,
        &values,
    )
}

fn prepare_market_snapshot_statement(
    db: &D1Database,
    snapshot: &SyncMarketSnapshot,
) -> Result<D1PreparedStatement> {
    let values = vec![
        js(&format_utc(snapshot.captured_at))?,
        js(&serde_json::to_string(&snapshot.payload)?)?,
    ];
    statement(
        db,
        "INSERT INTO market_snapshots (captured_at, payload_json) VALUES (?, ?)",
        &values,
    )
}

/// Apply one CLI sync payload using a single batched D1 call for articles,
/// clusters, the ingestion run record and the latest market snapshot.
pub async fn apply_sync(db: &D1Database, payload: &SyncPayload) -> Result<SyncResponse> {
    let mut statements = Vec::with_capacity(
        payload.articles.len()
            + payload.story_clusters.len()
            + payload.market_snapshot.iter().count()
            + 1,
    );
    let article_count = payload.articles.len();
    for article in &payload.articles {
        statements.push(prepare_article_statement(db, article)?);
    }
    let cluster_count = payload.story_clusters.len();
    for cluster in &payload.story_clusters {
        statements.push(prepare_cluster_statement(db, cluster)?);
    }
    if let Some(snapshot) = &payload.market_snapshot {
        statements.push(prepare_market_snapshot_statement(db, snapshot)?);
    }
    statements.push(prepare_ingestion_run_statement(db, &payload.ingestion_run)?);

    let results = db.batch(statements).await?;
    for result in &results {
        ensure_success(result)?;
    }
    let articles_upserted = results.iter().take(article_count).map(rows_changed).sum();
    let clusters_upserted = results
        .iter()
        .skip(article_count)
        .take(cluster_count)
        .map(rows_changed)
        .sum();

    let mut editorials_upserted = 0_u64;
    for draft in &payload.editorial_posts {
        save_editorial_post(db, draft, payload.generated_at).await?;
        editorials_upserted += 1;
    }

    Ok(SyncResponse {
        ok: true,
        articles_upserted,
        clusters_upserted,
        editorials_upserted,
    })
}

// ---------------------------------------------------------------------------
// Ingestion runs
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct LatestIngestionRow {
    finished_at: Option<String>,
}

pub async fn latest_ingestion_at(db: &D1Database) -> Result<Option<DateTime<Utc>>> {
    let row = statement(
        db,
        "SELECT finished_at FROM ingestion_runs ORDER BY id DESC LIMIT 1",
        &[],
    )?
    .first::<LatestIngestionRow>(None)
    .await?;
    row.and_then(|row| row.finished_at)
        .map(|value| parse_utc(&value))
        .transpose()
}

// ---------------------------------------------------------------------------
// Editorial persistence
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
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
    fn into_domain(self) -> Result<EditorialPost> {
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

#[derive(Deserialize)]
struct ExistingEditorialRow {
    id: i64,
    headline: String,
    body_markdown: String,
    provider: Option<String>,
    version: Option<i64>,
}

pub async fn save_editorial_post(
    db: &D1Database,
    draft: &EditorialPostDraft,
    now_utc: DateTime<Utc>,
) -> Result<EditorialPost> {
    let quality_json = serde_json::to_string(&draft.quality)?;
    let market_snapshot_json = serde_json::to_string(&draft.market_snapshot)?;
    let now = format_utc(now_utc);

    let existing = statement(
        db,
        "SELECT id, headline, body_markdown, provider, version FROM editorial_posts \
         WHERE edition_type = ? AND edition_date = ? ORDER BY id DESC LIMIT 1",
        &[js(&draft.edition_type)?, js(&draft.edition_date)?],
    )?
    .first::<ExistingEditorialRow>(None)
    .await?;

    let post_id = if let Some(existing) = existing {
        let version_values = vec![
            js(&existing.id)?,
            js(&existing.headline)?,
            js(&existing.body_markdown)?,
            js(&existing.provider.unwrap_or_else(|| "offline".to_owned()))?,
            js(&now)?,
        ];
        let version = statement(
            db,
            "INSERT INTO editorial_post_versions (post_id, headline, body_markdown, provider, created_at) \
             VALUES (?, ?, ?, ?, ?)",
            &version_values,
        )?
        .run()
        .await?;
        ensure_success(&version)?;

        let next_version = existing.version.unwrap_or(1) + 1;
        let update_values = vec![
            js(&draft.headline)?,
            js(&draft.body_markdown)?,
            js(&now)?,
            js(&draft.provider)?,
            js(&quality_json)?,
            js(&market_snapshot_json)?,
            js(&next_version)?,
            js(&existing.id)?,
        ];
        let update = statement(
            db,
            "UPDATE editorial_posts SET headline = ?, body_markdown = ?, updated_at = ?, \
             provider = ?, quality_json = ?, market_snapshot_json = ?, version = ? WHERE id = ?",
            &update_values,
        )?
        .run()
        .await?;
        ensure_success(&update)?;
        existing.id
    } else {
        let insert_values = vec![
            js(&draft.edition_type)?,
            js(&draft.edition_date)?,
            js(&draft.headline)?,
            js(&draft.body_markdown)?,
            js(&now)?,
            js(&draft.provider)?,
            js(&quality_json)?,
            js(&market_snapshot_json)?,
        ];
        let result = statement(
            db,
            "INSERT INTO editorial_posts (edition_type, edition_date, headline, body_markdown, \
             updated_at, provider, quality_json, market_snapshot_json, version) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, 1)",
            &insert_values,
        )?
        .run()
        .await?;
        ensure_success(&result)?;
        result
            .meta()?
            .and_then(|meta| meta.last_row_id)
            .ok_or_else(|| {
                worker::Error::from("editorial post insert returned no row id".to_owned())
            })?
    };

    let row = statement(
        db,
        &format!("SELECT {EDITORIAL_COLUMNS} FROM editorial_posts WHERE id = ?"),
        &[js(&post_id)?],
    )?
    .first::<EditorialPostRow>(None)
    .await?
    .ok_or_else(|| worker::Error::from("editorial post missing after save".to_owned()))?;
    row.into_domain()
}

pub async fn get_latest_editorial_post(
    db: &D1Database,
    edition_type: &str,
) -> Result<Option<EditorialPost>> {
    let row = statement(
        db,
        &format!(
            "SELECT {EDITORIAL_COLUMNS} FROM editorial_posts \
             WHERE edition_type = ? ORDER BY id DESC LIMIT 1"
        ),
        &[js(&edition_type)?],
    )?
    .first::<EditorialPostRow>(None)
    .await?;
    row.map(EditorialPostRow::into_domain).transpose()
}

pub async fn list_editorial_posts(db: &D1Database, limit: u32) -> Result<Vec<EditorialPost>> {
    let result = statement(
        db,
        &format!("SELECT {EDITORIAL_COLUMNS} FROM editorial_posts ORDER BY id DESC LIMIT ?"),
        &[js(&i64::from(limit))?],
    )?
    .all()
    .await?;
    ensure_success(&result)?;
    let rows = result.results::<EditorialPostRow>()?;
    rows.into_iter()
        .map(EditorialPostRow::into_domain)
        .collect()
}

#[derive(Deserialize)]
struct EditorialVersionRow {
    id: i64,
    post_id: i64,
    headline: String,
    body_markdown: String,
    provider: String,
    created_at: String,
}

pub async fn list_editorial_versions(
    db: &D1Database,
    post_id: i64,
    limit: u32,
) -> Result<Vec<EditorialPostVersion>> {
    let result = statement(
        db,
        r#"
        SELECT id, post_id, headline, body_markdown, provider, created_at
        FROM editorial_post_versions
        WHERE post_id = ?
        ORDER BY id DESC
        LIMIT ?
        "#,
        &[js(&post_id)?, js(&i64::from(limit))?],
    )?
    .all()
    .await?;
    ensure_success(&result)?;
    let rows = result.results::<EditorialVersionRow>()?;
    let mut versions = Vec::with_capacity(rows.len());
    for row in rows {
        versions.push(EditorialPostVersion {
            id: row.id,
            post_id: row.post_id,
            headline: row.headline,
            body_markdown: row.body_markdown,
            provider: row.provider,
            created_at: parse_utc(&row.created_at)?,
        });
    }
    Ok(versions)
}

#[derive(Deserialize)]
struct FeedbackRow {
    feedback_note: String,
}

pub async fn list_editorial_feedback(db: &D1Database, limit: u32) -> Result<Vec<String>> {
    let result = statement(
        db,
        "SELECT feedback_note FROM editorial_feedback ORDER BY id DESC LIMIT ?",
        &[js(&i64::from(limit))?],
    )?
    .all()
    .await?;
    ensure_success(&result)?;
    Ok(result
        .results::<FeedbackRow>()?
        .into_iter()
        .map(|row| row.feedback_note)
        .collect())
}

#[derive(Deserialize)]
struct StyleRuleRow {
    id: i64,
    rule: String,
    edition_type: String,
    source: String,
    active: i64,
    created_at: String,
}

impl StyleRuleRow {
    fn into_domain(self) -> Result<EditorialStyleRule> {
        Ok(EditorialStyleRule {
            id: self.id,
            rule: self.rule,
            edition_type: self.edition_type,
            source: self.source,
            active: self.active != 0,
            created_at: parse_utc(&self.created_at)?,
        })
    }
}

pub async fn add_editorial_feedback(
    db: &D1Database,
    feedback_note: &str,
    edition_type: &str,
    now_utc: DateTime<Utc>,
) -> Result<EditorialFeedback> {
    let note = feedback_note.trim();
    let values = vec![js(&edition_type)?, js(&note)?, js(&format_utc(now_utc))?];
    let result = statement(
        db,
        "INSERT INTO editorial_feedback (edition_type, feedback_note, created_at) VALUES (?, ?, ?)",
        &values,
    )?
    .run()
    .await?;
    ensure_success(&result)?;
    let id = result
        .meta()?
        .and_then(|meta| meta.last_row_id)
        .ok_or_else(|| worker::Error::from("feedback insert returned no row id".to_owned()))?;
    Ok(EditorialFeedback {
        id,
        edition_type: edition_type.to_owned(),
        feedback_note: note.to_owned(),
        created_at: now_utc,
    })
}

pub async fn add_style_rule(
    db: &D1Database,
    rule: &str,
    edition_type: &str,
    source: &str,
    now_utc: DateTime<Utc>,
) -> Result<EditorialStyleRule> {
    let rule = rule.trim();
    let values = vec![
        js(&rule)?,
        js(&edition_type)?,
        js(&source)?,
        js(&format_utc(now_utc))?,
    ];
    let result = statement(
        db,
        "INSERT INTO editorial_style_rules (rule, edition_type, source, active, created_at) \
         VALUES (?, ?, ?, 1, ?)",
        &values,
    )?
    .run()
    .await?;
    ensure_success(&result)?;
    let id = result
        .meta()?
        .and_then(|meta| meta.last_row_id)
        .ok_or_else(|| worker::Error::from("style rule insert returned no row id".to_owned()))?;
    Ok(EditorialStyleRule {
        id,
        rule: rule.to_owned(),
        edition_type: edition_type.to_owned(),
        source: source.to_owned(),
        active: true,
        created_at: now_utc,
    })
}

pub async fn list_style_rules(
    db: &D1Database,
    edition_type: Option<&str>,
    limit: u32,
) -> Result<Vec<EditorialStyleRule>> {
    let mut query = String::from(
        "SELECT id, rule, edition_type, source, CAST(active AS INTEGER) AS active, created_at \
         FROM editorial_style_rules WHERE active = 1",
    );
    let mut params = Vec::new();
    if let Some(edition_type) = active_filter(edition_type) {
        query.push_str(" AND (edition_type = ? OR edition_type = 'ALL')");
        params.push(js(&edition_type)?);
    }
    query.push_str(" ORDER BY id DESC LIMIT ?");
    params.push(js(&i64::from(limit))?);
    let result = statement(db, &query, &params)?.all().await?;
    ensure_success(&result)?;
    result
        .results::<StyleRuleRow>()?
        .into_iter()
        .map(StyleRuleRow::into_domain)
        .collect()
}

pub async fn deactivate_style_rule(db: &D1Database, rule_id: i64) -> Result<bool> {
    let result = statement(
        db,
        "UPDATE editorial_style_rules SET active = 0 WHERE id = ?",
        &[js(&rule_id)?],
    )?
    .run()
    .await?;
    ensure_success(&result)?;
    Ok(rows_changed(&result) > 0)
}

// ---------------------------------------------------------------------------
// Market snapshots
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct MarketSnapshotRow {
    captured_at: String,
    payload_json: String,
}

#[derive(Deserialize)]
struct CachedMarketPayload {
    #[serde(default)]
    quotes: Vec<Quote>,
}

pub async fn latest_market_snapshot(
    db: &D1Database,
) -> Result<Option<(DateTime<Utc>, Vec<Quote>)>> {
    let row = statement(
        db,
        "SELECT captured_at, payload_json FROM market_snapshots ORDER BY id DESC LIMIT 1",
        &[],
    )?
    .first::<MarketSnapshotRow>(None)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let captured_at = parse_utc(&row.captured_at)?;
    let payload: CachedMarketPayload = decode_json(&row.payload_json, "payload_json")?;
    Ok(Some((captured_at, payload.quotes)))
}
