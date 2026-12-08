"""Financial entity universe and detection.

Covers the assets a Brazilian macro/tech investor actually trades: B3 equities and
their US ADRs, global index proxies, FX, commodities, crypto and macro indicators.
Detection combines explicit symbol matching with a Portuguese/English alias table
(\"Petrobras\" -> PETR4), so the signal survives headlines that never print a ticker.
"""

from __future__ import annotations

import re
from dataclasses import dataclass
from typing import Literal

from src.core.text import normalize

EntityKind = Literal["equity", "index", "fx", "rate", "commodity", "crypto", "indicator"]
EntityRegion = Literal["BR", "US", "GLOBAL"]


@dataclass(frozen=True)
class Entity:
    symbol: str
    label: str
    kind: EntityKind
    region: EntityRegion
    weight: float = 1.0  # relevance weight used by the impact model


def _e(symbol: str, label: str, kind: EntityKind, region: EntityRegion, weight: float = 1.0) -> Entity:
    return Entity(symbol=symbol, label=label, kind=kind, region=region, weight=weight)


# ---------------------------------------------------------------------------
# B3 equities
# ---------------------------------------------------------------------------
_B3 = [
    ("PETR4", "Petrobras PN", 1.35), ("PETR3", "Petrobras ON", 1.2),
    ("VALE3", "Vale ON", 1.25), ("ITUB4", "Itaú Unibanco PN", 1.3),
    ("BBAS3", "Banco do Brasil ON", 1.25), ("BBDC4", "Bradesco PN", 1.25),
    ("B3SA3", "B3 ON", 1.2), ("WEGE3", "WEG ON", 1.1),
    ("ABEV3", "Ambev ON", 1.1), ("CMIG4", "CMN ON", 1.05),
    ("MGLU3", "Magalu ON", 1.0), ("RAIL3", "Rumo ON", 0.95),
    ("SUZB3", "Suzano ON", 1.0), ("VBBR3", "Vibra ON", 0.9),
    ("ITSA4", "Itaúsa PN", 0.9), ("LREN3", "Lojas Renner ON", 0.95),
    ("EQTL3", "Equatorial ON", 1.0), ("BBSE3", "BB Seguridade ON", 0.85),
    ("BRFS3", "BRF ON", 0.9), ("AMER3", "Americanas ON", 0.8),
    ("PRIO3", "PRIO ON", 1.0), ("CSNA3", "CSN ON", 1.05),
    ("USIM5", "Usiminas PN", 0.9), ("JBSS3", "JBS ON", 0.95),
    ("RADL3", "Randon ON", 0.8), ("ELET3", "Eletrobras ON", 1.05),
    ("ENEV3", "Enel ON", 1.0), ("TOTS3", "Totvs ON", 1.05),
    ("CPLE6", "CPLE Energia PN", 0.85), ("KLBN11", "Kalunga PN", 0.8),
    ("SANB11", "Santander PN", 1.1), ("CASH3", "Cash3 ON", 0.8),
    ("NTCO3", "Natura ON", 0.85), ("LWSA3", "LWSA ON", 0.95),
    ("PCC3", " PCC ON", 0.7), ("EMBR3", "Embraer ON", 1.05),
    ("MRVE3", "Marfrig ON", 0.85), ("YDUQ3", "Yduqs ON", 0.8),
    ("MRFG3", "MRF ON", 0.85), ("CYRE3", "Cyrela ON", 0.85),
    ("COGN3", "Cogna ON", 0.85), ("ITEC3", "Itaucasa ON", 0.75),
    ("HAPV3", "Hapvida ON", 0.85), ("AZUL4", "Azul ON", 0.85),
    ("GOLL4", "Gol ON", 0.8), ("CVCB3", "CVC ON", 0.85),
    ("BHIA3", "BHI ON", 0.9), ("SOZB3", "Cosan ON", 0.95),
    ("BPAC11", "BP AC Corp PN", 0.95), ("VTR", "VTR ON", 0.75),
    ("EGIE3", "Engie Brasil ON", 0.85), ("BRAP3", "BR Distribuidora ON", 0.8),
    ("RENT3", "Localiza ON", 0.95), ("MOVI3", "Movi ON", 0.8),
    ("IRBR3", "IRB ON", 0.75), ("JHSF3", "JHSF ON", 0.7),
    ("PSSA3", "Pontofrio ON", 0.75), ("ARZZ3", "Arezzo ON", 0.7),
    ("VBBR3", "Vibra ON", 0.9), ("SANB11", "Santander PN", 1.1),
    ("TAEE11", "Taesa UN", 0.7), ("KLBN11", "Kalunga PN", 0.8),
    ("SAPR3", "Saporo ON", 0.6), ("B3SA3", "B3 ON", 1.2),
]

# ---------------------------------------------------------------------------
# Global equities & ADRs
# ---------------------------------------------------------------------------
_GLOBAL = [
    ("NVDA", "NVIDIA", 1.35, "US"), ("MSFT", "Microsoft", 1.25, "US"),
    ("AAPL", "Apple", 1.15, "US"), ("GOOGL", "Alphabet", 1.15, "US"),
    ("AMZN", "Amazon", 1.15, "US"), ("META", "Meta Platforms", 1.1, "US"),
    ("TSLA", "Tesla", 1.15, "US"), ("AMD", "AMD", 1.15, "US"),
    ("INTC", "Intel", 1.0, "US"), ("AVGO", "Broadcom", 1.1, "US"),
    ("TSM", "TSMC", 1.15, "US"), ("ASML", "ASML", 1.05, "US"),
    ("MU", "Micron", 1.05, "US"), ("ORCL", "Oracle", 1.05, "US"),
    ("CRM", "Salesforce", 0.95, "US"), ("NFLX", "Netflix", 0.95, "US"),
    ("JPM", "JPMorgan", 1.05, "US"), ("BAC", "Bank of America", 0.95, "US"),
    ("GS", "Goldman Sachs", 1.0, "US"), ("V", "Visa", 0.95, "US"),
    ("MA", "Mastercard", 0.95, "US"), ("XOM", "Exxon", 0.9, "US"),
    ("CVX", "Chevron", 0.9, "US"), ("KO", "Coca-Cola", 0.8, "US"),
    ("WMT", "Walmart", 0.85, "US"), ("COST", "Costco", 0.85, "US"),
    ("BABA", "Alibaba", 0.9, "US"), ("NIO", "NIO", 0.8, "US"),
    ("BIDU", "Baidu", 0.8, "US"), ("TCEHY", "Tencent ADR", 0.85, "US"),
    ("PBR", "Petrobras ADR", 1.05, "US"), ("VALE", "Vale ADR", 1.0, "US"),
    ("ITUB", "Itau Unibanco ADR", 0.95, "US"), ("BBD", "Bradesco ADR", 0.95, "US"),
    ("EWZ", "iShares MSCI Brazil ETF", 1.0, "US"), ("AAPL", "Apple", 1.15, "US"),
    ("SHOP", "Shopify", 0.8, "US"), ("UBER", "Uber", 0.85, "US"),
    ("PLTR", "Palantir", 0.85, "US"), ("ARM", "Arm Holdings", 0.9, "US"),
    ("SMCI", "Super Micro", 0.8, "US"), ("DELL", "Dell", 0.75, "US"),
    ("ANET", "Arista Networks", 0.8, "US"), ("SNOW", "Snowflake", 0.75, "US"),
    ("CRWD", "CrowdStrike", 0.75, "US"), ("PANW", "Palo Alto Networks", 0.8, "US"),
]

# ---------------------------------------------------------------------------
# Indices, FX, rates, commodities, crypto, indicators
# ---------------------------------------------------------------------------
_OTHERS: list[tuple[str, str, EntityKind, EntityRegion, float]] = [
    ("IBOV", "Ibovespa", "index", "BR", 1.4), ("IBOV11", "Ibovespa 11", "index", "BR", 1.0),
    ("S&P 500", "S&P 500", "index", "US", 1.2), ("NASDAQ", "Nasdaq Composite", "index", "US", 1.15),
    ("DOW JONES", "Dow Jones", "index", "US", 1.05), ("VIX", "VIX", "index", "US", 1.15),
    ("NIKKEI", "Nikkei 225", "index", "GLOBAL", 1.0), ("STOXX 50", "Euro Stoxx 50", "index", "GLOBAL", 1.0),
    ("USD/BRL", "Dólar/Real", "fx", "BR", 1.35), ("EUR/USD", "Euro/Dólar", "fx", "GLOBAL", 0.95),
    ("USD/JPY", "Dólar/Iene", "fx", "GLOBAL", 0.9), ("DXY", "Índice do Dólar", "fx", "US", 1.15),
    ("SELIC", "Taxa Selic", "rate", "BR", 1.45), ("CDI", "CDI", "rate", "BR", 1.2),
    ("IPCA", "IPCA", "rate", "BR", 1.3), ("IGP-M", "IGP-M", "rate", "BR", 1.15),
    ("DI", "Curve DI", "rate", "BR", 1.3), ("DI1F11", "DI 1 ano", "rate", "BR", 1.1),
    ("US 10Y", "Treasury 10 anos", "rate", "US", 1.2), ("US 2Y", "Treasury 2 anos", "rate", "US", 1.1),
    ("FED", "Federal Reserve", "rate", "US", 1.25), ("FOMC", "FOMC", "rate", "US", 1.2),
    ("GOLD", "Ouro", "commodity", "GLOBAL", 1.05), ("OIL", "Petróleo Brent/WTI", "commodity", "GLOBAL", 1.1),
    ("SOYBEAN", "Soja", "commodity", "BR", 1.0), ("COFFEE", "Café", "commodity", "BR", 0.9),
    ("BTC", "Bitcoin", "crypto", "GLOBAL", 1.0), ("ETH", "Ethereum", "crypto", "GLOBAL", 0.9),
    ("PIB", "PIB", "indicator", "BR", 1.25), ("GDP", "GDP", "indicator", "GLOBAL", 1.1),
    ("CPI", "CPI", "indicator", "GLOBAL", 1.15), ("PCE", "Core PCE", "indicator", "US", 1.1),
    ("PAYROLLS", "Payrolls EUA", "indicator", "US", 1.0), ("PMIs", "PMI industrial", "indicator", "GLOBAL", 1.0),
    ("TARIFF", "Tarifa comercial", "indicator", "GLOBAL", 1.05),
]

UNIVERSE: dict[str, Entity] = {}
for _sym, _label, _w in _B3:
    UNIVERSE[_sym] = Entity(_sym, _label, "equity", "BR", _w)
for _sym, _label, _w, _reg in _GLOBAL:
    UNIVERSE[_sym] = Entity(_sym, _label, "equity", _reg, _w)  # type: ignore[arg-type]
for _sym, _label, _kind, _reg, _w in _OTHERS:
    UNIVERSE[_sym] = Entity(_sym, _label, _kind, _reg, _w)

# Symbols printed directly in headlines.
B3_SYMBOLS: frozenset[str] = frozenset(s for s, _, _ in _B3)
GLOBAL_EQUITY_SYMBOLS: frozenset[str] = frozenset(s for s, _, _, _ in _GLOBAL)

# Friendly names -> symbol. Matched against accent-folded text.
ALIASES: dict[str, str] = {
    # Brazil
    "petrobras": "PETR4", "petrobras on": "PETR4", "petrobras pn": "PETR4",
    "vale": "VALE3", "itau": "ITUB4", "itaú": "ITUB4", "itau unibanco": "ITUB4",
    "bradesco": "BBDC4", "banco do brasil": "BBAS3", "bb": "BBAS3",
    "b3": "B3SA3", "weg": "WEGE3", "ambev": "ABEV3", "cmn": "CMIG4",
    "magalu": "MGLU3", "magazine luiza": "MGLU3", "rumo": "RAIL3",
    "suzano": "SUZB3", "vibra": "VBBR3", "itausa": "ITSA4",
    "renner": "LREN3", "equatorial": "EQTL3", "ambipar": "AMER3",
    "prio": "PRIO3", "csn": "CSNA3", "usiminas": "USIM5", "jbs": "JBSS3",
    "randon": "RADL3", "eletrobras": "ELET3", "enel": "ENEV3", "totvs": "TOTS3",
    "kalunga": "KLBN11", "santander": "SANB11",
    "localiza": "RENT3", "movii": "MOVI3", "irb": "IRBR3", "jhsf": "JHSF3",
    "pontofrio": "PSSA3", "arezzo": "ARZZ3", "engie": "EGIE3",
    "copom": "SELIC", "banco central": "SELIC", "bcb": "SELIC",
    "stf": "DXY", "plano real": "DXY",
    # Global
    "nvidia": "NVDA", "microsoft": "MSFT", "apple": "AAPL", "alphabet": "GOOGL",
    "google": "GOOGL", "amazon": "AMZN", "meta platforms": "META", "facebook": "META",
    "tesla": "TSLA", "broadcom": "AVGO", "tsmc": "TSM", "asml": "ASML",
    "micron": "MU", "oracle": "ORCL", "salesforce": "CRM", "netflix": "NFLX",
    "jpmorgan": "JPM", "goldman sachs": "GS", "visa": "V", "mastercard": "MA",
    "exxon": "XOM", "chevron": "CVX", "alibaba": "BABA", "nio": "NIO",
    "baidu": "BIDU", "tencent": "TCEHY", "shopify": "SHOP", "uber": "UBER",
    "palantir": "PLTR", "arm holdings": "ARM", "supermicro": "SMCI",
    "openai": "OPENAI", "anthropic": "ANTHROPIC", "deepseek": "DEEPSEEK",
    "gemini": "GEMINI", "claude": "CLAUDE", "gpt": "OPENAI", "chatgpt": "OPENAI",
    "xai": "XAI", "mistral": "MISTRAL",
    # Macro
    "federal reserve": "FED", "fomc": "FOMC", "treasury": "US 10Y",
    "treasuries": "US 10Y", "juros dos eua": "US 10Y",
    "ibovespa": "IBOV", "indice bovespa": "IBOV", "bovespa": "IBOV",
    "s&p 500": "S&P 500", "sp500": "S&P 500", "nasdaq": "NASDAQ",
    "dow jones": "DOW JONES", "vix": "VIX", "nikkei": "NIKKEI",
    "euro stoxx": "STOXX 50", "stoxx": "STOXX 50", "indice do dolar": "DXY",
    "dxy": "DXY", "ipca": "IPCA", "igp-m": "IGP-M", "igpm": "IGP-M",
    "cdi": "CDI", "curva di": "DI", "di futuro": "DI", "pib": "PIB",
    "petroleo": "OIL", "oleo": "OIL", "brent": "OIL", "ouro": "GOLD",
    "bitcoin": "BTC", "ethereum": "ETH", "payroll": "PAYROLLS",
    "payrolls": "PAYROLLS", "cpi": "CPI", "core pce": "PCE",
    "pmi": "PMIs", "tarifa": "TARIFF", "tarifas": "TARIFF",
    "dolar": "USD/BRL", "dólar": "USD/BRL", "real": "USD/BRL",
    "euro": "EUR/USD", "iene": "USD/JPY",
}

# Entities that are not tradeable tickers but should still be surfaced.
_NON_TICKER = {
    "OPENAI", "ANTHROPIC", "DEEPSEEK", "GEMINI", "CLAUDE", "XAI", "MISTRAL",
}

_ENTITY_ALIASES: dict[str, str] = {normalize(k): v for k, v in ALIASES.items()}

_B3_RE = re.compile(r"\b([A-Z]{4}\d{1,2})\b")
_US_RE = re.compile(r"\b([A-Z]{2,5})\b")

# Words that look like tickers but are not.
_TICKER_STOPLIST = frozenset(
    {
        "news", "blog", "post", "home", "about", "pdf", "ceo", "cfo", "usd", "brl",
        "br", "us", "eu", "on", "pn", "a partir", "sao", "brasil", "eua",
        "http", "https", "www", "html", "com", "gov", "copom", "stf", "tse",
        "bidask", "cnpj", "cpi", "pib", "ii", "iii", "iv", "v", "iiii",
        "ata", "atai", "hora", "hoje", "ontem", "ainda", "apos", "cafe",
    }
)


def _alias_lookup(text_norm: str) -> list[str]:
    """Return symbols whose friendly name appears in the normalised text."""
    hits: list[str] = []
    for alias, symbol in _ENTITY_ALIASES.items():
        if not alias:
            continue
        if re.search(rf"(?<!\w){re.escape(alias)}(?!\w)", text_norm):
            hits.append(symbol)
    return hits


def detect_entities(text: str, limit: int = 8) -> list[Entity]:
    """Detect financial entities in `text`, most relevant first.

    Returns a de-duplicated list of `Entity` objects, ordered by the entity's
    own relevance weight (petrobras outranks a micro-cap mention).
    """
    if not text:
        return []
    raw = text if text.isupper() or any(c.isupper() for c in text) else text
    found: dict[str, Entity] = {}

    # 1. Explicit B3 tickers such as PETR4.
    for match in _B3_RE.findall(raw):
        symbol = match.upper()
        if symbol in B3_SYMBOLS:
            found.setdefault(symbol, UNIVERSE[symbol])

    # 2. Global equity tickers (only unambiguous, uppercase mentions).
    for match in _US_RE.findall(raw):
        symbol = match.upper()
        if symbol in GLOBAL_EQUITY_SYMBOLS and symbol not in _TICKER_STOPLIST:
            found.setdefault(symbol, UNIVERSE[symbol])

    # 3. Friendly names and macro aliases.
    for symbol in _alias_lookup(normalize(text)):
        entity = UNIVERSE.get(symbol)
        if entity is not None:
            found.setdefault(symbol, entity)
        elif symbol in _NON_TICKER:
            found.setdefault(
                symbol, Entity(symbol, symbol.title(), "indicator", "GLOBAL", 1.05)
            )

    ranked = sorted(found.values(), key=lambda e: (-e.weight, e.symbol))
    return ranked[:limit]


def entity_symbols(text: str, limit: int = 8) -> list[str]:
    """Convenience wrapper returning only the symbols."""
    return [e.symbol for e in detect_entities(text, limit=limit)]


def symbols_to_entities(symbols: list[str]) -> list[Entity]:
    """Resolve a list of symbols back into `Entity` objects."""
    out: list[Entity] = []
    for symbol in symbols:
        entity = UNIVERSE.get(symbol)
        if entity is None and symbol in _NON_TICKER:
            entity = Entity(symbol, symbol.title(), "indicator", "GLOBAL", 1.05)
        if entity is not None:
            out.append(entity)
    return out
