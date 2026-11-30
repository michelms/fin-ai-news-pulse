from __future__ import annotations

import os
import re
from typing import Literal

from pydantic import BaseModel, Field

from src.ingestion.models import NewsArticle

SentimentLabel = Literal["Bullish", "Bearish", "Neutral"]

BULLISH_TERMS = (
    "alta",
    "sobe",
    "subida",
    "lucro",
    "recorde",
    "corte de juros",
    "queda da selic",
    "crescimento",
    "avança",
    "rali",
    "rally",
    "surge",
    "beat",
    "growth",
    "rate cut",
    "approval",
    "expansion",
    "upgrade",
)

BEARISH_TERMS = (
    "queda",
    "cai",
    "tombo",
    "prejuízo",
    "risco fiscal",
    "inflação acelera",
    "alta da selic",
    "crise",
    "déficit",
    "recessão",
    "plunge",
    "slump",
    "miss",
    "recession",
    "rate hike",
    "default",
    "downgrade",
    "tariff",
)

TICKER_RE = re.compile(r"\b([A-Z]{4}[3456]|PETR4|VALE3|ITUB4|BBDC4|WEGE3|NVDA|MSFT|AAPL|GOOGL|AMZN|META|BTC|ETH|IBOV|S&P|SELIC|IPCA|CDI|FED|BCB)\b")


class EnrichedArticle(NewsArticle):
    executive_summary: str
    sentiment: SentimentLabel = "Neutral"
    sentiment_score: float = Field(default=0.0, ge=-1.0, le=1.0)
    entities: list[str] = Field(default_factory=list)


def _heuristic_enrich(article: NewsArticle) -> EnrichedArticle:
    text = f"{article.title}. {article.summary_raw}".strip()
    lower = text.lower()

    bull_hits = sum(1 for term in BULLISH_TERMS if term in lower)
    bear_hits = sum(1 for term in BEARISH_TERMS if term in lower)
    net = bull_hits - bear_hits

    if net > 0:
        sentiment: SentimentLabel = "Bullish"
        score = min(1.0, round(0.25 * net, 2))
    elif net < 0:
        sentiment = "Bearish"
        score = max(-1.0, round(0.25 * net, 2))
    else:
        sentiment = "Neutral"
        score = 0.0

    # Build a crisp 1-2 sentence executive takeaway
    clean_summary = article.summary_raw.strip()
    if clean_summary:
        sentences = [s.strip() for s in re.split(r"(?<=[.!?])\s+", clean_summary) if len(s.strip()) > 20]
        exec_summary = " ".join(sentences[:2])[:280] if sentences else clean_summary[:280]
    else:
        exec_summary = f"[{article.region} • {article.topic}] {article.title}."

    entities = sorted(set(TICKER_RE.findall(f"{article.title} {article.summary_raw}".upper())))[:6]

    return EnrichedArticle(
        **article.model_dump(),
        executive_summary=exec_summary,
        sentiment=sentiment,
        sentiment_score=score,
        entities=entities,
    )


def enrich_articles(articles: list[NewsArticle]) -> list[EnrichedArticle]:
    """Enrich articles with executive summary, sentiment, and extracted market entities."""
    # Placeholder hook for optional external LLM API key in .env; defaults to fast deterministic NLP
    _ = os.getenv("GEMINI_API_KEY") or os.getenv("OPENAI_API_KEY")
    return [_heuristic_enrich(art) for art in articles]