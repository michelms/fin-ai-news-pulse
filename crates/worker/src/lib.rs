//! Thin Cloudflare Worker entrypoint for Fin-AI News Pulse.
//!
//! Heavy work (RSS ingestion, enrichment, market snapshot refresh and
//! Morning Call / Closing Bell generation) runs from the cron trigger. HTTP
//! reads only query D1 and serve the existing static dashboard through the
//! `ASSETS` binding so they stay inside the Workers HTTP CPU budget.

mod jobs;
mod store;

use std::collections::{BTreeMap, HashMap};

use chrono::Utc;
use fin_ai_news_pulse_core::{
    ai::editorial::{EditionType, EditorialSection},
    domain::{
        clustering::cluster_articles,
        models::{EditorialPost, EnrichedArticle, RegionCode},
        themes::summarize_themes,
    },
    dto::{
        BriefingResponse, ClusterMemberView, ClusterView, ClustersResponse, EditorialListItem,
        EditorialListResponse, EditorialResponse, EditorialVersionItem, EditorialVersionsResponse,
        HealthResponse, ThemesResponse,
    },
    market::{ASSETS, MarketBoard, Quote},
};
use serde::Serialize;
use serde_json::{Value, json};
use worker::*;

type Params = HashMap<String, String>;

fn with_cors_headers(response: &Response) -> Result<()> {
    let headers = response.headers();
    headers.set("Access-Control-Allow-Origin", "*")?;
    headers.set("Access-Control-Allow-Headers", "Content-Type")?;
    headers.set(
        "Access-Control-Allow-Methods",
        "GET, POST, PUT, DELETE, OPTIONS",
    )?;
    Ok(())
}

fn json_response<T: Serialize>(value: &T, status: u16) -> Result<Response> {
    let mut response = Response::from_json(value)?;
    if status != 200 {
        response = response.with_status(status);
    }
    with_cors_headers(&response)?;
    Ok(response)
}

fn json_error(code: &str, message: &str, status: u16) -> Result<Response> {
    json_response(
        &json!({
            "error": {
                "code": code,
                "message": message,
            }
        }),
        status,
    )
}

fn query_params(req: &Request) -> Result<Params> {
    Ok(req.url()?.query_pairs().into_owned().collect())
}

fn optional_param<'a>(params: &'a Params, name: &str) -> Option<&'a str> {
    params
        .get(name)
        .map(String::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn parse_u32(raw: Option<&str>, default: u32, min: u32, max: u32) -> u32 {
    raw.and_then(|value| value.parse::<u32>().ok())
        .unwrap_or(default)
        .clamp(min, max)
}

fn parse_bool(raw: Option<&str>, default: bool) -> bool {
    match raw
        .map(|value| value.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("1" | "true" | "yes" | "on") => true,
        Some("0" | "false" | "no" | "off") => false,
        Some(_) | None => default,
    }
}

fn parse_min_pulse(raw: Option<&str>) -> Option<f64> {
    raw.and_then(|value| value.parse::<f64>().ok())
        .filter(|value| value.is_finite() && (0.0..=100.0).contains(value))
}

fn order_param(raw: Option<&str>) -> store::FeedOrder {
    match raw.map(str::trim) {
        Some("impact") => store::FeedOrder::Impact,
        Some("recency") => store::FeedOrder::Recency,
        _ => store::FeedOrder::Pulse,
    }
}

fn parse_edition(raw: Option<&str>) -> std::result::Result<EditionType, &'static str> {
    raw.unwrap_or("Morning Call")
        .parse::<EditionType>()
        .map_err(|_| "edition_type must be Morning Call or Closing Bell")
}

async fn serve_asset(env: &Env, asset_path: &str) -> Result<Response> {
    if asset_path.contains("..") {
        return json_error("bad_request", "invalid asset path", 400);
    }
    let assets = env.assets("ASSETS")?;
    assets
        .fetch(format!("https://assets.local{asset_path}"), None)
        .await
}

fn tail(items: &[String], limit: usize) -> Vec<String> {
    items.iter().rev().take(limit).rev().cloned().collect()
}

fn decode_quality(post: &EditorialPost) -> Vec<String> {
    serde_json::from_str(&post.quality_json).unwrap_or_default()
}

fn decode_snapshot(post: &EditorialPost) -> Value {
    serde_json::from_str(&post.market_snapshot_json).unwrap_or_else(|_| json!({}))
}

fn editorial_response(
    post: &EditorialPost,
    explicit: &[String],
    learned: &[String],
    quality_issues: Vec<String>,
    market_snapshot: Value,
    sections: Vec<EditorialSection>,
) -> EditorialResponse {
    EditorialResponse {
        id: post.id,
        edition_type: post.edition_type.clone(),
        edition_date: post.edition_date.clone(),
        headline: post.headline.clone(),
        body_markdown: post.body_markdown.clone(),
        feedback_rules: tail(explicit, 12),
        learned_rules: tail(learned, 12),
        provider: post.provider.clone(),
        quality_issues,
        market_snapshot,
        sections,
        version: post.version.max(1),
        updated_at: post.updated_at.to_rfc3339(),
    }
}

async fn active_rules(db: &D1Database, edition_type: &str) -> Result<(Vec<String>, Vec<String>)> {
    let mut explicit = store::list_editorial_feedback(db, 25).await?;
    explicit.reverse();
    let mut learned = store::list_style_rules(db, Some(edition_type), 20).await?;
    learned.reverse();
    Ok((explicit, learned))
}

async fn load_market_board(env: &Env) -> Result<MarketBoard> {
    let settings = jobs::settings(env)?;
    if !settings.market_enabled {
        return Ok(MarketBoard::from_quotes(Vec::new()));
    }
    let db = env.d1("DB")?;
    if let Some((captured_at, mut quotes)) = store::latest_market_snapshot(&db).await?
        && !quotes.is_empty()
    {
        let stale = chrono::Duration::from_std(settings.market_cache_ttl)
            .is_ok_and(|ttl| Utc::now().signed_duration_since(captured_at) >= ttl);
        if stale {
            for quote in &mut quotes {
                quote.status = "stale".to_owned();
            }
        }
        return Ok(MarketBoard::from_quotes(quotes));
    }
    let quotes = ASSETS
        .iter()
        .take(settings.market_max_assets)
        .map(Quote::unavailable)
        .collect();
    Ok(MarketBoard::from_quotes(quotes))
}

async fn health_handler(env: &Env) -> Result<Response> {
    let settings = jobs::settings(env)?;
    let db = env.d1("DB")?;
    let count = store::count_articles(&db).await?;
    let last_ingestion = store::latest_ingestion_at(&db)
        .await?
        .map(|value| value.to_rfc3339());
    json_response(
        &HealthResponse {
            status: "ok",
            version: settings.app_version.clone(),
            llm_provider: settings.llm_provider.as_str(),
            articles_cached: usize::try_from(count).unwrap_or(usize::MAX),
            market_enabled: settings.market_enabled,
            last_ingestion,
        },
        200,
    )
}

async fn feed_handler(env: &Env, params: &Params) -> Result<Response> {
    let db = env.d1("DB")?;
    let filters = store::FeedFilters {
        region: optional_param(params, "region").map(str::to_owned),
        topic: optional_param(params, "topic").map(str::to_owned),
        theme: optional_param(params, "theme").map(str::to_owned),
        sentiment: optional_param(params, "sentiment").map(str::to_owned),
        q: optional_param(params, "q").map(str::to_owned),
        min_pulse: parse_min_pulse(optional_param(params, "min_pulse")),
        window_days: parse_u32(optional_param(params, "window_days"), 3, 0, 30) as u8,
        order_by: order_param(optional_param(params, "order_by")),
        off_topic: parse_bool(optional_param(params, "off_topic"), false),
        limit: parse_u32(optional_param(params, "limit"), 60, 1, 300),
    };
    let articles = store::query_feed(&db, &filters, Utc::now()).await?;
    json_response(&articles, 200)
}

async fn clusters_handler(env: &Env, params: &Params) -> Result<Response> {
    let db = env.d1("DB")?;
    let window_days = parse_u32(optional_param(params, "window_days"), 3, 0, 30) as u8;
    let limit = parse_u32(optional_param(params, "limit"), 40, 1, 120) as usize;
    let now = Utc::now();
    let articles = store::query_feed(
        &db,
        &store::FeedFilters {
            window_days,
            limit: 300,
            ..store::FeedFilters::default()
        },
        now,
    )
    .await?;
    let clustering = cluster_articles(&articles, now);

    let mut views = Vec::new();
    for cluster in clustering.clusters.iter().take(limit) {
        let members: Vec<usize> = clustering
            .assignments
            .iter()
            .enumerate()
            .filter(|(_, assignment)| assignment.cluster_id == cluster.cluster_id)
            .map(|(index, _)| index)
            .collect();
        let Some(lead_index) = articles
            .iter()
            .position(|article| article.article_id == cluster.lead_article_id)
            .or_else(|| members.first().copied())
        else {
            continue;
        };
        let lead = &articles[lead_index];
        let mut sources: Vec<String> = Vec::new();
        let mut regions: Vec<String> = Vec::new();
        for index in &members {
            let article = &articles[*index];
            if !article.source_name.is_empty() && !sources.contains(&article.source_name) {
                sources.push(article.source_name.clone());
            }
            let region = article.region.as_str().to_owned();
            if !regions.contains(&region) {
                regions.push(region);
            }
        }
        views.push(ClusterView {
            cluster_id: cluster.cluster_id.clone(),
            theme: cluster.theme.clone(),
            title: lead.title.clone(),
            summary: lead.executive_summary.clone(),
            url: lead.url.clone(),
            sources,
            regions,
            entities: cluster.entity_symbols.clone(),
            corroboration: cluster.source_count,
            sentiment: cluster.avg_sentiment,
            published_at: lead.published_at,
            members: members
                .iter()
                .map(|index| {
                    let article = &articles[*index];
                    ClusterMemberView {
                        title: article.title.clone(),
                        url: article.url.clone(),
                        source_name: article.source_name.clone(),
                        region: article.region.as_str().to_owned(),
                        published_at: article.published_at,
                        relevance_score: article.relevance_score,
                    }
                })
                .collect(),
        });
    }
    let corroborated_stories = clustering
        .clusters
        .iter()
        .filter(|cluster| cluster.source_count > 1)
        .count();
    json_response(
        &ClustersResponse {
            total_stories: clustering.clusters.len(),
            corroborated_stories,
            clusters: views,
        },
        200,
    )
}

async fn windowed_articles(env: &Env, params: &Params, limit: u32) -> Result<Vec<EnrichedArticle>> {
    let db = env.d1("DB")?;
    let window_days = parse_u32(optional_param(params, "window_days"), 3, 0, 30) as u8;
    store::query_feed(
        &db,
        &store::FeedFilters {
            window_days,
            limit,
            ..store::FeedFilters::default()
        },
        Utc::now(),
    )
    .await
}

async fn themes_handler(env: &Env, params: &Params) -> Result<Response> {
    let articles = windowed_articles(env, params, 300).await?;
    json_response(
        &ThemesResponse {
            themes: summarize_themes(&articles),
        },
        200,
    )
}

fn increment(map: &mut BTreeMap<String, usize>, key: &str) {
    *map.entry(key.to_owned()).or_default() += 1;
}

async fn briefing_handler(env: &Env, params: &Params) -> Result<Response> {
    let now = Utc::now();
    let articles = windowed_articles(env, params, 200).await?;
    let mut day_breakdown = BTreeMap::new();
    let mut region_breakdown = BTreeMap::new();
    let mut topic_breakdown = BTreeMap::new();
    let mut sentiment_breakdown = BTreeMap::new();
    for article in &articles {
        increment(&mut day_breakdown, article.day_bucket.as_str());
        increment(&mut region_breakdown, article.region.as_str());
        increment(&mut topic_breakdown, article.topic.as_str());
        increment(&mut sentiment_breakdown, article.sentiment.as_str());
    }
    let top_brazil_headlines = articles
        .iter()
        .filter(|article| article.region == RegionCode::Br)
        .take(6)
        .cloned()
        .collect();
    let top_us_global_headlines = articles
        .iter()
        .filter(|article| matches!(article.region, RegionCode::Us | RegionCode::Global))
        .take(6)
        .cloned()
        .collect();
    let board = load_market_board(env).await?;
    json_response(
        &BriefingResponse {
            total_articles: articles.len(),
            day_breakdown,
            region_breakdown,
            topic_breakdown,
            sentiment_breakdown,
            top_brazil_headlines,
            top_us_global_headlines,
            themes: summarize_themes(&articles),
            market_mood: board.mood,
            lead: articles.first().cloned(),
            generated_at: now.to_rfc3339(),
        },
        200,
    )
}

async fn market_handler(env: &Env) -> Result<Response> {
    let board = load_market_board(env).await?;
    json_response(&board, 200)
}

async fn latest_editorial_handler(env: &Env, params: &Params) -> Result<Response> {
    let edition = match parse_edition(optional_param(params, "edition_type")) {
        Ok(edition) => edition.as_str(),
        Err(message) => return json_error("bad_request", message, 400),
    };
    let db = env.d1("DB")?;
    let Some(post) = store::get_latest_editorial_post(&db, edition).await? else {
        return json_error("not_found", &format!("No {edition} generated yet."), 404);
    };
    let (explicit, learned) = active_rules(&db, edition).await?;
    json_response(
        &editorial_response(
            &post,
            &explicit,
            &learned,
            decode_quality(&post),
            decode_snapshot(&post),
            Vec::new(),
        ),
        200,
    )
}

async fn list_editorial_handler(env: &Env, params: &Params) -> Result<Response> {
    let db = env.d1("DB")?;
    let limit = parse_u32(optional_param(params, "limit"), 30, 1, 100);
    let posts = store::list_editorial_posts(&db, limit).await?;
    let items = posts
        .into_iter()
        .map(|post| EditorialListItem {
            id: post.id,
            edition_type: post.edition_type,
            edition_date: post.edition_date,
            headline: post.headline,
            provider: post.provider,
            version: post.version.max(1),
            updated_at: post.updated_at.to_rfc3339(),
        })
        .collect();
    json_response(&EditorialListResponse { posts: items }, 200)
}

async fn editorial_versions_handler(env: &Env, params: &Params, post_id: i64) -> Result<Response> {
    let db = env.d1("DB")?;
    let limit = parse_u32(optional_param(params, "limit"), 20, 1, 100);
    let versions = store::list_editorial_versions(&db, post_id, limit).await?;
    let items = versions
        .into_iter()
        .map(|version| EditorialVersionItem {
            id: version.id,
            headline: version.headline,
            provider: version.provider,
            created_at: version.created_at.to_rfc3339(),
            body_markdown: version.body_markdown,
        })
        .collect();
    json_response(&EditorialVersionsResponse { versions: items }, 200)
}

async fn export_editorial_handler(env: &Env, params: &Params) -> Result<Response> {
    let edition = match parse_edition(optional_param(params, "edition_type")) {
        Ok(edition) => edition.as_str(),
        Err(message) => return json_error("bad_request", message, 400),
    };
    let db = env.d1("DB")?;
    let Some(post) = store::get_latest_editorial_post(&db, edition).await? else {
        return json_error("not_found", &format!("No {edition} generated yet."), 404);
    };
    let response = Response::ok(post.body_markdown)?;
    response
        .headers()
        .set("Content-Type", "text/plain; charset=utf-8")?;
    with_cors_headers(&response)?;
    Ok(response)
}

async fn generate_editorial_handler(env: &Env, params: &Params) -> Result<Response> {
    let edition = match parse_edition(optional_param(params, "edition_type")) {
        Ok(edition) => edition,
        Err(message) => return json_error("bad_request", message, 400),
    };
    let use_market = parse_bool(optional_param(params, "use_market"), true);
    let response = jobs::generate_edition(env, edition, use_market, Utc::now()).await?;
    json_response(&response, 200)
}

async fn handle(req: Request, env: Env) -> Result<Response> {
    let method = req.method();
    let path = req.path();
    let params = query_params(&req)?;

    if method == Method::Options {
        let response = Response::empty()?.with_status(204);
        with_cors_headers(&response)?;
        return Ok(response);
    }

    if method == Method::Get {
        if matches!(path.as_str(), "/" | "/pulse" | "/pulse/" | "/index.html") {
            return serve_asset(&env, "/index.html").await;
        }
        if let Some(rest) = path.strip_prefix("/pulse/static/") {
            if rest.is_empty() {
                return json_error("not_found", "Not Found.", 404);
            }
            return serve_asset(&env, &format!("/{rest}")).await;
        }
        if matches!(path.as_str(), "/app.js" | "/styles.css") {
            return serve_asset(&env, &path).await;
        }
    }

    match (method, path.as_str()) {
        (Method::Get, "/health") => health_handler(&env).await,
        (Method::Get, "/news/feed") => feed_handler(&env, &params).await,
        (Method::Get, "/news/clusters") => clusters_handler(&env, &params).await,
        (Method::Get, "/news/themes") => themes_handler(&env, &params).await,
        (Method::Get, "/news/briefing") => briefing_handler(&env, &params).await,
        (Method::Get, "/market/board") => market_handler(&env).await,
        (Method::Get, "/editorial/latest") => latest_editorial_handler(&env, &params).await,
        (Method::Get, "/editorial/list") => list_editorial_handler(&env, &params).await,
        (Method::Get, "/export/editorial.md") => export_editorial_handler(&env, &params).await,
        (Method::Post, "/editorial/generate") => generate_editorial_handler(&env, &params).await,
        (Method::Post, "/news/refresh") => json_response(
            &json!({
                "status": "accepted",
                "message": "RSS ingestion and editorial generation run on the cron trigger (0 9,20 * * * UTC).",
                "fetched": 0,
                "newly_inserted": 0,
                "healthy_feeds": 0,
                "total_feeds": 0,
                "sources": [],
            }),
            202,
        ),
        (Method::Get, path) if path.starts_with("/editorial/versions/") => {
            let raw_id = &path["/editorial/versions/".len()..];
            match raw_id.parse::<i64>() {
                Ok(post_id) => editorial_versions_handler(&env, &params, post_id).await,
                Err(_) => json_error("bad_request", "post_id must be an integer", 400),
            }
        }
        _ => json_error("not_found", "Not Found.", 404),
    }
}

#[event(fetch)]
async fn fetch(req: Request, env: Env, _ctx: Context) -> Result<Response> {
    match handle(req, env).await {
        Ok(response) => Ok(response),
        Err(error) => {
            worker::console_error!("request failed: {error}");
            json_error("internal_error", "internal server error", 500)
        }
    }
}

#[event(scheduled)]
async fn scheduled(event: ScheduledEvent, env: Env, _ctx: ScheduleContext) {
    worker::console_log!("cron trigger {} fired", event.cron());
    let now = Utc::now();
    jobs::run_scheduled(&env, now).await;
}
