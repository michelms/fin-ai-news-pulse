"""Live market data for the Market Board.

Pulls quotes for the assets a Brazilian macro/tech investor watches and keeps a
disk cache so the dashboard stays usable when the network is flaky. Every quote
carries a status so the UI can honestly distinguish *live*, *stale* and
*unavailable* rather than showing a misleading zero.
"""

from __future__ import annotations

import json
import time
from dataclasses import asdict, dataclass
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

import httpx

from src.core.config import SETTINGS

YAHOO_CHART = "https://query2.finance.yahoo.com/v8/finance/chart/{symbol}"
FRANKFURTER = "https://api.frankfurter.dev/v1/latest"

BROWSER_UA = (
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 "
    "(KHTML, like Gecko) Chrome/122.0 Safari/537.36"
)


@dataclass(frozen=True)
class Asset:
    symbol: str
    label: str
    yahoo: str
    region: str
    kind: str
    decimals: int = 2
    percent_points: bool = False  # true when the quote is already a percentage
    inverted: bool = False  # true when a rise is bad news (VIX)


ASSETS: tuple[Asset, ...] = (
    Asset("IBOV", "Ibovespa", "^BVSP", "BR", "index"),
    Asset("USD/BRL", "Dólar/Real", "USDBRL=X", "BR", "fx"),
    Asset("S&P 500", "S&P 500", "^GSPC", "US", "index"),
    Asset("NASDAQ", "Nasdaq", "^IXIC", "US", "index"),
    Asset("VIX", "VIX", "^VIX", "US", "vol", inverted=True),
    Asset("US 10Y", "Treasury 10 anos", "^TNX", "US", "rate", percent_points=True),
    Asset("GOLD", "Ouro", "GC=F", "GLOBAL", "commodity"),
    Asset("OIL", "Petróleo WTI", "CL=F", "GLOBAL", "commodity"),
    Asset("BTC", "Bitcoin", "BTC-USD", "GLOBAL", "crypto"),
    Asset("EWZ", "ETF Brasil", "EWZ", "US", "index"),
    Asset("NIKKEI", "Nikkei 225", "^N225", "GLOBAL", "index"),
    Asset("STOXX 50", "Euro Stoxx 50", "^STOXX50E", "GLOBAL", "index"),
)


@dataclass
class Quote:
    symbol: str
    label: str
    price: float | None
    change: float | None
    change_pct: float | None
    currency: str
    region: str
    kind: str
    status: str = "live"  # live | stale | unavailable
    as_of: str = ""
    history: list[float] = None  # type: ignore[assignment]

    def as_dict(self) -> dict[str, Any]:
        data = asdict(self)
        data["history"] = list(self.history or [])
        return data


def _cache_file() -> Path:
    SETTINGS.cache_dir.mkdir(parents=True, exist_ok=True)
    return SETTINGS.cache_dir / "market_quotes.json"


def _read_cache() -> dict[str, Any] | None:
    path = _cache_file()
    if not path.exists():
        return None
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError):
        return None


def _write_cache(payload: dict[str, Any]) -> None:
    try:
        _cache_file().write_text(json.dumps(payload, ensure_ascii=False), encoding="utf-8")
    except OSError:
        pass


def _parse_yahoo(payload: dict[str, Any], asset: Asset) -> Quote | None:
    try:
        result = payload["chart"]["result"][0]
    except (KeyError, TypeError, IndexError):
        return None
    if not result:
        return None

    meta = result.get("meta", {}) or {}
    price = meta.get("regularMarketPrice")
    prev = meta.get("chartPreviousClose") or meta.get("previousClose")

    closes = []
    for quote in (result.get("indicators", {}).get("quote", [{}]) or [{}]):
        for value in quote.get("close", []) or []:
            if value is not None:
                closes.append(float(value))
    history = closes[-20:]

    if price is None and history:
        price = history[-1]
    if price is None:
        return None
    price = float(price)

    if prev is None and len(history) >= 2:
        prev = history[-2]
    if prev is None:
        prev = price

    change = price - float(prev)
    change_pct = (change / float(prev) * 100.0) if prev else 0.0

    currency = meta.get("currency", "")
    if asset.percent_points and price > 20:
        # Legacy ^TNX quoting convention: 42.5 means 4.25%.
        price = price / 10.0
        change = change / 10.0
        change_pct = change_pct  # percentage of the yield itself

    market_time = meta.get("regularMarketTime")
    as_of = (
        datetime.fromtimestamp(int(market_time), tz=UTC).isoformat()
        if market_time
        else datetime.now(UTC).isoformat()
    )

    return Quote(
        symbol=asset.symbol,
        label=asset.label,
        price=round(price, asset.decimals),
        change=round(change, asset.decimals),
        change_pct=round(change_pct, 2),
        currency=currency,
        region=asset.region,
        kind=asset.kind,
        status="live",
        as_of=as_of,
        history=history,
    )


def _fetch_yahoo(client: httpx.Client, asset: Asset) -> Quote | None:
    try:
        resp = client.get(
            YAHOO_CHART.format(symbol=asset.yahoo),
            params={"range": "1mo", "interval": "1d"},
            headers={"User-Agent": BROWSER_UA, "Accept": "application/json"},
        )
        if resp.status_code != 200:
            return None
        return _parse_yahoo(resp.json(), asset)
    except (httpx.HTTPError, ValueError, KeyError):
        return None


def _fetch_fx(client: httpx.Client) -> dict[str, float]:
    try:
        resp = client.get(
            FRANKFURTER, params={"base": "USD", "symbols": "BRL,EUR,JPY,GBP"}
        )
        if resp.status_code != 200:
            return {}
        rates = (resp.json() or {}).get("rates", {}) or {}
        return {k: float(v) for k, v in rates.items() if isinstance(v, (int, float))}
    except (httpx.HTTPError, ValueError):
        return {}


def fetch_quotes(force: bool = False) -> list[Quote]:
    """Return the current Market Board quotes.

    Uses a disk cache with a TTL; on network failure it falls back to the last
    known snapshot and marks every quote as `stale`.
    """
    if not SETTINGS.market_enabled:
        return []

    cache = _read_cache()
    now = time.time()
    if (
        not force
        and cache
        and cache.get("fetched_at_epoch")
        and (now - float(cache["fetched_at_epoch"])) < SETTINGS.market_cache_ttl
    ):
        return [_quote_from_dict(item) for item in cache.get("quotes", [])]

    quotes: list[Quote] = []
    try:
        with httpx.Client(timeout=SETTINGS.market_timeout, follow_redirects=True) as client:
            for asset in ASSETS[: SETTINGS.market_max_assets]:
                quote = _fetch_yahoo(client, asset)
                if quote is not None:
                    quotes.append(quote)
    except Exception:  # pragma: no cover - network guard
        quotes = []

    # Frankfurter is a good fallback for FX when Yahoo rate-limits us.
    if not any(q.symbol == "USD/BRL" for q in quotes):
        try:
            with httpx.Client(timeout=SETTINGS.market_timeout, follow_redirects=True) as client:
                rates = _fetch_fx(client)
            if rates.get("BRL"):
                quotes.append(
                    Quote(
                        symbol="USD/BRL",
                        label="Dólar/Real",
                        price=round(rates["BRL"], 4),
                        change=None,
                        change_pct=None,
                        currency="BRL",
                        region="BR",
                        kind="fx",
                        status="live",
                        as_of=datetime.now(UTC).isoformat(),
                        history=[],
                    )
                )
        except Exception:  # pragma: no cover
            pass

    if quotes:
        _write_cache(
            {
                "fetched_at": datetime.now(UTC).isoformat(),
                "fetched_at_epoch": now,
                "quotes": [q.as_dict() for q in quotes],
            }
        )
        return quotes

    if cache and cache.get("quotes"):
        return [
            _quote_from_dict({**item, "status": "stale"}) for item in cache["quotes"]
        ]

    return [
        Quote(
            symbol=asset.symbol,
            label=asset.label,
            price=None,
            change=None,
            change_pct=None,
            currency="",
            region=asset.region,
            kind=asset.kind,
            status="unavailable",
            as_of="",
            history=[],
        )
        for asset in ASSETS[: SETTINGS.market_max_assets]
    ]


def _quote_from_dict(data: dict[str, Any]) -> Quote:
    return Quote(
        symbol=data.get("symbol", ""),
        label=data.get("label", ""),
        price=data.get("price"),
        change=data.get("change"),
        change_pct=data.get("change_pct"),
        currency=data.get("currency", ""),
        region=data.get("region", "GLOBAL"),
        kind=data.get("kind", "index"),
        status=data.get("status", "live"),
        as_of=data.get("as_of", ""),
        history=list(data.get("history") or []),
    )


def market_mood(quotes: list[Quote]) -> dict[str, Any]:
    """Summarise the tape into a compact risk tone used by the columns."""
    priced = [q for q in quotes if q.price is not None and q.change_pct is not None]
    if not priced:
        return {
            "tone": "Sem dados",
            "tone_score": 0.0,
            "advancers": 0,
            "decliners": 0,
            "avg_change_pct": 0.0,
            "best": None,
            "worst": None,
            "as_of": "",
            "live_assets": 0,
        }

    # VIX rises on fear, so it is ranked inverted: "best" must mean calm.
    ordered = sorted(
        priced,
        key=lambda q: float(q.change_pct or 0.0) * (-1 if q.kind == "vol" else 1),
    )
    best, worst = ordered[-1], ordered[0]
    # A rising VIX is risk-off, so it counts as a decliner here.
    signed = [
        float(q.change_pct or 0.0) * (-1 if q.kind == "vol" else 1) for q in priced
    ]
    advancers = sum(1 for value in signed if value > 0)
    decliners = sum(1 for value in signed if value < 0)
    avg = sum(signed) / len(priced)

    score = max(-1.0, min(1.0, avg / 1.5))
    if score > 0.25:
        tone = "Risk-On"
    elif score < -0.25:
        tone = "Risk-Off"
    else:
        tone = "Neutro"

    return {
        "tone": tone,
        "tone_score": round(score, 3),
        "advancers": advancers,
        "decliners": decliners,
        "avg_change_pct": round(avg, 3),
        "best": {"symbol": best.symbol, "label": best.label, "change_pct": best.change_pct},
        "worst": {"symbol": worst.symbol, "label": worst.label, "change_pct": worst.change_pct},
        "as_of": max((q.as_of for q in priced), default=""),
        "live_assets": len(priced),
    }


def board_for_prompt(quotes: list[Quote]) -> str:
    """Render the Market Board as compact text for LLM grounding."""
    if not quotes:
        return "(dados de mercado indisponiveis)"
    lines: list[str] = []
    for quote in quotes:
        if quote.price is None:
            continue
        pct = f"{quote.change_pct:+.2f}%" if quote.change_pct is not None else "n/d"
        lines.append(f"- {quote.symbol} ({quote.label}): {quote.price} | {pct}")
    if not lines:
        return "(dados de mercado indisponiveis)"
    mood = market_mood(quotes)
    header = (
        f"Tom de mercado: {mood['tone']} "
        f"(média {mood['avg_change_pct']:+.2f}%, {mood['advancers']} em alta / "
        f"{mood['decliners']} em baixa)"
    )
    return header + "\n" + "\n".join(lines)
