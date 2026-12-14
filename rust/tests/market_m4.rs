use chrono::{DateTime, Utc};
use fin_ai_news_pulse::{
    config::Settings,
    db::{
        init_pool,
        repo::{latest_market_snapshot, save_market_snapshot},
    },
    market::{ASSETS, Quote, market_board_with_fetcher, market_mood, parse_yahoo_quote},
};
use serde_json::json;
use std::time::Duration;

fn utc(value: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(value)
        .expect("valid test timestamp")
        .with_timezone(&Utc)
}

fn settings() -> Settings {
    let mut settings = Settings::from_env().expect("test settings must load");
    settings.market_enabled = true;
    settings.market_cache_ttl = Duration::from_secs(60);
    settings.market_max_assets = ASSETS.len();
    settings
}

fn quote(symbol: &str, kind: &str, change_pct: f64) -> Quote {
    Quote {
        symbol: symbol.to_owned(),
        label: format!("{symbol} label"),
        price: Some(100.0),
        change: Some(1.0),
        change_pct: Some(change_pct),
        currency: "USD".to_owned(),
        region: "US".to_owned(),
        kind: kind.to_owned(),
        status: "live".to_owned(),
        as_of: "2026-12-13T12:00:00+00:00".to_owned(),
        history: vec![99.0, 100.0],
    }
}

#[test]
fn yahoo_parser_uses_previous_close_precedence_history_and_tnx_points() {
    let asset = ASSETS
        .iter()
        .find(|asset| asset.symbol == "US 10Y")
        .expect("US 10Y asset");
    let closes: Vec<f64> = (1..=25).map(f64::from).collect();
    let payload = json!({
        "chart": {
            "result": [{
                "meta": {
                    "regularMarketPrice": 42.5,
                    "chartPreviousClose": 40.0,
                    "previousClose": 41.0,
                    "regularMarketTime": 1_704_067_200,
                    "currency": "USD"
                },
                "indicators": {
                    "quote": [{"close": closes}]
                }
            }]
        }
    });

    let quote = parse_yahoo_quote(&payload, asset).expect("valid Yahoo fixture");
    assert_eq!(quote.price, Some(4.25));
    assert_eq!(quote.change, Some(0.25));
    assert_eq!(quote.change_pct, Some(6.25));
    assert_eq!(quote.history.len(), 20);
    assert_eq!(quote.history.first(), Some(&6.0));
    assert_eq!(quote.history.last(), Some(&25.0));
    assert_eq!(quote.as_of, "2024-01-01T00:00:00+00:00");
}

#[test]
fn market_mood_inverts_vix_for_ranking_and_breadth() {
    let mood = market_mood(&[quote("IBOV", "index", 1.0), quote("VIX", "vol", 2.0)]);

    assert_eq!(mood.tone, "Risk-Off");
    assert_eq!(mood.advancers, 1);
    assert_eq!(mood.decliners, 1);
    assert_eq!(mood.avg_change_pct, -0.5);
    assert_eq!(
        mood.best.as_ref().map(|asset| asset.symbol.as_str()),
        Some("IBOV")
    );
    assert_eq!(
        mood.worst.as_ref().map(|asset| asset.symbol.as_str()),
        Some("VIX")
    );
    assert_eq!(mood.live_assets, 2);
}

#[tokio::test]
async fn forced_total_fetch_failure_uses_stale_sqlite_cache_without_overwrite() {
    let pool = init_pool("sqlite::memory:")
        .await
        .expect("in-memory database");
    let cached_quote = quote("IBOV", "index", 1.25);
    let cached_at = utc("2026-01-01T00:00:00Z");
    let payload = json!({
        "quotes": [&cached_quote],
        "mood": market_mood(std::slice::from_ref(&cached_quote)),
    });
    let saved = save_market_snapshot(&pool, &payload, cached_at)
        .await
        .expect("seed market snapshot");
    let original_payload = saved.payload_json.clone();

    let board = market_board_with_fetcher(
        &pool,
        &settings(),
        true,
        utc("2026-12-13T13:00:00Z"),
        || async { Vec::new() },
    )
    .await
    .expect("cache fallback must not surface an upstream error");

    assert_eq!(board.quotes.len(), 1);
    assert_eq!(board.quotes[0].symbol, "IBOV");
    assert_eq!(board.quotes[0].status, "stale");
    assert_eq!(board.quotes[0].price, Some(100.0));
    assert_eq!(board.as_of, cached_quote.as_of);

    let latest = latest_market_snapshot(&pool)
        .await
        .expect("latest snapshot query")
        .expect("original snapshot must remain");
    assert_eq!(latest.id, saved.id);
    assert_eq!(latest.captured_at, cached_at);
    assert_eq!(latest.payload_json, original_payload);
    let (count,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM market_snapshots")
        .fetch_one(&pool)
        .await
        .expect("snapshot count");
    assert_eq!(count, 1);
}
