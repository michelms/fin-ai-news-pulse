"""Article enrichment pipeline.

Turns raw `NewsArticle` objects into fully-graded `EnrichedArticle` objects
carrying sentiment, entities, theme, pulse/impact scores, corroboration and
reading metadata.

The pipeline runs in four passes because each pass depends on the previous one:

1. **Enrich** - sentiment, entities, theme, executive summary.
2. **Cluster** - group the same story covered by several outlets.
3. **Corroborate** - count distinct outlets per cluster (a free importance signal).
4. **Score** - pulse (how hot) and impact (how much it matters for a BR investor).
"""

from __future__ import annotations

import os
import re
from collections.abc import Sequence
from datetime import datetime
from typing import Any, Literal

from pydantic import Field

from src.core.clustering import StoryCluster, cluster_articles
from src.core.entities import Entity, detect_entities
from src.core.relevance import market_relevance
from src.core.scoring import keywords_for, reading_time_minutes, score_article
from src.core.sentiment import analyze as analyze_sentiment
from src.core.text import first_sentence
from src.core.themes import Theme, classify_theme, theme_for_key
from src.ingestion.models import NewsArticle

SentimentLabel = Literal["Bullish", "Bearish", "Neutral"]
BULLISH_TERMS = ()  # legacy names; the lexicon now lives in src.core.sentiment
BEARISH_TERMS = ()

_SENTENCE_SPLIT = re.compile(r"(?<=[.!?])\s+")


class EnrichedArticle(NewsArticle):
    """A news article with market intelligence attached."""

    executive_summary: str
    sentiment: SentimentLabel = "Neutral"
    sentiment_score: float = Field(default=0.0, ge=-1.0, le=1.0)
    entities: list[str] = Field(default_factory=list)

    # --- v1.0 intelligence fields -----------------------------------------
    sentiment_confidence: float = Field(default=0.0, ge=0.0, le=1.0)
    theme: str = "equities"
    theme_label: str = "Bolsas & Resultados"
    pulse_score: float = Field(default=0.0, ge=0.0, le=100.0)
    impact_score: float = Field(default=0.0, ge=0.0, le=100.0)
    corroboration_count: int = 1
    cluster_id: str = ""
    read_minutes: int = 1
    source_tier: str = "Tier 3"
    keywords: list[str] = Field(default_factory=list)
    score_reasons: list[str] = Field(default_factory=list)
    bullet_summary: str = ""
    market_relevance: float = Field(default=0.0, ge=0.0, le=1.0)
    on_topic: bool = True
    relevance_reason: str = ""


def _heuristic_enrich(article: NewsArticle) -> EnrichedArticle:
    """Single-article enrichment (no cross-article context)."""
    text = f"{article.title}. {article.summary_raw}".strip()
    sentiment = analyze_sentiment(text)

    clean_summary = (article.summary_raw or "").strip()
    if clean_summary:
        sentences = [
            s.strip()
            for s in _SENTENCE_SPLIT.split(clean_summary)
            if len(s.strip()) > 20
        ]
        executive_summary = (
            " ".join(sentences[:2])[:280] if sentences else clean_summary[:280]
        )
    else:
        executive_summary = f"[{article.region} - {article.topic}] {article.title}."

    detected: list[Entity] = detect_entities(
        f"{article.title} {article.summary_raw}", limit=6
    )
    entities = [e.symbol for e in detected]
    theme: Theme = classify_theme(article.title, article.summary_raw, article.topic)
    verdict = market_relevance(article.title, article.summary_raw)

    return EnrichedArticle(
        **article.model_dump(),
        executive_summary=executive_summary,
        sentiment=sentiment.label,  # type: ignore[arg-type]
        sentiment_score=sentiment.score,
        entities=entities,
        sentiment_confidence=sentiment.confidence,
        theme=theme.key,
        theme_label=theme.label,
        read_minutes=reading_time_minutes(article),
        keywords=keywords_for(article),
        bullet_summary=first_sentence(article.summary_raw, 190),
        market_relevance=verdict.score,
        on_topic=verdict.on_topic,
        relevance_reason=verdict.reason,
    )


def _apply_scores(
    enriched: list[EnrichedArticle],
    clusters: list[StoryCluster],
    now: datetime | None = None,
) -> None:
    """Attach cluster identity, corroboration and the final scores in place."""
    lead_to_cluster = {id(c.lead): c for c in clusters}
    member_to_cluster: dict[int, StoryCluster] = {}
    for cluster in clusters:
        for member in cluster.members:
            member_to_cluster.setdefault(id(member), cluster)

    for article in enriched:
        cluster = member_to_cluster.get(id(article))
        if cluster is None:
            cluster = lead_to_cluster.get(id(article))
        if cluster is None:
            continue
        article.cluster_id = cluster.cluster_id
        article.corroboration_count = max(1, cluster.corroboration)
        breakdown = score_article(
            article,
            corroboration=article.corroboration_count,
            now=now,
        )
        article.pulse_score = breakdown.pulse_score
        article.impact_score = breakdown.impact_score
        article.source_tier = breakdown.tier
        article.score_reasons = breakdown.reasons


def enrich_articles(
    articles: Sequence[NewsArticle],
    now: datetime | None = None,
) -> list[EnrichedArticle]:
    """Enrich and grade a batch of articles.

    The result is ordered by the same 3-day window used by the feed
    (Today -> Yesterday -> 2 Days Ago) and then by pulse score.
    """
    if not articles:
        return []

    provisional = [_heuristic_enrich(art) for art in articles]
    clusters = cluster_articles(provisional)
    _apply_scores(provisional, clusters, now=now)

    day_rank = {"Today": 0, "Yesterday": 1, "2 Days Ago": 2}
    provisional.sort(
        key=lambda a: (
            day_rank.get(a.day_bucket, 3),
            -a.pulse_score,
            -a.published_at.timestamp(),
        )
    )
    return provisional


def enrich_one(article: NewsArticle) -> EnrichedArticle:
    """Convenience single-article enrichment."""
    return enrich_articles([article])[0]


def cluster_enriched(articles: Sequence[EnrichedArticle]) -> list[StoryCluster]:
    """Cluster already-enriched articles (used by the API and the dashboard)."""
    return cluster_articles(list(articles))


def summarize_themes(articles: Sequence[EnrichedArticle]) -> list[dict[str, Any]]:
    """Per-theme aggregates used by the briefing endpoint and the UI."""
    buckets: dict[str, dict[str, Any]] = {}
    for article in articles:
        theme = theme_for_key(article.theme)
        bucket = buckets.setdefault(
            theme.key,
            {
                "theme": theme.key,
                "label": theme.label,
                "short": theme.short,
                "accent": theme.accent,
                "count": 0,
                "pulse": 0.0,
                "bullish": 0,
                "bearish": 0,
                "neutral": 0,
                "entities": {},
            },
        )
        bucket["count"] += 1
        bucket["pulse"] += article.pulse_score
        key = article.sentiment.lower()
        if key in ("bullish", "bearish", "neutral"):
            bucket[key] += 1
        for symbol in article.entities:
            bucket["entities"][symbol] = bucket["entities"].get(symbol, 0) + 1

    out: list[dict[str, Any]] = []
    for bucket in buckets.values():
        count = max(1, bucket["count"])
        bucket["pulse"] = round(bucket["pulse"] / count, 1)
        bucket["top_entities"] = [
            symbol
            for symbol, _ in sorted(
                bucket["entities"].items(), key=lambda kv: (-kv[1], kv[0])
            )[:6]
        ]
        bucket.pop("entities")
        out.append(bucket)
    out.sort(key=lambda b: (-b["count"], -b["pulse"]))
    return out


# Kept so that the original module-level env lookup behaviour is preserved.
_ = os.getenv("GEMINI_API_KEY") or os.getenv("OPENAI_API_KEY")
