//! Canonical financial-entity detection with Portuguese/English alias resolution.

use super::{
    models::RegionCode,
    text::{find_word_span, normalize},
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::LazyLock};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EntityKind {
    Equity,
    Index,
    Fx,
    Rate,
    Commodity,
    Crypto,
    Indicator,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Entity {
    pub symbol: &'static str,
    pub label: &'static str,
    pub kind: EntityKind,
    pub region: RegionCode,
    pub weight: f64,
}

const fn equity(
    symbol: &'static str,
    label: &'static str,
    region: RegionCode,
    weight: f64,
) -> Entity {
    Entity {
        symbol,
        label,
        kind: EntityKind::Equity,
        region,
        weight,
    }
}

const fn other(
    symbol: &'static str,
    label: &'static str,
    kind: EntityKind,
    region: RegionCode,
    weight: f64,
) -> Entity {
    Entity {
        symbol,
        label,
        kind,
        region,
        weight,
    }
}

const B3: &[Entity] = &[
    equity("PETR4", "Petrobras PN", RegionCode::Br, 1.35),
    equity("PETR3", "Petrobras ON", RegionCode::Br, 1.2),
    equity("VALE3", "Vale ON", RegionCode::Br, 1.25),
    equity("ITUB4", "Itaú Unibanco PN", RegionCode::Br, 1.3),
    equity("BBAS3", "Banco do Brasil ON", RegionCode::Br, 1.25),
    equity("BBDC4", "Bradesco PN", RegionCode::Br, 1.25),
    equity("B3SA3", "B3 ON", RegionCode::Br, 1.2),
    equity("WEGE3", "WEG ON", RegionCode::Br, 1.1),
    equity("ABEV3", "Ambev ON", RegionCode::Br, 1.1),
    equity("CMIG4", "CMN ON", RegionCode::Br, 1.05),
    equity("MGLU3", "Magalu ON", RegionCode::Br, 1.0),
    equity("RAIL3", "Rumo ON", RegionCode::Br, 0.95),
    equity("SUZB3", "Suzano ON", RegionCode::Br, 1.0),
    equity("VBBR3", "Vibra ON", RegionCode::Br, 0.9),
    equity("ITSA4", "Itaúsa PN", RegionCode::Br, 0.9),
    equity("LREN3", "Lojas Renner ON", RegionCode::Br, 0.95),
    equity("EQTL3", "Equatorial ON", RegionCode::Br, 1.0),
    equity("BBSE3", "BB Seguridade ON", RegionCode::Br, 0.85),
    equity("BRFS3", "BRF ON", RegionCode::Br, 0.9),
    equity("AMER3", "Americanas ON", RegionCode::Br, 0.8),
    equity("PRIO3", "PRIO ON", RegionCode::Br, 1.0),
    equity("CSNA3", "CSN ON", RegionCode::Br, 1.05),
    equity("USIM5", "Usiminas PN", RegionCode::Br, 0.9),
    equity("JBSS3", "JBS ON", RegionCode::Br, 0.95),
    equity("RADL3", "Randon ON", RegionCode::Br, 0.8),
    equity("ELET3", "Eletrobras ON", RegionCode::Br, 1.05),
    equity("ENEV3", "Enel ON", RegionCode::Br, 1.0),
    equity("TOTS3", "Totvs ON", RegionCode::Br, 1.05),
    equity("CPLE6", "CPLE Energia PN", RegionCode::Br, 0.85),
    equity("KLBN11", "Kalunga PN", RegionCode::Br, 0.8),
    equity("SANB11", "Santander PN", RegionCode::Br, 1.1),
    equity("CASH3", "Cash3 ON", RegionCode::Br, 0.8),
    equity("NTCO3", "Natura ON", RegionCode::Br, 0.85),
    equity("LWSA3", "LWSA ON", RegionCode::Br, 0.95),
    equity("PCC3", " PCC ON", RegionCode::Br, 0.7),
    equity("EMBR3", "Embraer ON", RegionCode::Br, 1.05),
    equity("MRVE3", "Marfrig ON", RegionCode::Br, 0.85),
    equity("YDUQ3", "Yduqs ON", RegionCode::Br, 0.8),
    equity("MRFG3", "MRF ON", RegionCode::Br, 0.85),
    equity("CYRE3", "Cyrela ON", RegionCode::Br, 0.85),
    equity("COGN3", "Cogna ON", RegionCode::Br, 0.85),
    equity("ITEC3", "Itaucasa ON", RegionCode::Br, 0.75),
    equity("HAPV3", "Hapvida ON", RegionCode::Br, 0.85),
    equity("AZUL4", "Azul ON", RegionCode::Br, 0.85),
    equity("GOLL4", "Gol ON", RegionCode::Br, 0.8),
    equity("CVCB3", "CVC ON", RegionCode::Br, 0.85),
    equity("BHIA3", "BHI ON", RegionCode::Br, 0.9),
    equity("SOZB3", "Cosan ON", RegionCode::Br, 0.95),
    equity("BPAC11", "BP AC Corp PN", RegionCode::Br, 0.95),
    equity("VTR", "VTR ON", RegionCode::Br, 0.75),
    equity("EGIE3", "Engie Brasil ON", RegionCode::Br, 0.85),
    equity("BRAP3", "BR Distribuidora ON", RegionCode::Br, 0.8),
    equity("RENT3", "Localiza ON", RegionCode::Br, 0.95),
    equity("MOVI3", "Movi ON", RegionCode::Br, 0.8),
    equity("IRBR3", "IRB ON", RegionCode::Br, 0.75),
    equity("JHSF3", "JHSF ON", RegionCode::Br, 0.7),
    equity("PSSA3", "Pontofrio ON", RegionCode::Br, 0.75),
    equity("ARZZ3", "Arezzo ON", RegionCode::Br, 0.7),
    equity("TAEE11", "Taesa UN", RegionCode::Br, 0.7),
    equity("SAPR3", "Saporo ON", RegionCode::Br, 0.6),
];

const GLOBAL: &[Entity] = &[
    equity("NVDA", "NVIDIA", RegionCode::Us, 1.35),
    equity("MSFT", "Microsoft", RegionCode::Us, 1.25),
    equity("AAPL", "Apple", RegionCode::Us, 1.15),
    equity("GOOGL", "Alphabet", RegionCode::Us, 1.15),
    equity("AMZN", "Amazon", RegionCode::Us, 1.15),
    equity("META", "Meta Platforms", RegionCode::Us, 1.1),
    equity("TSLA", "Tesla", RegionCode::Us, 1.15),
    equity("AMD", "AMD", RegionCode::Us, 1.15),
    equity("INTC", "Intel", RegionCode::Us, 1.0),
    equity("AVGO", "Broadcom", RegionCode::Us, 1.1),
    equity("TSM", "TSMC", RegionCode::Us, 1.15),
    equity("ASML", "ASML", RegionCode::Us, 1.05),
    equity("MU", "Micron", RegionCode::Us, 1.05),
    equity("ORCL", "Oracle", RegionCode::Us, 1.05),
    equity("CRM", "Salesforce", RegionCode::Us, 0.95),
    equity("NFLX", "Netflix", RegionCode::Us, 0.95),
    equity("JPM", "JPMorgan", RegionCode::Us, 1.05),
    equity("BAC", "Bank of America", RegionCode::Us, 0.95),
    equity("GS", "Goldman Sachs", RegionCode::Us, 1.0),
    equity("V", "Visa", RegionCode::Us, 0.95),
    equity("MA", "Mastercard", RegionCode::Us, 0.95),
    equity("XOM", "Exxon", RegionCode::Us, 0.9),
    equity("CVX", "Chevron", RegionCode::Us, 0.9),
    equity("KO", "Coca-Cola", RegionCode::Us, 0.8),
    equity("WMT", "Walmart", RegionCode::Us, 0.85),
    equity("COST", "Costco", RegionCode::Us, 0.85),
    equity("BABA", "Alibaba", RegionCode::Us, 0.9),
    equity("NIO", "NIO", RegionCode::Us, 0.8),
    equity("BIDU", "Baidu", RegionCode::Us, 0.8),
    equity("TCEHY", "Tencent ADR", RegionCode::Us, 0.85),
    equity("PBR", "Petrobras ADR", RegionCode::Us, 1.05),
    equity("VALE", "Vale ADR", RegionCode::Us, 1.0),
    equity("ITUB", "Itau Unibanco ADR", RegionCode::Us, 0.95),
    equity("BBD", "Bradesco ADR", RegionCode::Us, 0.95),
    equity("EWZ", "iShares MSCI Brazil ETF", RegionCode::Us, 1.0),
    equity("SHOP", "Shopify", RegionCode::Us, 0.8),
    equity("UBER", "Uber", RegionCode::Us, 0.85),
    equity("PLTR", "Palantir", RegionCode::Us, 0.85),
    equity("ARM", "Arm Holdings", RegionCode::Us, 0.9),
    equity("SMCI", "Super Micro", RegionCode::Us, 0.8),
    equity("DELL", "Dell", RegionCode::Us, 0.75),
    equity("ANET", "Arista Networks", RegionCode::Us, 0.8),
    equity("SNOW", "Snowflake", RegionCode::Us, 0.75),
    equity("CRWD", "CrowdStrike", RegionCode::Us, 0.75),
    equity("PANW", "Palo Alto Networks", RegionCode::Us, 0.8),
];

const OTHERS: &[Entity] = &[
    other("IBOV", "Ibovespa", EntityKind::Index, RegionCode::Br, 1.4),
    other(
        "IBOV11",
        "Ibovespa 11",
        EntityKind::Index,
        RegionCode::Br,
        1.0,
    ),
    other("S&P 500", "S&P 500", EntityKind::Index, RegionCode::Us, 1.2),
    other(
        "NASDAQ",
        "Nasdaq Composite",
        EntityKind::Index,
        RegionCode::Us,
        1.15,
    ),
    other(
        "DOW JONES",
        "Dow Jones",
        EntityKind::Index,
        RegionCode::Us,
        1.05,
    ),
    other("VIX", "VIX", EntityKind::Index, RegionCode::Us, 1.15),
    other(
        "NIKKEI",
        "Nikkei 225",
        EntityKind::Index,
        RegionCode::Global,
        1.0,
    ),
    other(
        "STOXX 50",
        "Euro Stoxx 50",
        EntityKind::Index,
        RegionCode::Global,
        1.0,
    ),
    other(
        "USD/BRL",
        "Dólar/Real",
        EntityKind::Fx,
        RegionCode::Br,
        1.35,
    ),
    other(
        "EUR/USD",
        "Euro/Dólar",
        EntityKind::Fx,
        RegionCode::Global,
        0.95,
    ),
    other(
        "USD/JPY",
        "Dólar/Iene",
        EntityKind::Fx,
        RegionCode::Global,
        0.9,
    ),
    other(
        "DXY",
        "Índice do Dólar",
        EntityKind::Fx,
        RegionCode::Us,
        1.15,
    ),
    other(
        "SELIC",
        "Taxa Selic",
        EntityKind::Rate,
        RegionCode::Br,
        1.45,
    ),
    other("CDI", "CDI", EntityKind::Rate, RegionCode::Br, 1.2),
    other("IPCA", "IPCA", EntityKind::Rate, RegionCode::Br, 1.3),
    other("IGP-M", "IGP-M", EntityKind::Rate, RegionCode::Br, 1.15),
    other("DI", "Curve DI", EntityKind::Rate, RegionCode::Br, 1.3),
    other("DI1F11", "DI 1 ano", EntityKind::Rate, RegionCode::Br, 1.1),
    other(
        "US 10Y",
        "Treasury 10 anos",
        EntityKind::Rate,
        RegionCode::Us,
        1.2,
    ),
    other(
        "US 2Y",
        "Treasury 2 anos",
        EntityKind::Rate,
        RegionCode::Us,
        1.1,
    ),
    other(
        "FED",
        "Federal Reserve",
        EntityKind::Rate,
        RegionCode::Us,
        1.25,
    ),
    other("FOMC", "FOMC", EntityKind::Rate, RegionCode::Us, 1.2),
    other(
        "GOLD",
        "Ouro",
        EntityKind::Commodity,
        RegionCode::Global,
        1.05,
    ),
    other(
        "OIL",
        "Petróleo Brent/WTI",
        EntityKind::Commodity,
        RegionCode::Global,
        1.1,
    ),
    other(
        "SOYBEAN",
        "Soja",
        EntityKind::Commodity,
        RegionCode::Br,
        1.0,
    ),
    other("COFFEE", "Café", EntityKind::Commodity, RegionCode::Br, 0.9),
    other(
        "BTC",
        "Bitcoin",
        EntityKind::Crypto,
        RegionCode::Global,
        1.0,
    ),
    other(
        "ETH",
        "Ethereum",
        EntityKind::Crypto,
        RegionCode::Global,
        0.9,
    ),
    other("PIB", "PIB", EntityKind::Indicator, RegionCode::Br, 1.25),
    other("GDP", "GDP", EntityKind::Indicator, RegionCode::Global, 1.1),
    other(
        "CPI",
        "CPI",
        EntityKind::Indicator,
        RegionCode::Global,
        1.15,
    ),
    other(
        "PCE",
        "Core PCE",
        EntityKind::Indicator,
        RegionCode::Us,
        1.1,
    ),
    other(
        "PAYROLLS",
        "Payrolls EUA",
        EntityKind::Indicator,
        RegionCode::Us,
        1.0,
    ),
    other(
        "PMIs",
        "PMI industrial",
        EntityKind::Indicator,
        RegionCode::Global,
        1.0,
    ),
    other(
        "TARIFF",
        "Tarifa comercial",
        EntityKind::Indicator,
        RegionCode::Global,
        1.05,
    ),
];

pub static UNIVERSE: LazyLock<BTreeMap<&'static str, Entity>> = LazyLock::new(|| {
    B3.iter()
        .chain(GLOBAL)
        .chain(OTHERS)
        .map(|entity| (entity.symbol, *entity))
        .collect()
});

static B3_SYMBOLS: LazyLock<std::collections::BTreeSet<&'static str>> =
    LazyLock::new(|| B3.iter().map(|entity| entity.symbol).collect());
static GLOBAL_EQUITY_SYMBOLS: LazyLock<std::collections::BTreeSet<&'static str>> =
    LazyLock::new(|| GLOBAL.iter().map(|entity| entity.symbol).collect());

const ALIASES: &[(&str, &str)] = &[
    ("petrobras", "PETR4"),
    ("petrobras on", "PETR4"),
    ("petrobras pn", "PETR4"),
    ("vale", "VALE3"),
    ("itau", "ITUB4"),
    ("itaú", "ITUB4"),
    ("itau unibanco", "ITUB4"),
    ("bradesco", "BBDC4"),
    ("banco do brasil", "BBAS3"),
    ("bb", "BBAS3"),
    ("b3", "B3SA3"),
    ("weg", "WEGE3"),
    ("ambev", "ABEV3"),
    ("cmn", "CMIG4"),
    ("magalu", "MGLU3"),
    ("magazine luiza", "MGLU3"),
    ("rumo", "RAIL3"),
    ("suzano", "SUZB3"),
    ("vibra", "VBBR3"),
    ("itausa", "ITSA4"),
    ("renner", "LREN3"),
    ("equatorial", "EQTL3"),
    ("ambipar", "AMER3"),
    ("prio", "PRIO3"),
    ("csn", "CSNA3"),
    ("usiminas", "USIM5"),
    ("jbs", "JBSS3"),
    ("randon", "RADL3"),
    ("eletrobras", "ELET3"),
    ("enel", "ENEV3"),
    ("totvs", "TOTS3"),
    ("kalunga", "KLBN11"),
    ("santander", "SANB11"),
    ("localiza", "RENT3"),
    ("movii", "MOVI3"),
    ("irb", "IRBR3"),
    ("jhsf", "JHSF3"),
    ("pontofrio", "PSSA3"),
    ("arezzo", "ARZZ3"),
    ("engie", "EGIE3"),
    ("copom", "SELIC"),
    ("banco central", "SELIC"),
    ("bcb", "SELIC"),
    ("stf", "DXY"),
    ("plano real", "DXY"),
    ("nvidia", "NVDA"),
    ("microsoft", "MSFT"),
    ("apple", "AAPL"),
    ("alphabet", "GOOGL"),
    ("google", "GOOGL"),
    ("amazon", "AMZN"),
    ("meta platforms", "META"),
    ("facebook", "META"),
    ("tesla", "TSLA"),
    ("broadcom", "AVGO"),
    ("tsmc", "TSM"),
    ("asml", "ASML"),
    ("micron", "MU"),
    ("oracle", "ORCL"),
    ("salesforce", "CRM"),
    ("netflix", "NFLX"),
    ("jpmorgan", "JPM"),
    ("goldman sachs", "GS"),
    ("visa", "V"),
    ("mastercard", "MA"),
    ("exxon", "XOM"),
    ("chevron", "CVX"),
    ("alibaba", "BABA"),
    ("nio", "NIO"),
    ("baidu", "BIDU"),
    ("tencent", "TCEHY"),
    ("shopify", "SHOP"),
    ("uber", "UBER"),
    ("palantir", "PLTR"),
    ("arm holdings", "ARM"),
    ("supermicro", "SMCI"),
    ("openai", "OPENAI"),
    ("anthropic", "ANTHROPIC"),
    ("deepseek", "DEEPSEEK"),
    ("gemini", "GEMINI"),
    ("claude", "CLAUDE"),
    ("gpt", "OPENAI"),
    ("chatgpt", "OPENAI"),
    ("xai", "XAI"),
    ("mistral", "MISTRAL"),
    ("federal reserve", "FED"),
    ("fomc", "FOMC"),
    ("treasury", "US 10Y"),
    ("treasuries", "US 10Y"),
    ("juros dos eua", "US 10Y"),
    ("ibovespa", "IBOV"),
    ("indice bovespa", "IBOV"),
    ("bovespa", "IBOV"),
    ("s&p 500", "S&P 500"),
    ("sp500", "S&P 500"),
    ("nasdaq", "NASDAQ"),
    ("dow jones", "DOW JONES"),
    ("vix", "VIX"),
    ("nikkei", "NIKKEI"),
    ("euro stoxx", "STOXX 50"),
    ("stoxx", "STOXX 50"),
    ("indice do dolar", "DXY"),
    ("dxy", "DXY"),
    ("ipca", "IPCA"),
    ("igp-m", "IGP-M"),
    ("igpm", "IGP-M"),
    ("cdi", "CDI"),
    ("curva di", "DI"),
    ("di futuro", "DI"),
    ("pib", "PIB"),
    ("petroleo", "OIL"),
    ("oleo", "OIL"),
    ("brent", "OIL"),
    ("ouro", "GOLD"),
    ("bitcoin", "BTC"),
    ("ethereum", "ETH"),
    ("payroll", "PAYROLLS"),
    ("payrolls", "PAYROLLS"),
    ("cpi", "CPI"),
    ("core pce", "PCE"),
    ("pmi", "PMIs"),
    ("tarifa", "TARIFF"),
    ("tarifas", "TARIFF"),
    ("dolar", "USD/BRL"),
    ("dólar", "USD/BRL"),
    ("real", "USD/BRL"),
    ("euro", "EUR/USD"),
    ("iene", "USD/JPY"),
];

static NORMALIZED_ALIASES: LazyLock<Vec<(String, &'static str)>> = LazyLock::new(|| {
    ALIASES
        .iter()
        .map(|(alias, symbol)| (normalize(alias), *symbol))
        .collect()
});

const NON_TICKERS: &[(&str, &str)] = &[
    ("OPENAI", "Openai"),
    ("ANTHROPIC", "Anthropic"),
    ("DEEPSEEK", "Deepseek"),
    ("GEMINI", "Gemini"),
    ("CLAUDE", "Claude"),
    ("XAI", "Xai"),
    ("MISTRAL", "Mistral"),
];

fn non_ticker_entity(symbol: &str) -> Option<Entity> {
    NON_TICKERS
        .iter()
        .find(|(candidate, _)| *candidate == symbol)
        .map(|(symbol, label)| Entity {
            symbol,
            label,
            kind: EntityKind::Indicator,
            region: RegionCode::Global,
            weight: 1.05,
        })
}

fn has_b3_ticker_shape(token: &str) -> bool {
    let bytes = token.as_bytes();
    (bytes.len() == 5 || bytes.len() == 6)
        && bytes[..4].iter().all(u8::is_ascii_uppercase)
        && bytes[4..].iter().all(u8::is_ascii_digit)
}

fn has_us_ticker_shape(token: &str) -> bool {
    (2..=5).contains(&token.len()) && token.bytes().all(|byte| byte.is_ascii_uppercase())
}

#[must_use]
pub fn entity_for_symbol(symbol: &str) -> Option<Entity> {
    UNIVERSE
        .get(symbol)
        .copied()
        .or_else(|| non_ticker_entity(symbol))
}

fn insert_found(found: &mut BTreeMap<&'static str, Entity>, symbol: &str) {
    if let Some(entity) = entity_for_symbol(symbol) {
        found.entry(entity.symbol).or_insert(entity);
    }
}

/// Detect entities, de-duplicate aliases to their canonical symbol, and rank by
/// relevance weight and then symbol. Explicit B3/US ticker matching is uppercase,
/// while friendly aliases are case- and accent-insensitive.
#[must_use]
pub fn detect_entities(text: &str, limit: usize) -> Vec<Entity> {
    if text.is_empty() {
        return Vec::new();
    }
    let mut found = BTreeMap::new();
    for token in text.split(|character: char| !(character.is_alphanumeric() || character == '_')) {
        if has_b3_ticker_shape(token) && B3_SYMBOLS.contains(token) {
            insert_found(&mut found, token);
        }
        if has_us_ticker_shape(token) && GLOBAL_EQUITY_SYMBOLS.contains(token) {
            insert_found(&mut found, token);
        }
    }
    let normalized = normalize(text);
    for (alias, symbol) in NORMALIZED_ALIASES.iter() {
        if !alias.is_empty() && find_word_span(&normalized, alias, 0, true).is_some() {
            insert_found(&mut found, symbol);
        }
    }
    let mut ranked: Vec<_> = found.into_values().collect();
    ranked.sort_by(|left, right| {
        right
            .weight
            .total_cmp(&left.weight)
            .then_with(|| left.symbol.cmp(right.symbol))
    });
    ranked.truncate(limit);
    ranked
}

#[must_use]
pub fn entity_symbols(text: &str, limit: usize) -> Vec<String> {
    detect_entities(text, limit)
        .into_iter()
        .map(|entity| entity.symbol.to_owned())
        .collect()
}

#[must_use]
pub fn symbols_to_entities<S: AsRef<str>>(symbols: &[S]) -> Vec<Entity> {
    symbols
        .iter()
        .filter_map(|symbol| entity_for_symbol(symbol.as_ref()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aliases_and_explicit_tickers_share_one_canonical_symbol() {
        let detected = detect_entities("PETR4 e Petrobras publicam resultados com Vale e Itaú", 8);
        let symbols: Vec<_> = detected.iter().map(|entity| entity.symbol).collect();
        assert_eq!(
            symbols.iter().filter(|symbol| **symbol == "PETR4").count(),
            1
        );
        assert!(symbols.contains(&"VALE3"));
        assert!(symbols.contains(&"ITUB4"));
        assert_eq!(detected[0].symbol, "PETR4");
    }

    #[test]
    fn matching_does_not_extract_aliases_inside_words() {
        assert!(entity_symbols("A VALE3 e a Vale recuam", 8).contains(&"VALE3".to_owned()));
        assert!(!entity_symbols("A valeta foi inaugurada", 8).contains(&"VALE3".to_owned()));
        assert!(!entity_symbols("petr4 em letras minusculas", 8).contains(&"PETR4".to_owned()));
    }

    #[test]
    fn macro_and_non_ticker_entities_resolve_to_domain_objects() {
        let symbols = entity_symbols("Copom, IPCA, dólar, Bitcoin e OpenAI", 8);
        for expected in ["SELIC", "IPCA", "USD/BRL", "BTC", "OPENAI"] {
            assert!(
                symbols.contains(&expected.to_owned()),
                "missing {expected}: {symbols:?}"
            );
        }
        let restored = symbols_to_entities(&symbols);
        assert_eq!(restored.len(), symbols.len());
        assert_eq!(
            entity_for_symbol("SELIC").map(|entity| entity.kind),
            Some(EntityKind::Rate)
        );
    }
}
