use super::{
    fetch::fetch_quotes,
    models::{ASSETS, MarketBoard, Quote, market_mood},
};
use crate::{
    config::Settings,
    db::{
        DbError,
        repo::{latest_market_snapshot, save_market_snapshot},
    },
};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use sqlx::SqlitePool;
use std::{future::Future, time::Duration};

#[derive(Deserialize)]
struct CachedPayload {
    #[serde(default)]
    quotes: Vec<Quote>,
}

/// Resolve the board through Yahoo/Frankfurter and the SQLite snapshot cache.
/// Upstream failures are represented by stale or unavailable quotes, not errors.
pub async fn market_board(
    pool: &SqlitePool,
    settings: &Settings,
    force: bool,
) -> Result<MarketBoard, DbError> {
    market_board_with_fetcher(pool, settings, force, Utc::now(), || fetch_quotes(settings)).await
}

/// Resolve a board with an injected live fetch operation.
///
/// The fetcher returns only successfully fetched quotes. Returning an empty
/// vector simulates total upstream failure and exercises the same stale-cache
/// behavior as network errors, timeouts, and rate limits.
pub async fn market_board_with_fetcher<F, Fut>(
    pool: &SqlitePool,
    settings: &Settings,
    force: bool,
    now_utc: DateTime<Utc>,
    fetch: F,
) -> Result<MarketBoard, DbError>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Vec<Quote>>,
{
    if !settings.market_enabled {
        return Ok(MarketBoard::from_quotes(Vec::new()));
    }

    let cached = match latest_market_snapshot(pool).await? {
        Some(snapshot) => {
            let payload: CachedPayload =
                serde_json::from_str(&snapshot.payload_json).map_err(|source| {
                    DbError::InvalidJson {
                        field: "payload_json",
                        source,
                    }
                })?;
            Some((snapshot.captured_at, payload.quotes))
        }
        None => None,
    };

    if !force
        && let Some((captured_at, quotes)) = &cached
        && cache_is_fresh(now_utc, *captured_at, settings.market_cache_ttl)
    {
        return Ok(MarketBoard::from_quotes(quotes.clone()));
    }

    let quotes = fetch().await;
    if !quotes.is_empty() {
        let mood = market_mood(&quotes);
        let payload = serde_json::json!({
            "quotes": &quotes,
            "mood": &mood,
        });
        save_market_snapshot(pool, &payload, now_utc).await?;
        let as_of = mood.as_of.clone();
        return Ok(MarketBoard {
            quotes,
            mood,
            as_of,
        });
    }

    if let Some((_, mut quotes)) = cached
        && !quotes.is_empty()
    {
        for quote in &mut quotes {
            quote.status = "stale".to_owned();
        }
        return Ok(MarketBoard::from_quotes(quotes));
    }

    Ok(MarketBoard::from_quotes(
        ASSETS
            .iter()
            .take(settings.market_max_assets)
            .map(Quote::unavailable)
            .collect(),
    ))
}

fn cache_is_fresh(now: DateTime<Utc>, captured_at: DateTime<Utc>, ttl: Duration) -> bool {
    chrono::Duration::from_std(ttl).is_ok_and(|ttl| now.signed_duration_since(captured_at) < ttl)
}
