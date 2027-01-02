pub mod fetch;
pub mod models;

pub use fetch::{BROWSER_UA, FRANKFURTER, YAHOO_CHART, fetch_quotes, parse_yahoo_quote};
pub use models::{
    ASSETS, Asset, MarketBoard, MarketMood, MoodAsset, Quote, board_for_prompt, market_mood,
};
