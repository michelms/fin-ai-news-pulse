use super::{
    dto::{
        BoardQuery, BriefingResponse, ClusterMemberView, ClusterView, ClustersQuery,
        ClustersResponse, CreateStyleRuleRequest, DeleteRuleResponse, EditionQuery,
        EditorialEditRequest, EditorialListItem, EditorialListResponse, EditorialResponse,
        EditorialVersionItem, EditorialVersionsResponse, ExportQuery, FeedQuery,
        FeedbackCreateRequest, FeedbackResponse, GenerateQuery, HealthResponse, ListQuery,
        RefreshResponse, RulesQuery, StyleRuleItem, StyleRulesResponse, ThemesResponse,
        VersionQuery, WindowQuery,
    },
    state::AppState,
};
use crate::{
    ai::{
        editorial::{EditionType, EditorialSection, generate_editorial_post},
        style_memory::learn_from_edit,
    },
    db::repo::{self, FeedFilters, FeedOrder},
    domain::{clustering::cluster_articles, models::EditorialPostDraft, themes::summarize_themes},
    error::AppError,
    market::market_board,
};
use axum::{
    Json,
    extract::{Path, Query, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use chrono::Utc;
use serde_json::{Value, json};
use std::collections::BTreeMap;

// ---------------------------------------------------------------------------
// Query validation helpers
// ---------------------------------------------------------------------------

fn bounded_u32(
    raw: Option<&str>,
    name: &str,
    default: u32,
    min: u32,
    max: u32,
) -> Result<u32, AppError> {
    let Some(value) = raw.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(default);
    };
    let parsed = value.parse::<i64>().map_err(|_| {
        AppError::BadRequest(format!("{name} must be an integer between {min} and {max}"))
    })?;
    if parsed < i64::from(min) || parsed > i64::from(max) {
        return Err(AppError::BadRequest(format!(
            "{name} must be between {min} and {max}"
        )));
    }
    u32::try_from(parsed).map_err(|_| AppError::BadRequest(format!("{name} is out of range")))
}

fn optional_inclusive_f64(
    raw: Option<&str>,
    name: &str,
    min: f64,
    max: f64,
) -> Result<Option<f64>, AppError> {
    let Some(value) = raw.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    let parsed = value.parse::<f64>().map_err(|_| {
        AppError::BadRequest(format!("{name} must be a number between {min} and {max}"))
    })?;
    if !parsed.is_finite() || !(min..=max).contains(&parsed) {
        return Err(AppError::BadRequest(format!(
            "{name} must be between {min} and {max}"
        )));
    }
    Ok(Some(parsed))
}

fn bool_param(raw: Option<&str>, name: &str, default: bool) -> Result<bool, AppError> {
    let Some(value) = raw.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(default);
    };
    match value.to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Ok(true),
        "0" | "false" | "no" | "off" => Ok(false),
        _ => Err(AppError::BadRequest(format!(
            "{name} must be true or false"
        ))),
    }
}

fn order_param(raw: Option<&str>) -> Result<FeedOrder, AppError> {
    match raw.map(str::trim).filter(|value| !value.is_empty()) {
        None | Some("pulse") => Ok(FeedOrder::Pulse),
        Some("impact") => Ok(FeedOrder::Impact),
        Some("recency") => Ok(FeedOrder::Recency),
        Some(_) => Err(AppError::BadRequest(
            "order_by must be pulse, impact or recency".to_owned(),
        )),
    }
}

fn edition_param(raw: Option<&str>) -> Result<EditionType, AppError> {
    raw.map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("Morning Call")
        .parse::<EditionType>()
        .map_err(AppError::BadRequest)
}

fn edition_value(raw: Option<&str>) -> Result<String, AppError> {
    edition_param(raw).map(|edition| edition.as_str().to_owned())
}

// ---------------------------------------------------------------------------
// Health and news
// ---------------------------------------------------------------------------

pub async fn health(State(state): State<AppState>) -> Result<Json<HealthResponse>, AppError> {
    let articles = repo::query_feed(
        &state.pool,
        &FeedFilters {
            limit: 1,
            window_days: 0,
            ..FeedFilters::default()
        },
        Utc::now(),
    )
    .await?;
    let last_ingestion = repo::latest_ingestion_at(&state.pool)
        .await?
        .map(|value| value.to_rfc3339());
    Ok(Json(HealthResponse {
        status: "ok",
        version: state.settings.app_version.clone(),
        llm_provider: state.llm.provider().as_str(),
        articles_cached: articles.len(),
        market_enabled: state.settings.market_enabled,
        last_ingestion,
    }))
}

pub async fn refresh(State(state): State<AppState>) -> Result<Json<RefreshResponse>, AppError> {
    let outcome = state.refresh().await?;
    let healthy_feeds = outcome.health.iter().filter(|feed| feed.ok).count();
    let total_feeds = outcome.health.len();
    Ok(Json(RefreshResponse {
        fetched: outcome.articles.len(),
        newly_inserted: outcome.newly_inserted,
        healthy_feeds,
        total_feeds,
        sources: outcome.health,
    }))
}

pub async fn feed(
    State(state): State<AppState>,
    Query(query): Query<FeedQuery>,
) -> Result<Json<Vec<crate::domain::models::EnrichedArticle>>, AppError> {
    let window_days = bounded_u32(query.window_days.as_deref(), "window_days", 3, 0, 30)?;
    let limit = bounded_u32(query.limit.as_deref(), "limit", 60, 1, 300)?;
    let min_pulse = optional_inclusive_f64(query.min_pulse.as_deref(), "min_pulse", 0.0, 100.0)?;
    let off_topic = bool_param(query.off_topic.as_deref(), "off_topic", false)?;
    let order_by = order_param(query.order_by.as_deref())?;

    let articles = repo::query_feed(
        &state.pool,
        &FeedFilters {
            region: query.region.as_deref(),
            topic: query.topic.as_deref(),
            theme: query.theme.as_deref(),
            sentiment: query.sentiment.as_deref(),
            q: query.q.as_deref(),
            min_pulse,
            window_days: u8::try_from(window_days).unwrap_or(30),
            order_by,
            off_topic,
            limit,
        },
        Utc::now(),
    )
    .await?;
    Ok(Json(articles))
}

pub async fn clusters(
    State(state): State<AppState>,
    Query(query): Query<ClustersQuery>,
) -> Result<Json<ClustersResponse>, AppError> {
    let window_days = bounded_u32(query.window_days.as_deref(), "window_days", 3, 0, 30)?;
    let limit = bounded_u32(query.limit.as_deref(), "limit", 40, 1, 120)?;
    let now = Utc::now();
    let articles = repo::query_feed(
        &state.pool,
        &FeedFilters {
            window_days: u8::try_from(window_days).unwrap_or(30),
            limit: 300,
            ..FeedFilters::default()
        },
        now,
    )
    .await?;
    let clustering = cluster_articles(&articles, now);

    let mut views = Vec::new();
    for cluster in clustering.clusters.iter().take(limit as usize) {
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
    Ok(Json(ClustersResponse {
        total_stories: clustering.clusters.len(),
        corroborated_stories,
        clusters: views,
    }))
}

pub async fn themes(
    State(state): State<AppState>,
    Query(query): Query<WindowQuery>,
) -> Result<Json<ThemesResponse>, AppError> {
    let window_days = bounded_u32(query.window_days.as_deref(), "window_days", 3, 0, 30)?;
    let articles = repo::query_feed(
        &state.pool,
        &FeedFilters {
            window_days: u8::try_from(window_days).unwrap_or(30),
            limit: 300,
            ..FeedFilters::default()
        },
        Utc::now(),
    )
    .await?;
    Ok(Json(ThemesResponse {
        themes: summarize_themes(&articles),
    }))
}

pub async fn briefing(
    State(state): State<AppState>,
    Query(query): Query<WindowQuery>,
) -> Result<Json<BriefingResponse>, AppError> {
    let window_days = bounded_u32(query.window_days.as_deref(), "window_days", 3, 0, 30)?;
    let articles = repo::query_feed(
        &state.pool,
        &FeedFilters {
            window_days: u8::try_from(window_days).unwrap_or(30),
            limit: 200,
            ..FeedFilters::default()
        },
        Utc::now(),
    )
    .await?;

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
        .filter(|article| article.region == crate::domain::models::RegionCode::Br)
        .take(6)
        .cloned()
        .collect();
    let top_us_global_headlines = articles
        .iter()
        .filter(|article| {
            matches!(
                article.region,
                crate::domain::models::RegionCode::Us | crate::domain::models::RegionCode::Global
            )
        })
        .take(6)
        .cloned()
        .collect();

    let board = market_board(&state.pool, &state.settings, false).await?;
    Ok(Json(BriefingResponse {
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
        generated_at: Utc::now().to_rfc3339(),
    }))
}

fn increment(map: &mut BTreeMap<String, usize>, key: &str) {
    *map.entry(key.to_owned()).or_default() += 1;
}

// ---------------------------------------------------------------------------
// Market
// ---------------------------------------------------------------------------

pub async fn market(
    State(state): State<AppState>,
    Query(query): Query<BoardQuery>,
) -> Result<Json<crate::market::MarketBoard>, AppError> {
    let force = bool_param(query.refresh.as_deref(), "refresh", false)?;
    let board = market_board(&state.pool, &state.settings, force).await?;
    Ok(Json(board))
}

// ---------------------------------------------------------------------------
// Editorial
// ---------------------------------------------------------------------------

async fn active_rules(
    state: &AppState,
    edition_type: &str,
) -> Result<(Vec<String>, Vec<String>), AppError> {
    let feedback = repo::list_editorial_feedback(&state.pool, 25).await?;
    let explicit = feedback
        .into_iter()
        .rev()
        .map(|record| record.feedback_note)
        .collect();
    let learned_rows = repo::list_style_rules(&state.pool, Some(edition_type), 20).await?;
    let learned = learned_rows
        .into_iter()
        .rev()
        .map(|record| record.rule)
        .collect();
    Ok((explicit, learned))
}

fn tail(items: &[String], limit: usize) -> Vec<String> {
    items.iter().rev().take(limit).rev().cloned().collect()
}

fn editorial_response(
    post: &crate::domain::models::EditorialPost,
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

fn decode_quality(post: &crate::domain::models::EditorialPost) -> Vec<String> {
    serde_json::from_str(&post.quality_json).unwrap_or_default()
}

fn decode_snapshot(post: &crate::domain::models::EditorialPost) -> Value {
    serde_json::from_str(&post.market_snapshot_json).unwrap_or_else(|_| json!({}))
}

pub async fn generate_editorial(
    State(state): State<AppState>,
    Query(query): Query<GenerateQuery>,
) -> Result<Json<EditorialResponse>, AppError> {
    let edition = edition_param(query.edition_type.as_deref())?;
    let use_market = bool_param(query.use_market.as_deref(), "use_market", true)?;
    let now = Utc::now();

    let articles = repo::query_feed(
        &state.pool,
        &FeedFilters {
            limit: 60,
            ..FeedFilters::default()
        },
        now,
    )
    .await?;
    let (explicit, learned) = active_rules(&state, edition.as_str()).await?;
    let quotes = if use_market {
        market_board(&state.pool, &state.settings, false)
            .await?
            .quotes
    } else {
        Vec::new()
    };

    let draft = generate_editorial_post(
        &state.llm, edition, &articles, &explicit, &quotes, &learned, now,
    )
    .await;
    let saved = repo::save_editorial_post(&state.pool, &draft.to_post_draft(), now).await?;
    Ok(Json(editorial_response(
        &saved,
        &explicit,
        &learned,
        draft.quality_issues,
        draft.market_snapshot,
        draft.sections,
    )))
}

pub async fn latest_editorial(
    State(state): State<AppState>,
    Query(query): Query<EditionQuery>,
) -> Result<Json<EditorialResponse>, AppError> {
    let edition = edition_value(query.edition_type.as_deref())?;
    let Some(post) = repo::get_latest_editorial_post(&state.pool, &edition).await? else {
        return Err(AppError::NotFound(format!("No {edition} generated yet.")));
    };
    let (explicit, learned) = active_rules(&state, &edition).await?;
    Ok(Json(editorial_response(
        &post,
        &explicit,
        &learned,
        decode_quality(&post),
        decode_snapshot(&post),
        Vec::new(),
    )))
}

pub async fn list_editorial(
    State(state): State<AppState>,
    Query(query): Query<ListQuery>,
) -> Result<Json<EditorialListResponse>, AppError> {
    let limit = bounded_u32(query.limit.as_deref(), "limit", 30, 1, 100)?;
    let posts = repo::list_editorial_posts(&state.pool, limit).await?;
    Ok(Json(EditorialListResponse {
        posts: posts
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
            .collect(),
    }))
}

pub async fn editorial_versions(
    State(state): State<AppState>,
    Path(post_id): Path<i64>,
    Query(query): Query<VersionQuery>,
) -> Result<Json<EditorialVersionsResponse>, AppError> {
    let limit = bounded_u32(query.limit.as_deref(), "limit", 20, 1, 100)?;
    let versions = repo::list_editorial_versions(&state.pool, post_id, limit).await?;
    Ok(Json(EditorialVersionsResponse {
        versions: versions
            .into_iter()
            .map(|version| EditorialVersionItem {
                id: version.id,
                headline: version.headline,
                provider: version.provider,
                created_at: version.created_at.to_rfc3339(),
                body_markdown: version.body_markdown,
            })
            .collect(),
    }))
}

pub async fn edit_editorial(
    State(state): State<AppState>,
    Json(payload): Json<EditorialEditRequest>,
) -> Result<Json<EditorialResponse>, AppError> {
    let edition = payload
        .edition_type
        .trim()
        .parse::<EditionType>()
        .map_err(AppError::BadRequest)?;
    let now = Utc::now();

    let previous = repo::get_latest_editorial_post(&state.pool, edition.as_str()).await?;
    if payload.learn
        && let Some(previous) = previous.as_ref()
        && !previous.body_markdown.is_empty()
    {
        let learning = learn_from_edit(&previous.body_markdown, &payload.body_markdown);
        for rule in learning.rules {
            repo::add_style_rule(&state.pool, &rule, edition.as_str(), "learned", now).await?;
        }
    }

    if let Some(note) = payload
        .feedback_note
        .as_deref()
        .map(str::trim)
        .filter(|note| !note.is_empty())
    {
        repo::add_editorial_feedback(&state.pool, note, edition.as_str(), now).await?;
    }

    let draft = EditorialPostDraft {
        edition_type: edition.as_str().to_owned(),
        edition_date: payload.edition_date,
        headline: payload.headline,
        body_markdown: payload.body_markdown,
        provider: "author".to_owned(),
        quality: Vec::new(),
        market_snapshot: json!({}),
    };
    let saved = repo::save_editorial_post(&state.pool, &draft, now).await?;
    let (explicit, learned) = active_rules(&state, edition.as_str()).await?;
    Ok(Json(editorial_response(
        &saved,
        &explicit,
        &learned,
        Vec::new(),
        json!({}),
        Vec::new(),
    )))
}

pub async fn submit_feedback(
    State(state): State<AppState>,
    Json(payload): Json<FeedbackCreateRequest>,
) -> Result<Json<FeedbackResponse>, AppError> {
    let edition_type = payload.edition_type.trim();
    let edition_type = if edition_type.is_empty() {
        "ALL"
    } else {
        edition_type
    };
    let record = repo::add_editorial_feedback(
        &state.pool,
        &payload.feedback_note,
        edition_type,
        Utc::now(),
    )
    .await?;
    Ok(Json(FeedbackResponse {
        status: "saved",
        feedback_note: record.feedback_note,
    }))
}

pub async fn list_rules(
    State(state): State<AppState>,
    Query(query): Query<RulesQuery>,
) -> Result<Json<StyleRulesResponse>, AppError> {
    let edition_type = query
        .edition_type
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("ALL");
    let rules = repo::list_style_rules(&state.pool, Some(edition_type), 50).await?;
    Ok(Json(StyleRulesResponse {
        rules: rules.into_iter().map(rule_item).collect(),
    }))
}

pub async fn create_rule(
    State(state): State<AppState>,
    Json(payload): Json<CreateStyleRuleRequest>,
) -> Result<(StatusCode, Json<StyleRuleItem>), AppError> {
    let rule = payload.rule.trim();
    if rule.is_empty() {
        return Err(AppError::BadRequest("rule must not be empty".to_owned()));
    }
    let edition_type = match payload.edition_type.trim() {
        "" => "ALL",
        value => value,
    };
    let source = match payload.source.trim() {
        "" => "learned",
        value => value,
    };
    let record = repo::add_style_rule(&state.pool, rule, edition_type, source, Utc::now()).await?;
    Ok((StatusCode::CREATED, Json(rule_item(record))))
}

fn rule_item(rule: crate::domain::models::EditorialStyleRule) -> StyleRuleItem {
    StyleRuleItem {
        id: rule.id,
        rule: rule.rule,
        edition_type: rule.edition_type,
        source: rule.source,
        created_at: rule.created_at.to_rfc3339(),
    }
}

pub async fn delete_rule(
    State(state): State<AppState>,
    Path(rule_id): Path<i64>,
) -> Result<Json<DeleteRuleResponse>, AppError> {
    if !repo::deactivate_style_rule(&state.pool, rule_id).await? {
        return Err(AppError::NotFound("Rule not found.".to_owned()));
    }
    Ok(Json(DeleteRuleResponse {
        status: "deactivated",
        id: rule_id,
    }))
}

pub async fn export_editorial(
    State(state): State<AppState>,
    Query(query): Query<ExportQuery>,
) -> Result<Response, AppError> {
    let edition = edition_value(query.edition_type.as_deref())?;
    let Some(post) = repo::get_latest_editorial_post(&state.pool, &edition).await? else {
        return Err(AppError::NotFound(format!("No {edition} generated yet.")));
    };
    Ok((
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        post.body_markdown,
    )
        .into_response())
}
