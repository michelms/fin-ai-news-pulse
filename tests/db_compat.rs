use chrono::{DateTime, Utc};
use fin_ai_news_pulse::{
    db::{
        init_pool, migrate,
        repo::{
            FeedFilters, FeedOrder, add_editorial_feedback, add_style_rule, count_articles,
            deactivate_style_rule, finish_ingestion_run, get_latest_editorial_post,
            last_ingestion_run, latest_ingestion_at, latest_market_snapshot,
            list_editorial_feedback, list_editorial_posts, list_editorial_versions,
            list_style_rules, query_feed, query_story_clusters, save_editorial_post,
            save_market_snapshot, start_ingestion_run, upsert_articles, upsert_story_clusters,
        },
    },
    domain::{
        models::{
            EditorialPostDraft, EnrichedArticle, IngestionRunCompletion, RegionCode,
            SentimentLabel, StoryCluster, TopicCode,
        },
        time::DayBucket,
    },
};
use sqlx::{Row, SqlitePool};

fn utc(value: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(value)
        .expect("valid test timestamp")
        .with_timezone(&Utc)
}

async fn memory_db() -> SqlitePool {
    init_pool("sqlite::memory:")
        .await
        .expect("in-memory database must initialize")
}

fn article(id: &str, title: &str, published_at: DateTime<Utc>) -> EnrichedArticle {
    EnrichedArticle {
        article_id: id.to_owned(),
        title: title.to_owned(),
        url: format!("https://example.com/{id}"),
        source_name: "Example".to_owned(),
        region: RegionCode::Br,
        topic: TopicCode::EconomicsAndFinance,
        summary_raw: format!("Summary for {title}"),
        executive_summary: format!("Executive summary for {title}"),
        sentiment: SentimentLabel::Bullish,
        sentiment_score: 0.4,
        entities: vec!["PETR4".to_owned()],
        published_at,
        theme: "equities".to_owned(),
        pulse_score: 80.0,
        impact_score: 70.0,
        corroboration_count: 2,
        cluster_id: "cluster-1".to_owned(),
        sentiment_confidence: 0.8,
        read_minutes: 2,
        source_tier: "Tier 1".to_owned(),
        keywords: vec!["copom".to_owned()],
        score_reasons: vec!["multiple sources".to_owned()],
        bullet_summary: "Bullet".to_owned(),
        market_relevance: 0.9,
        on_topic: true,
        relevance_reason: "market terms".to_owned(),
        ..EnrichedArticle::default()
    }
}

#[tokio::test]
async fn fresh_schema_and_repeated_migrations_are_idempotent() {
    let pool = memory_db().await;
    migrate(&pool).await.expect("second migration must succeed");
    migrate(&pool).await.expect("third migration must succeed");

    let tables: Vec<String> = sqlx::query_as::<_, (String,)>(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
    )
    .fetch_all(&pool)
    .await
    .expect("table list")
    .into_iter()
    .map(|row| row.0)
    .collect();
    for expected in [
        "articles",
        "editorial_posts",
        "editorial_post_versions",
        "editorial_feedback",
        "editorial_style_rules",
        "ingestion_runs",
        "market_snapshots",
        "story_clusters",
    ] {
        assert!(tables.iter().any(|table| table == expected), "{expected}");
    }

    let indexes: Vec<String> = sqlx::query_as::<_, (String,)>(
        "SELECT name FROM sqlite_master WHERE type = 'index' AND name LIKE 'ix_%'",
    )
    .fetch_all(&pool)
    .await
    .expect("index list")
    .into_iter()
    .map(|row| row.0)
    .collect();
    for expected in [
        "ix_articles_on_topic_day_pulse",
        "ix_articles_on_topic_region_theme_pulse",
        "ix_articles_on_topic_epoch_pulse",
        "ix_story_clusters_theme",
        "ix_story_clusters_source_count",
    ] {
        assert!(indexes.iter().any(|index| index == expected), "{expected}");
    }

    let busy_timeout: i64 = sqlx::query("PRAGMA busy_timeout")
        .fetch_one(&pool)
        .await
        .expect("busy timeout")
        .get(0);
    let foreign_keys: i64 = sqlx::query("PRAGMA foreign_keys")
        .fetch_one(&pool)
        .await
        .expect("foreign keys")
        .get(0);
    let journal_mode: String = sqlx::query("PRAGMA journal_mode")
        .fetch_one(&pool)
        .await
        .expect("journal mode")
        .get(0);
    assert_eq!(busy_timeout, 5000);
    assert_eq!(foreign_keys, 1);
    assert_eq!(journal_mode, "memory");
}

#[tokio::test]
async fn file_backed_pool_enables_wal() {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("system clock must be after the Unix epoch")
        .as_nanos();
    let directory = std::env::temp_dir().join(format!(
        "fin-ai-news-pulse-db-test-{}-{nonce}",
        std::process::id()
    ));
    std::fs::create_dir_all(&directory).expect("temporary database directory");
    let database_path = directory.join("news_pulse.db");
    let database_url = format!("sqlite://{}", database_path.to_string_lossy());

    let pool = init_pool(&database_url)
        .await
        .expect("file-backed database must initialize");
    let journal_mode: String = sqlx::query("PRAGMA journal_mode")
        .fetch_one(&pool)
        .await
        .expect("journal mode")
        .get(0);
    assert_eq!(journal_mode, "wal");
    assert!(database_path.exists());

    pool.close().await;
    std::fs::remove_dir_all(&directory).expect("remove temporary database directory");
}

#[tokio::test]
async fn legacy_python_articles_are_backfilled_in_rust() {
    let pool = fin_ai_news_pulse::db::create_pool("sqlite::memory:")
        .await
        .expect("raw legacy pool");
    sqlx::query(
        r#"
        CREATE TABLE articles (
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
            published_at VARCHAR(32) NOT NULL
        )
        "#,
    )
    .execute(&pool)
    .await
    .expect("legacy articles schema");
    sqlx::query(
        r#"
        CREATE TABLE ingestion_runs (
            id INTEGER NOT NULL PRIMARY KEY AUTOINCREMENT,
            started_at VARCHAR(32) NOT NULL,
            finished_at VARCHAR(32),
            fetched INTEGER NOT NULL,
            inserted INTEGER NOT NULL,
            status VARCHAR(16) NOT NULL,
            detail TEXT NOT NULL
        )
        "#,
    )
    .execute(&pool)
    .await
    .expect("legacy ingestion schema");
    sqlx::query(
        r#"
        INSERT INTO articles (
            article_id, title, url, source_name, region, topic, summary_raw,
            executive_summary, sentiment, sentiment_score, entities_json,
            relevance_score, published_at
        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
        "#,
    )
    .bind("legacy-1")
    .bind("Legacy Copom story")
    .bind("https://example.com/legacy")
    .bind("InfoMoney")
    .bind("BR")
    .bind("Economy")
    .bind("Raw")
    .bind("Executive")
    .bind("Neutral")
    .bind(0.0)
    .bind("[\"PETR4\"]")
    .bind(1.0)
    .bind("2026-12-14T02:59:00.123456+00:00")
    .execute(&pool)
    .await
    .expect("legacy article");

    migrate(&pool).await.expect("legacy migration");
    migrate(&pool).await.expect("idempotent legacy migration");

    let (epoch, day, on_topic, theme): (i64, String, bool, String) = sqlx::query_as(
        "SELECT published_epoch, published_day_sp, on_topic, theme FROM articles WHERE article_id = 'legacy-1'",
    )
    .fetch_one(&pool)
    .await
    .expect("backfilled values");
    assert_eq!(epoch, utc("2026-12-14T02:59:00.123456Z").timestamp());
    assert_eq!(day, "2026-12-13");
    assert!(on_topic);
    assert_eq!(theme, "equities");

    let feed = query_feed(
        &pool,
        &FeedFilters {
            topic: Some("Economics and Finance"),
            ..FeedFilters::default()
        },
        utc("2026-12-14T12:00:00Z"),
    )
    .await
    .expect("legacy feed query");
    assert_eq!(feed.len(), 1);
    assert_eq!(feed[0].topic, TopicCode::EconomicsAndFinance);
    assert_eq!(feed[0].day_bucket, DayBucket::Yesterday);
    assert_eq!(feed[0].published_at, utc("2026-12-14T02:59:00.123456Z"));

    let health_columns = sqlx::query("PRAGMA table_info(ingestion_runs)")
        .fetch_all(&pool)
        .await
        .expect("health columns")
        .into_iter()
        .map(|row| row.get::<String, _>("name"))
        .collect::<Vec<_>>();
    for expected in [
        "items_in_window",
        "items_dropped_age",
        "items_dropped_relevance",
    ] {
        assert!(health_columns.iter().any(|name| name == expected));
    }
}

#[tokio::test]
async fn utc_round_trip_preserves_sao_paulo_midnight_boundaries() {
    let pool = memory_db().await;
    let before = article(
        "before",
        "Before midnight",
        utc("2026-12-14T02:59:00.123456Z"),
    );
    let after = article(
        "after",
        "After midnight",
        utc("2026-12-14T03:01:00.654321Z"),
    );
    assert_eq!(
        upsert_articles(&pool, &[before.clone(), after.clone()])
            .await
            .expect("insert articles"),
        2
    );

    let mut duplicate = before.clone();
    duplicate.title = "Must not replace existing content".to_owned();
    assert_eq!(
        upsert_articles(&pool, &[duplicate])
            .await
            .expect("duplicate insert"),
        0
    );
    assert_eq!(count_articles(&pool).await.expect("article count"), 2);

    let feed = query_feed(
        &pool,
        &FeedFilters {
            order_by: FeedOrder::Recency,
            limit: 10,
            ..FeedFilters::default()
        },
        utc("2026-12-14T12:00:00Z"),
    )
    .await
    .expect("feed");
    assert_eq!(feed.len(), 2);
    assert_eq!(feed[0].article_id, "after");
    assert_eq!(feed[0].day_bucket, DayBucket::Today);
    assert_eq!(feed[0].published_day_sp, "2026-12-14");
    assert_eq!(feed[0].published_at, after.published_at);
    assert_eq!(feed[1].article_id, "before");
    assert_eq!(feed[1].title, "Before midnight");
    assert_eq!(feed[1].day_bucket, DayBucket::Yesterday);
    assert_eq!(feed[1].published_day_sp, "2026-12-13");
    assert_eq!(feed[1].published_at, before.published_at);

    let stored: Vec<(String, String, i64, String)> = sqlx::query_as(
        "SELECT article_id, published_at, published_epoch, published_day_sp \
         FROM articles ORDER BY article_id",
    )
    .fetch_all(&pool)
    .await
    .expect("stored timestamp projection");
    assert_eq!(
        stored[0],
        (
            "after".to_owned(),
            "2026-12-14T03:01:00.654321+00:00".to_owned(),
            after.published_at.timestamp(),
            "2026-12-14".to_owned(),
        )
    );
    assert_eq!(
        stored[1],
        (
            "before".to_owned(),
            "2026-12-14T02:59:00.123456+00:00".to_owned(),
            before.published_at.timestamp(),
            "2026-12-13".to_owned(),
        )
    );
}

#[tokio::test]
async fn feed_filters_and_story_cluster_persistence_work_together() {
    let pool = memory_db().await;
    let now = utc("2026-12-14T12:00:00Z");
    let first = article("br", "Copom moves PETR4", now);
    let second = EnrichedArticle {
        article_id: "br-second".to_owned(),
        title: "Copom follow-up".to_owned(),
        entities: Vec::new(),
        pulse_score: 65.0,
        ..article("unused", "unused", now)
    };
    let us = EnrichedArticle {
        article_id: "us".to_owned(),
        title: "OpenAI expands infrastructure".to_owned(),
        region: RegionCode::Us,
        topic: TopicCode::Ai,
        theme: "ai_infra".to_owned(),
        sentiment: SentimentLabel::Neutral,
        entities: vec!["NVDA".to_owned()],
        pulse_score: 95.0,
        ..article("unused-us", "unused", now)
    };
    let off_topic = EnrichedArticle {
        article_id: "off".to_owned(),
        title: "Off-topic football".to_owned(),
        sentiment: SentimentLabel::Bearish,
        on_topic: false,
        pulse_score: 10.0,
        ..article("unused-off", "unused", now)
    };
    let old = article("old", "Old PETR4 story", utc("2026-12-10T12:00:00Z"));
    upsert_articles(&pool, &[first, second, us, off_topic, old])
        .await
        .expect("seed feed");

    let filtered = query_feed(
        &pool,
        &FeedFilters {
            region: Some("BR"),
            topic: Some("Economics and Finance"),
            theme: Some("equities"),
            sentiment: Some("Bullish"),
            q: Some("PETR4"),
            min_pulse: Some(50.0),
            window_days: 3,
            order_by: FeedOrder::Pulse,
            off_topic: false,
            limit: 20,
        },
        now,
    )
    .await
    .expect("filtered feed");
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0].article_id, "br");

    let archive_on_topic = query_feed(
        &pool,
        &FeedFilters {
            window_days: 0,
            limit: 20,
            ..FeedFilters::default()
        },
        now,
    )
    .await
    .expect("on-topic archive");
    assert_eq!(archive_on_topic.len(), 4);

    let full_archive = query_feed(
        &pool,
        &FeedFilters {
            window_days: 0,
            off_topic: true,
            limit: 20,
            ..FeedFilters::default()
        },
        now,
    )
    .await
    .expect("full archive");
    assert_eq!(full_archive.len(), 5);

    let limited = query_feed(
        &pool,
        &FeedFilters {
            limit: 1,
            ..FeedFilters::default()
        },
        now,
    )
    .await
    .expect("limited feed");
    assert_eq!(limited.len(), 1);
    assert_eq!(limited[0].article_id, "us");

    let cluster = StoryCluster {
        cluster_id: "cluster-1".to_owned(),
        lead_article_id: "br".to_owned(),
        theme: "equities".to_owned(),
        source_count: 2,
        entity_symbols: vec!["PETR4".to_owned(), "VALE3".to_owned()],
        avg_sentiment: SentimentLabel::Bullish,
        updated_at: now,
    };
    let ai_cluster = StoryCluster {
        cluster_id: "cluster-ai".to_owned(),
        lead_article_id: "us".to_owned(),
        theme: "ai_infra".to_owned(),
        source_count: 1,
        entity_symbols: vec!["NVDA".to_owned()],
        avg_sentiment: SentimentLabel::Neutral,
        updated_at: now,
    };
    upsert_story_clusters(&pool, &[cluster.clone(), ai_cluster])
        .await
        .expect("insert clusters");

    let updated = StoryCluster {
        source_count: 3,
        entity_symbols: vec!["PETR4".to_owned()],
        avg_sentiment: SentimentLabel::Bearish,
        ..cluster
    };
    upsert_story_clusters(&pool, &[updated])
        .await
        .expect("update cluster");

    let clusters = query_story_clusters(&pool, Some("equities"), Some(2), 10)
        .await
        .expect("query clusters");
    assert_eq!(clusters.len(), 1);
    assert_eq!(clusters[0].cluster_id, "cluster-1");
    assert_eq!(clusters[0].source_count, 3);
    assert_eq!(clusters[0].entity_symbols, vec!["PETR4"]);
    assert_eq!(clusters[0].avg_sentiment, SentimentLabel::Bearish);
    assert_eq!(clusters[0].updated_at, now);
}

#[tokio::test]
async fn editorial_rules_ingestion_health_and_market_records_round_trip() {
    let pool = memory_db().await;
    let first_at = utc("2026-12-14T12:00:00Z");
    let second_at = utc("2026-12-14T13:00:00Z");
    let draft = EditorialPostDraft {
        edition_date: "2026-12-14".to_owned(),
        headline: "Morning headline".to_owned(),
        body_markdown: "First body".to_owned(),
        quality: vec!["check figures".to_owned()],
        market_snapshot: serde_json::json!({"IBOV": 128000}),
        ..EditorialPostDraft::default()
    };
    let first = save_editorial_post(&pool, &draft, first_at)
        .await
        .expect("create editorial");
    assert_eq!(first.version, 1);
    assert_eq!(first.updated_at, first_at);

    let revised = EditorialPostDraft {
        headline: "Author headline".to_owned(),
        body_markdown: "Revised body".to_owned(),
        provider: "author".to_owned(),
        ..draft
    };
    let second = save_editorial_post(&pool, &revised, second_at)
        .await
        .expect("revise editorial");
    assert_eq!(second.id, first.id);
    assert_eq!(second.version, 2);
    assert_eq!(second.provider, "author");
    assert_eq!(second.updated_at, second_at);

    let versions = list_editorial_versions(&pool, first.id, 20)
        .await
        .expect("versions");
    assert_eq!(versions.len(), 1);
    assert_eq!(versions[0].body_markdown, "First body");
    assert_eq!(versions[0].provider, "offline");
    assert_eq!(
        get_latest_editorial_post(&pool, "Morning Call")
            .await
            .expect("latest editorial")
            .expect("saved editorial")
            .headline,
        "Author headline"
    );
    assert_eq!(
        list_editorial_posts(&pool, 10)
            .await
            .expect("editorial list")
            .len(),
        1
    );

    let feedback = add_editorial_feedback(&pool, "  Be concise.  ", "ALL", first_at)
        .await
        .expect("feedback");
    assert_eq!(feedback.feedback_note, "Be concise.");
    assert_eq!(
        list_editorial_feedback(&pool, 10)
            .await
            .expect("feedback list")
            .len(),
        1
    );

    let global_rule = add_style_rule(&pool, "Avoid jargon", "ALL", "learned", first_at)
        .await
        .expect("global rule");
    add_style_rule(
        &pool,
        "Lead with Brazil",
        "Morning Call",
        "learned",
        first_at,
    )
    .await
    .expect("morning rule");
    assert_eq!(
        list_style_rules(&pool, Some("Morning Call"), 20)
            .await
            .expect("morning rules")
            .len(),
        2
    );
    assert_eq!(
        list_style_rules(&pool, Some("Closing Bell"), 20)
            .await
            .expect("closing rules")
            .len(),
        1
    );
    assert!(
        deactivate_style_rule(&pool, global_rule.id)
            .await
            .expect("deactivate rule")
    );
    assert_eq!(
        list_style_rules(&pool, Some("Morning Call"), 20)
            .await
            .expect("active rules")
            .len(),
        1
    );

    let run = start_ingestion_run(&pool, first_at)
        .await
        .expect("start run");
    assert_eq!(run.status, "running");
    let completion = IngestionRunCompletion {
        finished_at: second_at,
        fetched: 20,
        inserted: 8,
        status: "ok".to_owned(),
        detail: "x".repeat(1001),
        items_in_window: 12,
        items_dropped_age: 5,
        items_dropped_relevance: 3,
    };
    let finished = finish_ingestion_run(&pool, run.id, &completion)
        .await
        .expect("finish run")
        .expect("existing run");
    assert_eq!(finished.items_in_window, 12);
    assert_eq!(finished.items_dropped_age, 5);
    assert_eq!(finished.items_dropped_relevance, 3);
    assert_eq!(finished.detail.chars().count(), 1000);
    assert_eq!(
        last_ingestion_run(&pool)
            .await
            .expect("last run")
            .expect("finished run")
            .inserted,
        8
    );
    assert_eq!(
        latest_ingestion_at(&pool).await.expect("ingestion time"),
        Some(second_at)
    );

    save_market_snapshot(&pool, &serde_json::json!({"mood": "risk-on"}), second_at)
        .await
        .expect("market snapshot");
    let snapshot = latest_market_snapshot(&pool)
        .await
        .expect("latest market snapshot")
        .expect("saved snapshot");
    assert_eq!(snapshot.captured_at, second_at);
    assert_eq!(snapshot.payload_json, "{\"mood\":\"risk-on\"}");
}
