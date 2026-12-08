"""Async multi-region RSS ingestion with a strict three-day window.

Design points
-------------
* **Strict window.** Only Today, Yesterday and 2 Days Ago (Sao Paulo time)
  survive ingestion, exactly as the product requires.
* **Parallel, fault-tolerant.** Every feed is fetched concurrently and a failing
  feed never takes down the batch; the outcome is reported per source so a
  silent outage is visible in the UI instead of looking like "no news today".
* **Cross-source de-duplication.** The same story republished under a slightly
  different URL is collapsed by normalised title.
"""

from __future__ import annotations

import asyncio
import re
from datetime import UTC, datetime
from email.utils import parsedate_to_datetime
from html import unescape
from pathlib import Path
from typing import Any
from zoneinfo import ZoneInfo

import feedparser
import httpx
import yaml

from src.core.config import SETTINGS
from src.ingestion.models import DayBucket, FeedSource, NewsArticle, RegionCode, TopicCode

_TAG_RE = re.compile(r"<[^>]+>")
SAO_PAULO_TZ = ZoneInfo("America/Sao_Paulo")

AI_KEYWORDS: tuple[str, ...] = (
    "ai",
    "artificial intelligence",
    "inteligencia artificial",
    "llm",
    "openai",
    "anthropic",
    "gemini",
    "nvidia",
    "gpu",
    "machine learning",
    "agent",
    "chatgpt",
    "deepseek",
    "copilot",
    "semiconductor",
    "data center",
)

FINANCE_KEYWORDS: tuple[str, ...] = (
    "mercado",
    "economia",
    "inflacao",
    "juros",
    "selic",
    "bolsa",
    "ibovespa",
    "b3",
    "dolar",
    "cambio",
    "renda fixa",
    "tesouro",
    "banks",
    "stocks",
    "markets",
    "economy",
    "inflation",
    "rates",
    "earnings",
    "bonds",
    "federal reserve",
)


def load_sources_config(
    config_path: Path | str = Path("config/sources.yaml"),
) -> tuple[dict[RegionCode, float], list[FeedSource]]:
    """Load region weights and feed definitions from the YAML config."""
    raw = yaml.safe_load(Path(config_path).read_text(encoding="utf-8"))
    region_weights: dict[RegionCode, float] = {
        code: float(meta["base_weight"]) for code, meta in raw["regions"].items()
    }
    sources = [FeedSource(**item) for item in raw["feeds"]]
    return region_weights, sources


def _clean_html(text: str) -> str:
    """Strip tags, decode entities and collapse whitespace.

    Feeds routinely ship HTML entities ("lan&ccedil;amento"), which would
    otherwise leak into entity detection, sentiment and theme scoring.
    """
    if not text:
        return ""
    return re.sub(r"\s+", " ", unescape(_TAG_RE.sub(" ", text))).strip()


def _parse_pub_date(entry: dict) -> datetime:
    for key in ("published", "updated", "created"):
        raw_val = entry.get(key)
        if raw_val:
            try:
                dt = parsedate_to_datetime(raw_val)
                return dt.astimezone(UTC) if dt.tzinfo else dt.replace(tzinfo=UTC)
            except (TypeError, ValueError):
                continue
    return datetime.now(UTC)


def resolve_day_bucket(
    published_at: datetime, reference_now: datetime | None = None
) -> DayBucket | None:
    """Return 'Today', 'Yesterday', or '2 Days Ago' in Sao Paulo time, or None if older."""
    now_sp = (reference_now or datetime.now(UTC)).astimezone(SAO_PAULO_TZ)
    pub_sp = (
        published_at.replace(tzinfo=UTC) if published_at.tzinfo is None else published_at
    ).astimezone(SAO_PAULO_TZ)

    delta_days = (now_sp.date() - pub_sp.date()).days
    if delta_days <= 0:
        return "Today"
    if delta_days == 1:
        return "Yesterday"
    if delta_days == 2:
        return "2 Days Ago"
    return None


def classify_topic(title: str, summary: str, fallback: TopicCode) -> TopicCode:
    """Assign a story to one of the two main verticals."""
    blob = f"{title} {summary}".lower()
    ai_hits = sum(1 for kw in AI_KEYWORDS if re.search(rf"\b{re.escape(kw)}\b", blob))
    if ai_hits > 0:
        return "AI"
    return fallback if fallback == "AI" else "Economics and Finance"


async def _fetch_single_feed(
    client: httpx.AsyncClient,
    source: FeedSource,
    region_weights: dict[RegionCode, float],
    max_items: int = 20,
) -> tuple[list[NewsArticle], dict[str, Any]]:
    """Fetch one feed, returning its articles and a health record."""
    status: dict[str, Any] = {
        "source": source.name,
        "region": source.region,
        "ok": False,
        "count": 0,
        "error": "",
    }
    try:
        resp = await client.get(source.url)
        resp.raise_for_status()
    except httpx.HTTPError as exc:
        status["error"] = f"{type(exc).__name__}: {exc}"[:200]
        return [], status

    parsed = feedparser.parse(resp.text)
    articles: list[NewsArticle] = []
    region_mult = region_weights.get(source.region, 1.0)

    for entry in parsed.entries[:max_items]:
        title = _clean_html(entry.get("title", ""))
        link = (entry.get("link") or "").strip()
        if not title or not link:
            continue

        pub_dt = _parse_pub_date(entry)
        bucket = resolve_day_bucket(pub_dt)
        if bucket is None:
            continue  # Strictly keep Today, Yesterday, and 2 Days Ago

        summary = _clean_html(entry.get("summary") or entry.get("description") or "")[:600]
        topic = classify_topic(title, summary, source.default_topic)

        topic_boost = 1.15 if topic == "AI" or source.region == "BR" else 1.0
        score = round(region_mult * source.priority * topic_boost, 3)

        articles.append(
            NewsArticle(
                title=title,
                url=link,
                source_name=source.name,
                region=source.region,
                topic=topic,
                summary_raw=summary,
                published_at=pub_dt,
                relevance_score=score,
                day_bucket=bucket,
            )
        )

    status["ok"] = True
    status["count"] = len(articles)
    return articles, status


def _title_key(title: str) -> str:
    """Normalised title used to collapse the same story across URLs."""
    return re.sub(r"[^a-z0-9]+", " ", (title or "").lower()).strip()[:120]


async def ingest_all_feeds_detailed(
    config_path: Path | str = Path("config/sources.yaml"),
    max_per_feed: int | None = None,
) -> tuple[list[NewsArticle], list[dict[str, Any]]]:
    """Ingest every configured feed and report per-source health."""
    region_weights, sources = load_sources_config(config_path)
    limit = max_per_feed or SETTINGS.max_items_per_feed
    headers = {"User-Agent": SETTINGS.user_agent}

    async with httpx.AsyncClient(
        timeout=SETTINGS.request_timeout, follow_redirects=True, headers=headers
    ) as client:
        batches = await asyncio.gather(
            *[
                _fetch_single_feed(client, src, region_weights, limit)
                for src in sources
            ]
        )

    day_rank = {"Today": 0, "Yesterday": 1, "2 Days Ago": 2}
    seen_ids: set[str] = set()
    seen_titles: dict[str, str] = {}
    deduped: list[NewsArticle] = []
    stats: list[dict[str, Any]] = []

    for batch, status in batches:
        stats.append(status)
        for article in batch:
            if article.article_id in seen_ids:
                continue
            key = _title_key(article.title)
            if key and key in seen_titles:
                continue
            seen_ids.add(article.article_id)
            if key:
                seen_titles[key] = article.article_id
            deduped.append(article)

    deduped.sort(
        key=lambda a: (day_rank[a.day_bucket], -a.relevance_score, -a.published_at.timestamp())
    )
    return deduped, stats


async def ingest_all_feeds(
    config_path: Path | str = Path("config/sources.yaml"),
    max_per_feed: int | None = None,
) -> list[NewsArticle]:
    """Ingest every configured feed (articles only)."""
    articles, _ = await ingest_all_feeds_detailed(config_path, max_per_feed)
    return articles
