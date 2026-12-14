use super::{DbError, timestamp::parse_utc};
use crate::domain::time::published_day_sp;
use sqlx::{Row, Sqlite, Transaction};
use std::collections::HashSet;

const CREATE_TABLES: &[&str] = &[
    r#"
    CREATE TABLE IF NOT EXISTS articles (
        article_id VARCHAR(32) NOT NULL PRIMARY KEY,
        title VARCHAR(500) NOT NULL,
        url VARCHAR(1000) NOT NULL,
        source_name VARCHAR(120) NOT NULL,
        region VARCHAR(16) NOT NULL,
        topic VARCHAR(48) NOT NULL,
        summary_raw TEXT NOT NULL,
        executive_summary TEXT NOT NULL,
        sentiment VARCHAR(16) NOT NULL,
        sentiment_score FLOAT NOT NULL,
        entities_json TEXT NOT NULL,
        relevance_score FLOAT NOT NULL,
        published_at VARCHAR(32) NOT NULL,
        theme VARCHAR(32) NOT NULL,
        pulse_score FLOAT NOT NULL,
        impact_score FLOAT NOT NULL,
        corroboration_count INTEGER NOT NULL,
        cluster_id VARCHAR(32) NOT NULL,
        sentiment_confidence FLOAT NOT NULL,
        read_minutes INTEGER NOT NULL,
        source_tier VARCHAR(16) NOT NULL,
        keywords_json TEXT NOT NULL,
        score_reasons_json TEXT NOT NULL,
        bullet_summary TEXT NOT NULL,
        market_relevance FLOAT NOT NULL,
        on_topic BOOLEAN NOT NULL,
        relevance_reason VARCHAR(120) NOT NULL,
        published_epoch INTEGER,
        published_day_sp TEXT
    )
    "#,
    r#"
    CREATE TABLE IF NOT EXISTS editorial_posts (
        id INTEGER NOT NULL PRIMARY KEY,
        edition_type VARCHAR(32) NOT NULL,
        edition_date VARCHAR(16) NOT NULL,
        headline VARCHAR(300) NOT NULL,
        body_markdown TEXT NOT NULL,
        updated_at VARCHAR(32) NOT NULL,
        provider VARCHAR(32) NOT NULL,
        quality_json TEXT NOT NULL,
        market_snapshot_json TEXT NOT NULL,
        version INTEGER NOT NULL
    )
    "#,
    r#"
    CREATE TABLE IF NOT EXISTS editorial_post_versions (
        id INTEGER NOT NULL PRIMARY KEY,
        post_id INTEGER NOT NULL,
        headline VARCHAR(300) NOT NULL,
        body_markdown TEXT NOT NULL,
        provider VARCHAR(32) NOT NULL,
        created_at VARCHAR(32) NOT NULL
    )
    "#,
    r#"
    CREATE TABLE IF NOT EXISTS editorial_feedback (
        id INTEGER NOT NULL PRIMARY KEY,
        edition_type VARCHAR(32) NOT NULL,
        feedback_note TEXT NOT NULL,
        created_at VARCHAR(32) NOT NULL
    )
    "#,
    r#"
    CREATE TABLE IF NOT EXISTS editorial_style_rules (
        id INTEGER NOT NULL PRIMARY KEY,
        rule TEXT NOT NULL,
        edition_type VARCHAR(32) NOT NULL,
        source VARCHAR(16) NOT NULL,
        active BOOLEAN NOT NULL,
        created_at VARCHAR(32) NOT NULL
    )
    "#,
    r#"
    CREATE TABLE IF NOT EXISTS ingestion_runs (
        id INTEGER NOT NULL PRIMARY KEY,
        started_at VARCHAR(32) NOT NULL,
        finished_at VARCHAR(32),
        fetched INTEGER NOT NULL,
        inserted INTEGER NOT NULL,
        status VARCHAR(16) NOT NULL,
        detail TEXT NOT NULL,
        items_in_window INTEGER NOT NULL DEFAULT 0,
        items_dropped_age INTEGER NOT NULL DEFAULT 0,
        items_dropped_relevance INTEGER NOT NULL DEFAULT 0
    )
    "#,
    r#"
    CREATE TABLE IF NOT EXISTS market_snapshots (
        id INTEGER NOT NULL PRIMARY KEY,
        captured_at VARCHAR(32) NOT NULL,
        payload_json TEXT NOT NULL
    )
    "#,
    r#"
    CREATE TABLE IF NOT EXISTS story_clusters (
        cluster_id VARCHAR(32) NOT NULL PRIMARY KEY,
        lead_article_id VARCHAR(32) NOT NULL,
        theme VARCHAR(32) NOT NULL DEFAULT 'equities',
        source_count INTEGER NOT NULL DEFAULT 1,
        entity_symbols TEXT NOT NULL DEFAULT '[]',
        avg_sentiment VARCHAR(16) NOT NULL DEFAULT 'Neutral',
        updated_at VARCHAR(32) NOT NULL
    )
    "#,
];

const ARTICLE_ADDITIVE_COLUMNS: &[(&str, &str)] = &[
    ("theme", "VARCHAR(32) DEFAULT 'equities'"),
    ("pulse_score", "FLOAT DEFAULT 0.0"),
    ("impact_score", "FLOAT DEFAULT 0.0"),
    ("corroboration_count", "INTEGER DEFAULT 1"),
    ("cluster_id", "VARCHAR(32) DEFAULT ''"),
    ("sentiment_confidence", "FLOAT DEFAULT 0.0"),
    ("read_minutes", "INTEGER DEFAULT 1"),
    ("source_tier", "VARCHAR(16) DEFAULT 'Tier 3'"),
    ("keywords_json", "TEXT DEFAULT '[]'"),
    ("score_reasons_json", "TEXT DEFAULT '[]'"),
    ("bullet_summary", "TEXT DEFAULT ''"),
    ("market_relevance", "FLOAT DEFAULT 0.0"),
    ("on_topic", "BOOLEAN DEFAULT 1"),
    ("relevance_reason", "VARCHAR(120) DEFAULT ''"),
    ("published_epoch", "INTEGER"),
    ("published_day_sp", "TEXT"),
];

const EDITORIAL_ADDITIVE_COLUMNS: &[(&str, &str)] = &[
    ("provider", "VARCHAR(32) DEFAULT 'offline'"),
    ("quality_json", "TEXT DEFAULT '[]'"),
    ("market_snapshot_json", "TEXT DEFAULT '{}'"),
    ("version", "INTEGER DEFAULT 1"),
];

const INGESTION_ADDITIVE_COLUMNS: &[(&str, &str)] = &[
    ("items_in_window", "INTEGER NOT NULL DEFAULT 0"),
    ("items_dropped_age", "INTEGER NOT NULL DEFAULT 0"),
    ("items_dropped_relevance", "INTEGER NOT NULL DEFAULT 0"),
];

const CREATE_INDEXES: &[&str] = &[
    "CREATE INDEX IF NOT EXISTS ix_articles_region ON articles (region)",
    "CREATE INDEX IF NOT EXISTS ix_articles_topic ON articles (topic)",
    "CREATE INDEX IF NOT EXISTS ix_articles_relevance_score ON articles (relevance_score)",
    "CREATE INDEX IF NOT EXISTS ix_articles_published_at ON articles (published_at)",
    "CREATE INDEX IF NOT EXISTS ix_articles_theme ON articles (theme)",
    "CREATE INDEX IF NOT EXISTS ix_articles_pulse_score ON articles (pulse_score)",
    "CREATE INDEX IF NOT EXISTS ix_articles_impact_score ON articles (impact_score)",
    "CREATE INDEX IF NOT EXISTS ix_articles_cluster_id ON articles (cluster_id)",
    "CREATE INDEX IF NOT EXISTS ix_articles_on_topic ON articles (on_topic)",
    "CREATE INDEX IF NOT EXISTS ix_articles_on_topic_day_pulse ON articles (on_topic, published_day_sp, pulse_score DESC)",
    "CREATE INDEX IF NOT EXISTS ix_articles_on_topic_region_theme_pulse ON articles (on_topic, region, theme, pulse_score DESC)",
    "CREATE INDEX IF NOT EXISTS ix_articles_on_topic_epoch_pulse ON articles (on_topic, published_epoch DESC, pulse_score DESC)",
    "CREATE INDEX IF NOT EXISTS ix_editorial_posts_edition_type ON editorial_posts (edition_type)",
    "CREATE INDEX IF NOT EXISTS ix_editorial_posts_edition_date ON editorial_posts (edition_date)",
    "CREATE INDEX IF NOT EXISTS ix_editorial_post_versions_post_id ON editorial_post_versions (post_id)",
    "CREATE INDEX IF NOT EXISTS ix_editorial_style_rules_edition_type ON editorial_style_rules (edition_type)",
    "CREATE INDEX IF NOT EXISTS ix_editorial_style_rules_active ON editorial_style_rules (active)",
    "CREATE INDEX IF NOT EXISTS ix_market_snapshots_captured_at ON market_snapshots (captured_at)",
    "CREATE INDEX IF NOT EXISTS ix_story_clusters_theme ON story_clusters (theme)",
    "CREATE INDEX IF NOT EXISTS ix_story_clusters_source_count ON story_clusters (source_count DESC)",
];

/// Create the current schema and additively upgrade any Python-created database.
///
/// Every table/column/index statement is idempotent. Existing day projections
/// are never rewritten: only missing UTC epochs or São Paulo dates are filled.
pub async fn migrate(pool: &sqlx::SqlitePool) -> Result<(), DbError> {
    let mut transaction = pool.begin().await?;

    for ddl in CREATE_TABLES {
        sqlx::query(ddl).execute(&mut *transaction).await?;
    }

    ensure_columns(&mut transaction, "articles", ARTICLE_ADDITIVE_COLUMNS).await?;
    ensure_columns(
        &mut transaction,
        "editorial_posts",
        EDITORIAL_ADDITIVE_COLUMNS,
    )
    .await?;
    ensure_columns(
        &mut transaction,
        "ingestion_runs",
        INGESTION_ADDITIVE_COLUMNS,
    )
    .await?;

    let backfilled = backfill_article_timestamps(&mut transaction).await?;

    for ddl in CREATE_INDEXES {
        sqlx::query(ddl).execute(&mut *transaction).await?;
    }

    transaction.commit().await?;
    tracing::info!(backfilled, "SQLite compatibility schema ready");
    Ok(())
}

async fn ensure_columns(
    transaction: &mut Transaction<'_, Sqlite>,
    table: &'static str,
    columns: &[(&'static str, &'static str)],
) -> Result<(), DbError> {
    // All identifiers come from the static migration declarations above.
    let pragma = format!("PRAGMA table_info({table})");
    let rows = sqlx::query(&pragma).fetch_all(&mut **transaction).await?;
    let existing: HashSet<String> = rows
        .iter()
        .map(|row| row.try_get::<String, _>("name"))
        .collect::<Result<_, _>>()?;

    for (name, ddl) in columns {
        if existing.contains(*name) {
            continue;
        }
        let statement = format!("ALTER TABLE {table} ADD COLUMN {name} {ddl}");
        sqlx::query(&statement).execute(&mut **transaction).await?;
    }
    Ok(())
}

#[derive(sqlx::FromRow)]
struct BackfillRow {
    article_id: String,
    published_at: String,
    published_epoch: Option<i64>,
    published_day_sp: Option<String>,
}

async fn backfill_article_timestamps(
    transaction: &mut Transaction<'_, Sqlite>,
) -> Result<u64, DbError> {
    let rows = sqlx::query_as::<_, BackfillRow>(
        r#"
        SELECT article_id, published_at, published_epoch, published_day_sp
        FROM articles
        WHERE published_epoch IS NULL
           OR published_day_sp IS NULL
           OR published_day_sp = ''
        "#,
    )
    .fetch_all(&mut **transaction)
    .await?;

    let mut updated = 0_u64;
    for row in rows {
        let published_at = parse_utc(&row.published_at)?;
        let epoch = row
            .published_epoch
            .unwrap_or_else(|| published_at.timestamp());
        let day = row
            .published_day_sp
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| published_day_sp(published_at));

        let result = sqlx::query(
            r#"
            UPDATE articles
            SET published_epoch = ?, published_day_sp = ?
            WHERE article_id = ?
            "#,
        )
        .bind(epoch)
        .bind(day)
        .bind(row.article_id)
        .execute(&mut **transaction)
        .await?;
        updated += result.rows_affected();
    }
    Ok(updated)
}
