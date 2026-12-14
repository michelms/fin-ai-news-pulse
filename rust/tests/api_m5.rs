use axum::{
    Router,
    body::Body,
    http::{Method, Request, StatusCode, header},
};
use chrono::{DateTime, Duration, Utc};
use fin_ai_news_pulse::{
    config::{LlmProvider, Settings, SourcesConfig},
    db::{init_pool, repo},
    domain::models::{EnrichedArticle, RegionCode, SentimentLabel, TopicCode},
    market::Quote,
    web::{AppState, router},
};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::SqlitePool;
use std::path::PathBuf;
use tower::ServiceExt;

async fn test_app(market_enabled: bool) -> (Router, SqlitePool) {
    let pool = init_pool("sqlite::memory:")
        .await
        .expect("in-memory database must initialize");
    let mut settings = Settings::from_env().expect("settings must load");
    settings.root_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("repository root")
        .to_path_buf();
    settings.llm_provider = LlmProvider::None;
    settings.auto_ingest = false;
    settings.market_enabled = market_enabled;
    settings.market_cache_ttl = std::time::Duration::from_secs(900);

    let sources_path = settings.root_dir.join("config").join("sources.yaml");
    let sources = SourcesConfig::load(&sources_path).expect("repository sources must load");
    let app = router(AppState::new(pool.clone(), settings, sources));
    (app, pool)
}

async fn send(
    app: &Router,
    method: Method,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, String) {
    let mut builder = Request::builder().method(method).uri(uri);
    if body.is_some() {
        builder = builder.header(header::CONTENT_TYPE, "application/json");
    }
    let request = builder
        .body(Body::from(
            body.map_or_else(String::new, |value| value.to_string()),
        ))
        .expect("valid request");
    let response = app
        .clone()
        .oneshot(request)
        .await
        .expect("router must respond");
    let status = response.status();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("response body")
        .to_bytes();
    (
        status,
        String::from_utf8(bytes.to_vec()).expect("UTF-8 response"),
    )
}

fn article(id: &str, title: &str, published_at: DateTime<Utc>, pulse: f64) -> EnrichedArticle {
    EnrichedArticle {
        article_id: id.to_owned(),
        title: title.to_owned(),
        url: format!("https://example.com/{id}"),
        source_name: "Example".to_owned(),
        region: RegionCode::Br,
        topic: TopicCode::EconomicsAndFinance,
        summary_raw: format!("Resumo de mercado para {title}"),
        executive_summary: format!("Resumo executivo para {title}"),
        sentiment: SentimentLabel::Bullish,
        sentiment_score: 0.4,
        entities: vec!["PETR4".to_owned()],
        relevance_score: 1.4,
        published_at,
        theme: "monetary".to_owned(),
        theme_label: "Política Monetária & Juros".to_owned(),
        pulse_score: pulse,
        impact_score: pulse / 2.0,
        corroboration_count: 1,
        cluster_id: format!("cluster-{id}"),
        sentiment_confidence: 0.8,
        read_minutes: 2,
        source_tier: "Tier 1".to_owned(),
        keywords: vec!["selic".to_owned()],
        score_reasons: vec!["fonte prioritária".to_owned()],
        bullet_summary: format!("Resumo curto para {title}"),
        market_relevance: 0.9,
        on_topic: true,
        relevance_reason: "termos de mercado".to_owned(),
        ..EnrichedArticle::default()
    }
}

async fn seed(pool: &SqlitePool, articles: &[EnrichedArticle]) {
    repo::upsert_articles(pool, articles)
        .await
        .expect("seed articles");
}

#[tokio::test]
async fn static_dashboard_and_assets_are_served() {
    let (app, _pool) = test_app(false).await;

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/")
                .body(Body::empty())
                .expect("request"),
        )
        .await
        .expect("root response");
    assert_eq!(response.status(), StatusCode::OK);
    let content_type = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    assert!(content_type.starts_with("text/html"));
    let body = response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    assert!(String::from_utf8_lossy(&body).contains("Fin-AI News Pulse"));

    let (status, _) = send(&app, Method::GET, "/pulse/static/app.js", None).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn feed_query_is_empty_when_no_articles_exist() {
    let (app, _pool) = test_app(false).await;
    let (status, body) = send(&app, Method::GET, "/news/feed", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        serde_json::from_str::<Value>(&body).expect("JSON"),
        json!([])
    );

    let (status, body) = send(&app, Method::GET, "/health", None).await;
    assert_eq!(status, StatusCode::OK);
    let health = serde_json::from_str::<Value>(&body).expect("health JSON");
    assert_eq!(health["articles_cached"], 0);
}

#[tokio::test]
async fn feed_filters_sort_and_window_match_the_python_feed() {
    let (app, pool) = test_app(false).await;
    let now = Utc::now();

    let mut today_high = article(
        "today_high",
        "Copom corta Selic",
        now - Duration::minutes(1),
        90.0,
    );
    today_high.region = RegionCode::Br;
    let mut today_low = article("today_low", "Bolsas fecham mistas", now, 40.0);
    today_low.theme = "equities".to_owned();
    let mut yesterday = article(
        "yesterday_high",
        "NVIDIA amplia data centers",
        now - Duration::hours(26),
        99.0,
    );
    yesterday.region = RegionCode::Us;
    yesterday.topic = TopicCode::Ai;
    yesterday.theme = "ai_infra".to_owned();
    let mut off_topic = article("off_topic", "Futebol e política", now, 10.0);
    off_topic.on_topic = false;
    let mut old = article(
        "old_archive",
        "Notícia antiga de juros",
        now - Duration::days(5),
        70.0,
    );
    old.theme = "fiscal".to_owned();

    seed(&pool, &[today_high, today_low, yesterday, off_topic, old]).await;

    let (status, body) = send(&app, Method::GET, "/health", None).await;
    assert_eq!(status, StatusCode::OK);
    let health = serde_json::from_str::<Value>(&body).expect("health JSON");
    assert_eq!(health["articles_cached"], 5);

    let (status, body) = send(&app, Method::GET, "/news/feed?limit=10", None).await;
    assert_eq!(status, StatusCode::OK);
    let items = serde_json::from_str::<Vec<Value>>(&body).expect("feed JSON");
    let ids: Vec<&str> = items
        .iter()
        .map(|item| item["article_id"].as_str().expect("article id"))
        .collect();
    assert_eq!(ids, vec!["today_high", "today_low", "yesterday_high"]);

    let (status, body) = send(
        &app,
        Method::GET,
        "/news/feed?region=BR&theme=monetary&min_pulse=50&limit=10",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let filtered = serde_json::from_str::<Vec<Value>>(&body).expect("filtered JSON");
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0]["article_id"], "today_high");
    assert_eq!(filtered[0]["day_bucket"], "Today");
    assert_eq!(filtered[0]["theme"], "monetary");

    let (_, body) = send(
        &app,
        Method::GET,
        "/news/feed?off_topic=true&q=Futebol&limit=10",
        None,
    )
    .await;
    let off = serde_json::from_str::<Vec<Value>>(&body).expect("off-topic JSON");
    assert_eq!(off.len(), 1);
    assert_eq!(off[0]["article_id"], "off_topic");

    let (_, body) = send(&app, Method::GET, "/news/feed?window_days=0&limit=10", None).await;
    let archive = serde_json::from_str::<Vec<Value>>(&body).expect("archive JSON");
    assert!(
        archive
            .iter()
            .any(|item| item["article_id"] == "old_archive")
    );

    let (_, body) = send(
        &app,
        Method::GET,
        "/news/feed?order_by=recency&limit=10",
        None,
    )
    .await;
    let recency = serde_json::from_str::<Vec<Value>>(&body).expect("recency JSON");
    assert_eq!(recency[0]["article_id"], "today_low");
}

#[tokio::test]
async fn clusters_and_theme_entities_summarise_the_window() {
    let (app, pool) = test_app(false).await;
    let now = Utc::now();
    let first = article("lead", "PETR4 dispara após corte da Selic", now, 90.0);
    let second = EnrichedArticle {
        article_id: "member".to_owned(),
        title: "Petrobras dispara após corte da Selic".to_owned(),
        url: "https://example.com/member".to_owned(),
        source_name: "Brazil Journal".to_owned(),
        summary_raw: "A petroleira reagiu ao corte de juros.".to_owned(),
        executive_summary: "A petroleira reagiu ao corte de juros.".to_owned(),
        ..article("unused", "unused", now, 80.0)
    };
    seed(&pool, &[first, second]).await;

    let (status, body) = send(&app, Method::GET, "/news/clusters", None).await;
    assert_eq!(status, StatusCode::OK);
    let clusters = serde_json::from_str::<Value>(&body).expect("clusters JSON");
    assert_eq!(clusters["total_stories"], 1);
    assert_eq!(clusters["corroborated_stories"], 1);
    assert_eq!(clusters["clusters"][0]["corroboration"], 2);
    assert_eq!(
        clusters["clusters"][0]["sources"].as_array().unwrap().len(),
        2
    );
    assert_eq!(
        clusters["clusters"][0]["members"].as_array().unwrap().len(),
        2
    );
    assert!(clusters["clusters"][0]["published_at"].is_string());

    let (status, body) = send(&app, Method::GET, "/news/themes", None).await;
    assert_eq!(status, StatusCode::OK);
    let themes = serde_json::from_str::<Value>(&body).expect("themes JSON");
    let summary = &themes["themes"][0];
    assert_eq!(summary["theme"], "monetary");
    assert_eq!(summary["count"], 2);
    assert!(
        summary["top_entities"]
            .as_array()
            .unwrap()
            .contains(&json!("PETR4"))
    );
}

#[tokio::test]
async fn market_board_uses_the_sqlite_snapshot_when_fresh() {
    let (app, pool) = test_app(true).await;
    let quote = Quote {
        symbol: "IBOV".to_owned(),
        label: "Ibovespa".to_owned(),
        price: Some(170_284.0),
        change: Some(2_724.0),
        change_pct: Some(1.62),
        currency: "BRL".to_owned(),
        region: "BR".to_owned(),
        kind: "index".to_owned(),
        status: "live".to_owned(),
        as_of: "2026-12-13T12:00:00+00:00".to_owned(),
        history: vec![167_560.0, 170_284.0],
    };
    repo::save_market_snapshot(&pool, &json!({"quotes": [quote]}), Utc::now())
        .await
        .expect("seed market snapshot");

    let (status, body) = send(&app, Method::GET, "/market/board", None).await;
    assert_eq!(status, StatusCode::OK);
    let board = serde_json::from_str::<Value>(&body).expect("board JSON");
    assert_eq!(board["quotes"][0]["symbol"], "IBOV");
    assert_eq!(board["quotes"][0]["status"], "live");
    assert_eq!(board["mood"]["tone"], "Risk-On");
    assert_eq!(board["mood"]["live_assets"], 1);
    assert_eq!(board["as_of"], "2026-12-13T12:00:00+00:00");
}

#[tokio::test]
async fn editorial_generation_versions_feedback_and_style_rules_work_offline() {
    let (app, pool) = test_app(false).await;
    let now = Utc::now();
    seed(
        &pool,
        &[
            article("br", "Copom corta Selic e PETR4 sobe", now, 95.0),
            article(
                "us",
                "NVIDIA amplia data centers de IA",
                now - Duration::minutes(30),
                85.0,
            ),
        ],
    )
    .await;

    let (status, body) = send(
        &app,
        Method::POST,
        "/editorial/generate?edition_type=Morning%20Call&use_market=false",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let first = serde_json::from_str::<Value>(&body).expect("editorial JSON");
    assert_eq!(first["provider"], "offline");
    assert_eq!(first["version"], 1);
    assert_eq!(first["edition_type"], "Morning Call");
    assert!(first["headline"].as_str().unwrap().len() > 5);
    assert!(first["body_markdown"].as_str().unwrap().contains("# "));
    assert!(!first["sections"].as_array().unwrap().is_empty());
    let post_id = first["id"].as_i64().expect("post id");
    let edition_date = first["edition_date"]
        .as_str()
        .expect("edition date")
        .to_owned();
    let headline = first["headline"].as_str().expect("headline").to_owned();
    let previous_body = first["body_markdown"].as_str().expect("body").to_owned();

    let (status, body) = send(
        &app,
        Method::POST,
        "/editorial/generate?edition_type=Morning%20Call&use_market=false",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let second = serde_json::from_str::<Value>(&body).expect("second editorial JSON");
    assert_eq!(second["id"], post_id);
    assert_eq!(second["version"], 2);

    let (status, body) = send(
        &app,
        Method::GET,
        "/editorial/latest?edition_type=Morning%20Call",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let latest = serde_json::from_str::<Value>(&body).expect("latest JSON");
    assert_eq!(latest["version"], 2);

    let (status, body) = send(
        &app,
        Method::GET,
        &format!("/editorial/versions/{post_id}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let versions = serde_json::from_str::<Value>(&body).expect("versions JSON");
    assert_eq!(versions["versions"].as_array().unwrap().len(), 1);
    assert_eq!(versions["versions"][0]["provider"], "offline");

    let (status, body) = send(
        &app,
        Method::POST,
        "/editorial/feedback",
        Some(json!({"feedback_note": "Evitar jargão.", "edition_type": "Morning Call"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let feedback = serde_json::from_str::<Value>(&body).expect("feedback JSON");
    assert_eq!(feedback["status"], "saved");
    assert_eq!(feedback["feedback_note"], "Evitar jargão.");

    let (status, body) = send(
        &app,
        Method::POST,
        "/editorial/rules",
        Some(json!({
            "rule": "Sempre citar a fonte.",
            "edition_type": "Morning Call",
            "source": "manual"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let created = serde_json::from_str::<Value>(&body).expect("created rule JSON");
    let rule_id = created["id"].as_i64().expect("rule id");
    assert_eq!(created["rule"], "Sempre citar a fonte.");

    let (status, body) = send(
        &app,
        Method::GET,
        "/editorial/rules?edition_type=Morning%20Call",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let rules = serde_json::from_str::<Value>(&body).expect("rules JSON");
    assert!(
        rules["rules"]
            .as_array()
            .unwrap()
            .iter()
            .any(|rule| rule["id"] == rule_id)
    );

    let (status, body) = send(
        &app,
        Method::DELETE,
        &format!("/editorial/rules/{rule_id}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let deleted = serde_json::from_str::<Value>(&body).expect("deleted rule JSON");
    assert_eq!(deleted["status"], "deactivated");
    assert_eq!(deleted["id"], rule_id);

    let (_, body) = send(
        &app,
        Method::GET,
        "/editorial/rules?edition_type=Morning%20Call",
        None,
    )
    .await;
    let active = serde_json::from_str::<Value>(&body).expect("active rules JSON");
    assert!(
        !active["rules"]
            .as_array()
            .unwrap()
            .iter()
            .any(|rule| rule["id"] == rule_id)
    );

    let edited = format!(
        "{previous_body}\n\n## Seção do Autor\n{}",
        "Contexto adicional escrito pelo autor. ".repeat(8)
    );
    let (status, body) = send(
        &app,
        Method::PUT,
        "/editorial/edit",
        Some(json!({
            "edition_type": "Morning Call",
            "edition_date": edition_date,
            "headline": headline,
            "body_markdown": edited,
            "feedback_note": "Manter tom autoral.",
            "learn": true
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let edited_response = serde_json::from_str::<Value>(&body).expect("edited JSON");
    assert_eq!(edited_response["provider"], "author");
    assert_eq!(edited_response["version"], 3);

    let (_, body) = send(
        &app,
        Method::GET,
        "/editorial/rules?edition_type=Morning%20Call",
        None,
    )
    .await;
    let learned = serde_json::from_str::<Value>(&body).expect("learned rules JSON");
    assert!(learned["rules"].as_array().unwrap().iter().any(|rule| {
        rule["source"] == "learned"
            && rule["rule"]
                .as_str()
                .is_some_and(|text| text.contains("Seção do Autor"))
    }));
}

#[tokio::test]
async fn invalid_and_missing_resources_return_json_errors() {
    let (app, _pool) = test_app(false).await;

    let (status, body) = send(&app, Method::GET, "/news/feed?limit=0", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let error = serde_json::from_str::<Value>(&body).expect("error JSON");
    assert_eq!(error["error"]["code"], "bad_request");

    let (status, body) = send(
        &app,
        Method::GET,
        "/editorial/latest?edition_type=Closing%20Bell",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let error = serde_json::from_str::<Value>(&body).expect("not found JSON");
    assert_eq!(error["error"]["code"], "not_found");

    let (status, _) = send(&app, Method::DELETE, "/editorial/rules/999999", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, body) = send(&app, Method::GET, "/no-such-route", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let error = serde_json::from_str::<Value>(&body).expect("fallback JSON");
    assert_eq!(error["error"]["code"], "not_found");
}
