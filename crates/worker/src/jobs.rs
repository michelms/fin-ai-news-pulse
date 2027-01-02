//! Worker runtime settings and on-demand editorial generation.

use chrono::{DateTime, Utc};
use fin_ai_news_pulse_core::{
    ai::{
        editorial::{EditionType, generate_editorial_post},
        llm::LlmClient,
    },
    config::{ConfigError, Settings},
    dto::EditorialResponse,
};
use worker::{Env, Result};

use crate::store;

pub(crate) fn env_value(env: &Env, name: &str) -> Option<String> {
    env.var(name)
        .ok()
        .map(|value| value.to_string())
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

/// Build settings from Cloudflare `[vars]` and secrets.
///
/// Secrets such as `GEMINI_API_KEY` are read through the Worker environment;
/// there are no hardcoded credentials. A missing LLM credential degrades to
/// the deterministic offline editorial renderer instead of failing requests.
pub fn settings(env: &Env) -> Result<Settings> {
    match Settings::from_lookup(|name| env_value(env, name)) {
        Ok(settings) => Ok(settings),
        Err(ConfigError::MissingCredential { provider, variable }) => {
            worker::console_warn!(
                "{provider} provider selected but {variable} is not configured; using the offline editorial renderer"
            );
            Settings::from_lookup(|name| {
                if name == "LLM_PROVIDER" {
                    Some("none".to_owned())
                } else {
                    env_value(env, name)
                }
            })
            .map_err(|error| worker::Error::from(error.to_string()))
        }
        Err(error) => Err(worker::Error::from(error.to_string())),
    }
}

fn tail(items: &[String], limit: usize) -> Vec<String> {
    items.iter().rev().take(limit).rev().cloned().collect()
}

/// Generate and persist one Morning Call or Closing Bell edition in D1.
pub async fn generate_edition(
    env: &Env,
    edition: EditionType,
    use_market: bool,
    now: DateTime<Utc>,
) -> Result<EditorialResponse> {
    let settings = settings(env)?;
    let db = env.d1("DB")?;

    let articles = store::query_feed(
        &db,
        &store::FeedFilters {
            limit: 60,
            ..store::FeedFilters::default()
        },
        now,
    )
    .await?;

    let mut feedback = store::list_editorial_feedback(&db, 25).await?;
    feedback.reverse();
    let mut learned_records = store::list_style_rules(&db, Some(edition.as_str()), 20).await?;
    learned_records.reverse();
    let learned: Vec<String> = learned_records.into_iter().map(|rule| rule.rule).collect();

    let quotes = if use_market {
        store::latest_market_snapshot(&db)
            .await?
            .map_or_else(Vec::new, |(_, quotes)| quotes)
    } else {
        Vec::new()
    };

    let client = LlmClient::new(&settings);
    let draft = generate_editorial_post(
        &client, edition, &articles, &feedback, &quotes, &learned, now,
    )
    .await;
    let saved = store::save_editorial_post(&db, &draft.to_post_draft(), now).await?;

    Ok(EditorialResponse {
        id: saved.id,
        edition_type: saved.edition_type,
        edition_date: saved.edition_date,
        headline: saved.headline,
        body_markdown: saved.body_markdown,
        feedback_rules: tail(&feedback, 12),
        learned_rules: tail(&learned, 12),
        provider: saved.provider,
        quality_issues: draft.quality_issues,
        market_snapshot: draft.market_snapshot,
        sections: draft.sections,
        version: saved.version.max(1),
        updated_at: saved.updated_at.to_rfc3339(),
    })
}
