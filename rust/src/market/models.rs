use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Asset {
    pub symbol: &'static str,
    pub label: &'static str,
    pub yahoo: &'static str,
    pub region: &'static str,
    pub kind: &'static str,
    pub decimals: u8,
    pub percent_points: bool,
    pub inverted: bool,
}

impl Asset {
    const fn new(
        symbol: &'static str,
        label: &'static str,
        yahoo: &'static str,
        region: &'static str,
        kind: &'static str,
    ) -> Self {
        Self {
            symbol,
            label,
            yahoo,
            region,
            kind,
            decimals: 2,
            percent_points: false,
            inverted: false,
        }
    }

    const fn percent_points(mut self) -> Self {
        self.percent_points = true;
        self
    }

    const fn inverted(mut self) -> Self {
        self.inverted = true;
        self
    }
}

pub static ASSETS: [Asset; 12] = [
    Asset::new("IBOV", "Ibovespa", "^BVSP", "BR", "index"),
    Asset::new("USD/BRL", "Dólar/Real", "USDBRL=X", "BR", "fx"),
    Asset::new("S&P 500", "S&P 500", "^GSPC", "US", "index"),
    Asset::new("NASDAQ", "Nasdaq", "^IXIC", "US", "index"),
    Asset::new("VIX", "VIX", "^VIX", "US", "vol").inverted(),
    Asset::new("US 10Y", "Treasury 10 anos", "^TNX", "US", "rate").percent_points(),
    Asset::new("GOLD", "Ouro", "GC=F", "GLOBAL", "commodity"),
    Asset::new("OIL", "Petróleo WTI", "CL=F", "GLOBAL", "commodity"),
    Asset::new("BTC", "Bitcoin", "BTC-USD", "GLOBAL", "crypto"),
    Asset::new("EWZ", "ETF Brasil", "EWZ", "US", "index"),
    Asset::new("NIKKEI", "Nikkei 225", "^N225", "GLOBAL", "index"),
    Asset::new("STOXX 50", "Euro Stoxx 50", "^STOXX50E", "GLOBAL", "index"),
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Quote {
    #[serde(default)]
    pub symbol: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub price: Option<f64>,
    #[serde(default)]
    pub change: Option<f64>,
    #[serde(default)]
    pub change_pct: Option<f64>,
    #[serde(default)]
    pub currency: String,
    #[serde(default = "default_region")]
    pub region: String,
    #[serde(default = "default_kind")]
    pub kind: String,
    #[serde(default = "default_status")]
    pub status: String,
    #[serde(default)]
    pub as_of: String,
    #[serde(default)]
    pub history: Vec<f64>,
}

impl Quote {
    #[must_use]
    pub fn unavailable(asset: &Asset) -> Self {
        Self {
            symbol: asset.symbol.to_owned(),
            label: asset.label.to_owned(),
            price: None,
            change: None,
            change_pct: None,
            currency: String::new(),
            region: asset.region.to_owned(),
            kind: asset.kind.to_owned(),
            status: "unavailable".to_owned(),
            as_of: String::new(),
            history: Vec::new(),
        }
    }
}

fn default_region() -> String {
    "GLOBAL".to_owned()
}

fn default_kind() -> String {
    "index".to_owned()
}

fn default_status() -> String {
    "live".to_owned()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MoodAsset {
    pub symbol: String,
    pub label: String,
    pub change_pct: Option<f64>,
}

impl From<&Quote> for MoodAsset {
    fn from(quote: &Quote) -> Self {
        Self {
            symbol: quote.symbol.clone(),
            label: quote.label.clone(),
            change_pct: quote.change_pct,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MarketMood {
    pub tone: String,
    pub tone_score: f64,
    pub advancers: usize,
    pub decliners: usize,
    pub avg_change_pct: f64,
    pub best: Option<MoodAsset>,
    pub worst: Option<MoodAsset>,
    pub as_of: String,
    pub live_assets: usize,
}

impl MarketMood {
    #[must_use]
    pub fn empty() -> Self {
        Self {
            tone: "Sem dados".to_owned(),
            tone_score: 0.0,
            advancers: 0,
            decliners: 0,
            avg_change_pct: 0.0,
            best: None,
            worst: None,
            as_of: String::new(),
            live_assets: 0,
        }
    }
}

impl Default for MarketMood {
    fn default() -> Self {
        Self::empty()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MarketBoard {
    pub quotes: Vec<Quote>,
    pub mood: MarketMood,
    pub as_of: String,
}

impl MarketBoard {
    #[must_use]
    pub fn from_quotes(quotes: Vec<Quote>) -> Self {
        let mood = market_mood(&quotes);
        let as_of = mood.as_of.clone();
        Self {
            quotes,
            mood,
            as_of,
        }
    }
}

#[must_use]
pub fn market_mood(quotes: &[Quote]) -> MarketMood {
    let mut priced: Vec<&Quote> = quotes
        .iter()
        .filter(|quote| quote.price.is_some() && quote.change_pct.is_some())
        .collect();
    if priced.is_empty() {
        return MarketMood::empty();
    }

    priced.sort_by(|left, right| signed_change(left).total_cmp(&signed_change(right)));
    let (Some(worst), Some(best)) = (priced.first(), priced.last()) else {
        return MarketMood::empty();
    };

    let signed: Vec<f64> = priced.iter().map(|quote| signed_change(quote)).collect();
    let advancers = signed.iter().filter(|value| **value > 0.0).count();
    let decliners = signed.iter().filter(|value| **value < 0.0).count();
    let average = signed.iter().sum::<f64>() / signed.len() as f64;
    let score = (average / 1.5).clamp(-1.0, 1.0);
    let tone = if score > 0.25 {
        "Risk-On"
    } else if score < -0.25 {
        "Risk-Off"
    } else {
        "Neutro"
    };
    let as_of = priced
        .iter()
        .map(|quote| quote.as_of.as_str())
        .max()
        .unwrap_or_default()
        .to_owned();

    MarketMood {
        tone: tone.to_owned(),
        tone_score: round_to(score, 3),
        advancers,
        decliners,
        avg_change_pct: round_to(average, 3),
        best: Some(MoodAsset::from(*best)),
        worst: Some(MoodAsset::from(*worst)),
        as_of,
        live_assets: priced.len(),
    }
}

fn signed_change(quote: &Quote) -> f64 {
    let change = quote.change_pct.unwrap_or(0.0);
    if quote.kind == "vol" { -change } else { change }
}

pub(crate) fn round_to(value: f64, decimals: u8) -> f64 {
    let factor = 10_f64.powi(i32::from(decimals));
    (value * factor).round() / factor
}

#[must_use]
pub fn board_for_prompt(quotes: &[Quote]) -> String {
    if quotes.is_empty() {
        return "(dados de mercado indisponiveis)".to_owned();
    }

    let mut lines = Vec::new();
    for quote in quotes {
        let Some(price) = quote.price else {
            continue;
        };
        let change = quote
            .change_pct
            .map_or_else(|| "n/d".to_owned(), |value| format!("{value:+.2}%"));
        lines.push(format!(
            "- {} ({}): {} | {}",
            quote.symbol, quote.label, price, change
        ));
    }
    if lines.is_empty() {
        return "(dados de mercado indisponiveis)".to_owned();
    }

    let mood = market_mood(quotes);
    format!(
        "Tom de mercado: {} (média {:+.2}%, {} em alta / {} em baixa)\n{}",
        mood.tone,
        mood.avg_change_pct,
        mood.advancers,
        mood.decliners,
        lines.join("\n")
    )
}
