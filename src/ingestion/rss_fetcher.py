from __future__ import annotations

import asyncio
from datetime import datetime, timezone
from email.utils import parsedate_to_datetime
from pathlib import Path
import re

import feedparser
import httpx
import yaml

from src.ingestion.models import FeedSource, NewsArticle, RegionCode, TopicCode

_TAG_RE = re.compile(r"<[^>]+>")

TOPIC_KEYWORDS: dict[TopicCode, tuple[str, ...]] = {
    "AI": (
        "ai",
        "artificial intelligence",
        "inteligência artificial",
        "llm",
        "openai",
        "anthropic",
        "gemini",
        "nvidia",
        "gpu",
        "machine learning",
        "agent",
    ),
    "Economy": (
        "selic",
        "ipca",
        "copom",
        "bcb",
        "banco central",
        "fed",
        "fomc",
        "inflation",
        "inflação",
        "gdp",
        "pib",
        "fiscal",
        "payroll",
        "treasury",
        "juros",
    ),
    "Finance": (
        "ibovespa",
        "b3",
        "s&p 500",
        "nasdaq",
        "etf",
        "ipo",
        "earnings",
        "balanço",
        "dividend",
        "dividendo",
        "dólar",
        "ptax",
        "cvm",
        "sec",
    ),
}


def load_sources_config(
    config_path: Path | str = Path("config/sources.yaml"),
) -> tuple[dict[RegionCode, float], list[FeedSource]]:
    raw = yaml.safe_load(Path(config_path).read_text(encoding="utf-8"))
    region_weights: dict[RegionCode, float] = {
        code: float(meta["base_weight"]) for code, meta in raw["regions"].items()
    }
    sources = [FeedSource(**item) for item in raw["feeds"]]
    return region_weights, sources


def _clean_html(text: str) -> str:
    return re.sub(r"\s+", " ", _TAG_RE.sub(" ", text or "")).strip()


def _parse_pub_date(entry: dict) -> datetime:
    for key in ("published", "updated"):
        raw_val = entry.get(key)
        if raw_val:
            try:
                dt = parsedate_to_datetime(raw_val)
                return dt.astimezone(timezone.utc) if dt.tzinfo else dt.replace(tzinfo=timezone.utc)
            except (TypeError, ValueError):
                continue
    return datetime.now(timezone.utc)


def classify_topic(title: str, summary: str, fallback: TopicCode) -> TopicCode:
    blob = f"{title} {summary}".lower()
    scores: dict[TopicCode, int] = {
        topic: sum(1 for kw in kws if kw in blob)
        for topic, kws in TOPIC_KEYWORDS.items()
    }
    best_topic, best_hits = max(scores.items(), key=lambda kv: kv[1])
    return best_topic if best_hits > 0 else fallback


async def _fetch_single_feed(
    client: httpx.AsyncClient,
    source: FeedSource,
    region_weights: dict[RegionCode, float],
    max_items: int = 15,
) -> list[NewsArticle]:
    try:
        resp = await client.get(source.url)
        resp.raise_for_status()
    except httpx.HTTPError:
        return []

    parsed = feedparser.parse(resp.text)
    articles: list[NewsArticle] = []
    region_mult = region_weights.get(source.region, 1.0)

    for entry in parsed.entries[:max_items]:
        title = _clean_html(entry.get("title", ""))
        link = (entry.get("link") or "").strip()
        if not title or not link:
            continue

        summary = _clean_html(entry.get("summary") or entry.get("description") or "")[:600]
        topic = classify_topic(title, summary, source.default_topic)

        # Boost score when content matches target verticals and regional priority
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
                published_at=_parse_pub_date(entry),
                relevance_score=score,
            )
        )
    return articles


async def ingest_all_feeds(
    config_path: Path | str = Path("config/sources.yaml"),
    max_per_feed: int = 15,
) -> list[NewsArticle]:
    region_weights, sources = load_sources_config(config_path)
    headers = {"User-Agent": "FinAINewsPulse/0.1 (+https://github.com/michelms/fin-ai-news-pulse)"}

    async with httpx.AsyncClient(timeout=15.0, follow_redirects=True, headers=headers) as client:
        batches = await asyncio.gather(
            *[_fetch_single_feed(client, src, region_weights, max_per_feed) for src in sources]
        )

    seen_ids: set[str] = set()
    deduped: list[NewsArticle] = []
    for batch in batches:
        for article in batch:
            if article.article_id not in seen_ids:
                seen_ids.add(article.article_id)
                deduped.append(article)

    deduped.sort(key=lambda a: (a.relevance_score, a.published_at), reverse=True)
    return deduped


if __name__ == "__main__":
    items = asyncio.run(ingest_all_feeds())
    print(f"Fetched {len(items)} unique articles.")
    for item in items[:10]:
        print(f"[{item.region} | {item.topic} | {item.relevance_score}] {item.title} ({item.source_name})")