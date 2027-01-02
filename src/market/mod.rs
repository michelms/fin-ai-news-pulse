pub mod board;
pub use fin_ai_news_pulse_core::market::{
    ASSETS, Asset, BROWSER_UA, FRANKFURTER, MarketBoard, MarketMood, MoodAsset, Quote, YAHOO_CHART,
    board_for_prompt, fetch, fetch_quotes, market_mood, models, parse_yahoo_quote,
};

pub use board::{market_board, market_board_with_fetcher};
