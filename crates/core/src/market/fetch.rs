use super::models::{ASSETS, Asset, Quote, round_to};
use crate::config::Settings;
use chrono::{DateTime, SecondsFormat, Utc};
use reqwest::{Client, StatusCode, header};
use serde_json::Value;

pub const YAHOO_CHART: &str = "https://query2.finance.yahoo.com/v8/finance/chart/{symbol}";
pub const FRANKFURTER: &str = "https://api.frankfurter.dev/v1/latest";
pub const BROWSER_UA: &str = concat!(
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 ",
    "(KHTML, like Gecko) Chrome/122.0 Safari/537.36"
);

/// Fetch all currently configured assets, omitting individual upstream failures.
/// An empty vector represents total failure and is handled by the board cache.
pub async fn fetch_quotes(settings: &Settings) -> Vec<Quote> {
    if !settings.market_enabled {
        return Vec::new();
    }

    let builder = Client::builder();
    // The browser Fetch client used on wasm32-unknown-unknown has no request timeout knob.
    #[cfg(not(target_arch = "wasm32"))]
    let builder = builder.timeout(settings.market_timeout);
    let client = match builder.build() {
        Ok(client) => client,
        Err(_) => return Vec::new(),
    };
    let mut quotes = Vec::new();
    for asset in ASSETS.iter().take(settings.market_max_assets) {
        if let Some(quote) = fetch_yahoo(&client, asset).await {
            quotes.push(quote);
        }
    }

    if !quotes.iter().any(|quote| quote.symbol == "USD/BRL")
        && let Some(quote) = fetch_frankfurter_brl(&client).await
    {
        quotes.push(quote);
    }
    quotes
}

async fn fetch_yahoo(client: &Client, asset: &Asset) -> Option<Quote> {
    let response = client
        .get(YAHOO_CHART.replace("{symbol}", asset.yahoo))
        .query(&[("range", "1mo"), ("interval", "1d")])
        .header(header::USER_AGENT, BROWSER_UA)
        .header(header::ACCEPT, "application/json")
        .send()
        .await
        .ok()?;
    if response.status() != StatusCode::OK {
        return None;
    }
    let payload = response.json::<Value>().await.ok()?;
    parse_yahoo_quote(&payload, asset)
}

async fn fetch_frankfurter_brl(client: &Client) -> Option<Quote> {
    let response = client
        .get(FRANKFURTER)
        .query(&[("base", "USD"), ("symbols", "BRL,EUR,JPY,GBP")])
        .send()
        .await
        .ok()?;
    if response.status() != StatusCode::OK {
        return None;
    }
    let payload = response.json::<Value>().await.ok()?;
    let rate = json_number(payload.get("rates")?.get("BRL"))?;
    if rate == 0.0 {
        return None;
    }

    Some(Quote {
        symbol: "USD/BRL".to_owned(),
        label: "Dólar/Real".to_owned(),
        price: Some(round_to(rate, 4)),
        change: None,
        change_pct: None,
        currency: "BRL".to_owned(),
        region: "BR".to_owned(),
        kind: "fx".to_owned(),
        status: "live".to_owned(),
        as_of: python_iso(Utc::now()),
        history: Vec::new(),
    })
}

/// Convert a Yahoo chart response to the public quote shape.
pub fn parse_yahoo_quote(payload: &Value, asset: &Asset) -> Option<Quote> {
    let result = payload.get("chart")?.get("result")?.as_array()?.first()?;
    let meta = result.get("meta").and_then(Value::as_object);

    let mut closes = Vec::new();
    if let Some(indicators) = result
        .get("indicators")
        .and_then(|value| value.get("quote"))
        .and_then(Value::as_array)
    {
        for indicator in indicators {
            if let Some(values) = indicator.get("close").and_then(Value::as_array) {
                closes.extend(values.iter().filter_map(|value| json_number(Some(value))));
            }
        }
    }
    let history = closes.split_off(closes.len().saturating_sub(20));

    let meta_number = |key: &str| json_number(meta.and_then(|values| values.get(key)));
    let mut price = meta_number("regularMarketPrice").or_else(|| history.last().copied())?;
    let mut previous = meta_number("chartPreviousClose")
        .filter(|value| *value != 0.0)
        .or_else(|| meta_number("previousClose"));
    if previous.is_none() && history.len() >= 2 {
        previous = history.get(history.len() - 2).copied();
    }
    let previous = previous.unwrap_or(price);

    let mut change = price - previous;
    let change_pct = if previous == 0.0 {
        0.0
    } else {
        change / previous * 100.0
    };
    if asset.percent_points && price > 20.0 {
        price /= 10.0;
        change /= 10.0;
    }

    let market_time = meta_number("regularMarketTime");
    let as_of = match market_time {
        Some(value) if value != 0.0 => {
            let seconds = value.trunc();
            if seconds < i64::MIN as f64 || seconds > i64::MAX as f64 {
                return None;
            }
            let timestamp = DateTime::<Utc>::from_timestamp(seconds as i64, 0)?;
            python_iso(timestamp)
        }
        _ => python_iso(Utc::now()),
    };
    let currency = meta
        .and_then(|values| values.get("currency"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();

    Some(Quote {
        symbol: asset.symbol.to_owned(),
        label: asset.label.to_owned(),
        price: Some(round_to(price, asset.decimals)),
        change: Some(round_to(change, asset.decimals)),
        change_pct: Some(round_to(change_pct, 2)),
        currency,
        region: asset.region.to_owned(),
        kind: asset.kind.to_owned(),
        status: "live".to_owned(),
        as_of,
        history,
    })
}

fn json_number(value: Option<&Value>) -> Option<f64> {
    let value = value?;
    value.as_f64().or_else(|| {
        value
            .as_str()
            .and_then(|text| text.parse::<f64>().ok())
            .filter(|number| number.is_finite())
    })
}

fn python_iso(timestamp: DateTime<Utc>) -> String {
    if timestamp.timestamp_subsec_nanos() == 0 {
        timestamp.to_rfc3339_opts(SecondsFormat::Secs, false)
    } else {
        timestamp.format("%Y-%m-%dT%H:%M:%S%.6f+00:00").to_string()
    }
}
