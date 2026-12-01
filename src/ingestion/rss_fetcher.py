from __future__ import annotations

import asyncio
from datetime import datetime, timezone
from email.utils import parsedate_to_datetime
from pathlib import Path
import re
from zoneinfo import ZoneInfo

import feedparser
import httpx
import yaml

from src.ingestion.models import DayBucket, FeedSource, NewsArticle, RegionCode, TopicCode

_TAG_RE = re.compile(r"<[^>]+>")
SAO_PAULO_TZ = ZoneInfo("America/Sao_Paulo")

AI_KEYWORDS: tuple[str, ...] = (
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
    "chatgpt",
    "deepseek",
    "copilot",
    "semiconductor",
    "data center",
)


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


def resolve_day_bucket(
    published_at: datetime, reference_now: datetime | None = None
) -> DayBucket | None:
    """Return 'Today', 'Yesterday', or '2 Days Ago' in São Paulo time, or None if older."""
    now_sp = (reference_now or datetime.now(timezone.utc)).astimezone(SAO_PAULO_TZ)
    pub_sp = (
        published_at.replace(tzinfo=timezone.utc) if published_at.tzinfo is None else published_at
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
    return articles


async def ingest_all_feeds(
    config_path: Path | str = Path("config/sources.yaml"),
    max_per_feed: int = 20,
) -> list[NewsArticle]:
    region_weights, sources = load_sources_config(config_path)
    headers = {"User-Agent": "FinAINewsPulse/0.2 (+https://github.com/michelms/fin-ai-news-pulse)"}

    async with httpx.AsyncClient(timeout=15.0, follow_redirects=True, headers=headers) as client:
        batches = await asyncio.gather(
            *[_fetch_single_feed(client, src, region_weights, max_per_feed) for src in sources]
        )

    day_rank = {"Today": 0, "Yesterday": 1, "2 Days Ago": 2}
    seen_ids: set[str] = set()
    deduped: list[NewsArticle] = []
    for batch in batches:
        for article in batch:
            if article.article_id not in seen_ids:
                seen_ids.add(article.article_id)
                deduped.append(article)

    # Sort strictly: Today first -> Yesterday -> 2 Days Ago, then by relevance & timestamp
    deduped.sort(
        key=lambda a: (day_rank[a.day_bucket], -a.relevance_score, -a.published_at.timestamp())
    )
    return deduped