"""Relevance, pulse and impact scoring.

Three distinct questions are answered here:

* **Authority** - how much does this outlet usually matter? (static, per source)
* **Pulse** - how hot is this story right now? (recency x corroboration x salience)
* **Impact** - how much does it matter for a Brazilian investor? (theme, region, entities)

Keeping them separate means a slow-moving but genuinely market-moving story
(fiscal risk) can outrank a fast but trivial one, and both can be explained.
"""

from __future__ import annotations

import math
from dataclasses import dataclass, field
from datetime import UTC, datetime
from functools import lru_cache
from pathlib import Path
from typing import Any

import yaml

from src.core.config import SETTINGS
from src.core.entities import UNIVERSE
from src.core.text import tokenize

_SOURCES_PATH = Path(__file__).resolve().parents[2] / "config" / "sources.yaml"


@lru_cache(maxsize=1)
def _source_authority_table() -> dict[str, tuple[float, str]]:
    """symbol-free map of source name -> (authority 0-1, tier)."""
    table: dict[str, tuple[float, str]] = {}
    try:
        raw = yaml.safe_load(_SOURCES_PATH.read_text(encoding="utf-8")) or {}
    except (OSError, yaml.YAMLError):
        return table

    region_weights = {
        code: float(meta.get("base_weight", 1.0))
        for code, meta in (raw.get("regions") or {}).items()
    }
    for feed in raw.get("feeds") or []:
        name = str(feed.get("name", "")).strip()
        if not name:
            continue
        priority = float(feed.get("priority", 1.0))
        region = str(feed.get("region", "GLOBAL"))
        weight = region_weights.get(region, 1.0)
        product = weight * priority
        authority = max(0.45, min(1.0, product / 2.05))
        if priority >= 1.3:
            tier = "Tier 1"
        elif priority >= 1.15:
            tier = "Tier 2"
        else:
            tier = "Tier 3"
        table[name] = (round(authority, 3), tier)
    return table


def source_authority(source_name: str, region: str = "GLOBAL") -> tuple[float, str]:
    """Return `(authority, tier)` for a source, with sensible fallbacks."""
    table = _source_authority_table()
    if source_name in table:
        return table[source_name]
    fallback = {"BR": (0.85, "Tier 2"), "US": (0.72, "Tier 2"), "GLOBAL": (0.65, "Tier 3")}
    return fallback.get(region, (0.6, "Tier 3"))


@dataclass
class ScoreBreakdown:
    """A transparent, explainable score for one article."""

    pulse_score: float = 0.0
    impact_score: float = 0.0
    recency: float = 0.0
    authority: float = 0.0
    corroboration: float = 0.0
    salience: float = 0.0
    density: float = 0.0
    importance: float = 0.0
    tier: str = "Tier 3"
    reasons: list[str] = field(default_factory=list)


def _hours_since(published_at: datetime | None, now: datetime | None = None) -> float:
    if published_at is None:
        return 48.0
    reference = now or datetime.now(UTC)
    pub = published_at
    if pub.tzinfo is None:
        pub = pub.replace(tzinfo=UTC)
    delta = (reference - pub).total_seconds() / 3600.0
    return max(0.0, delta)


def score_article(
    article: Any,
    corroboration: int = 1,
    now: datetime | None = None,
    half_life_hours: float | None = None,
) -> ScoreBreakdown:
    """Compute the pulse and impact scores for one article."""
    half_life = half_life_hours or SETTINGS.recency_half_life_hours
    breakdown = ScoreBreakdown()

    # --- Recency: exponential decay ---------------------------------------
    age_hours = _hours_since(getattr(article, "published_at", None), now)
    breakdown.recency = round(math.pow(0.5, age_hours / half_life), 4)

    # --- Authority ---------------------------------------------------------
    breakdown.authority, breakdown.tier = source_authority(
        getattr(article, "source_name", ""), getattr(article, "region", "GLOBAL")
    )

    # --- Corroboration: independent outlets carrying the same story ------
    breakdown.corroboration = round(1.0 + 0.28 * math.log2(1 + max(0, corroboration)), 4)

    # --- Salience: how directional is the story ---------------------------
    sentiment_score = float(getattr(article, "sentiment_score", 0.0) or 0.0)
    confidence = float(getattr(article, "sentiment_confidence", 0.0) or 0.0)
    breakdown.salience = round(1.0 + 1.15 * abs(sentiment_score) * max(0.35, confidence), 4)

    # --- Density: is there enough body text to be worth reading -----------
    summary = getattr(article, "summary_raw", "") or ""
    words = len(summary.split())
    breakdown.density = round(min(1.0, words / 90.0), 4)

    # --- Importance: does this theme matter to a Brazilian investor? ------
    theme_importance = 1.0
    theme_key = getattr(article, "theme", None)
    if theme_key:
        from src.core.themes import theme_for_key

        theme_importance = theme_for_key(theme_key).importance
    # Market relevance modulates importance: a story that barely touches
    # markets cannot be a top pulse however fresh it is.
    relevance = float(getattr(article, "market_relevance", 0.0) or 0.0)
    relevance_factor = 0.6 + 0.4 * min(1.0, relevance / 0.45)
    # Normalised to 0-1 so the geometric mean stays inside its range.
    breakdown.importance = round(
        min(1.0, theme_importance * relevance_factor / 1.45), 4
    )

    # --- Pulse: weighted geometric mean over normalised factors ----------
    # Each factor is first squeezed into 0-1. Raw factors sit in narrow bands
    # near 1.0 (a fresh story from a good outlet), and a geometric mean over
    # them collapses to the top of the scale - every story scored 100 and the
    # ranking stopped discriminating. Normalising first restores the spread.
    recency_norm = breakdown.recency
    authority_norm = max(0.0, min(1.0, (breakdown.authority - 0.50) / 0.50))
    corroboration_norm = 0.30 + 0.70 * min(
        1.0, max(0.0, (breakdown.corroboration - 1.0) / 3.0)
    )
    salience_norm = 0.45 + 0.55 * min(1.0, abs(sentiment_score) * 1.3)
    density_norm = max(0.0, min(1.0, breakdown.density))
    importance_norm = max(0.0, min(1.0, breakdown.importance))

    factors = (
        (recency_norm, 1.4),
        (authority_norm, 1.1),
        (corroboration_norm, 1.4),
        (salience_norm, 1.0),
        (density_norm, 0.6),
        (importance_norm, 2.2),
    )
    total_weight = sum(w for _, w in factors)
    log_sum = sum(w * math.log(max(0.05, value)) for value, w in factors)
    geometric = math.exp(log_sum / total_weight)
    # Rescale the useful band onto 0-100 so the score reads well without
    # changing the ordering.
    pulse = 100.0 * max(0.0, min(1.0, (geometric - 0.25) / 0.55))
    breakdown.pulse_score = round(pulse, 1)

    # --- Impact: what does this mean for a Brazilian investor? ------------
    region_boost = {"BR": 1.30, "US": 1.06, "GLOBAL": 0.94}.get(
        getattr(article, "region", "GLOBAL"), 1.0
    )

    entity_weight = 1.0
    for symbol in getattr(article, "entities", []) or []:
        entity = UNIVERSE.get(symbol)
        if entity is None:
            continue
        if entity.kind == "index" and entity.symbol in ("IBOV", "IBOV11"):
            entity_weight = max(entity_weight, 1.35)
        elif entity.kind == "rate" and entity.symbol in ("SELIC", "IPCA", "DI"):
            entity_weight = max(entity_weight, 1.30)
        else:
            entity_weight = max(entity_weight, entity.weight)

    # Normalised against the theoretical maximum so the score does not
    # saturate at 100 for every Brazilian macro story with an anchor.
    impact = (
        100.0
        * theme_importance
        * region_boost
        * entity_weight
        * breakdown.authority
        * (0.35 + 0.65 * breakdown.recency)
        / 2.64
    )
    breakdown.impact_score = round(min(100.0, impact), 1)

    # --- Explainability ----------------------------------------------------
    if corroboration >= 2:
        breakdown.reasons.append(f"Confirmado por {corroboration} veículos")
    if breakdown.tier == "Tier 1":
        breakdown.reasons.append("Fonte Tier 1")
    if abs(sentiment_score) >= 0.3:
        breakdown.reasons.append(
            "Tom direcional forte" if sentiment_score > 0 else "Pressão direcional relevante"
        )
    if entity_weight >= 1.3:
        breakdown.reasons.append("Ativo âncora do Ibovespa/macro")
    if breakdown.recency >= 0.75:
        breakdown.reasons.append("Frescor alto")

    return breakdown


def reading_time_minutes(article: Any) -> int:
    """Estimated reading time in minutes (minimum 1)."""
    text = f"{getattr(article, 'title', '')} {getattr(article, 'summary_raw', '')}"
    words = len(text.split())
    return max(1, math.ceil(words / 200))


def keywords_for(article: Any, limit: int = 6) -> list[str]:
    """Salient keywords for a story, used for chips in the UI."""
    tokens = tokenize(f"{getattr(article, 'title', '')} {getattr(article, 'summary_raw', '')[:200]}")
    counts: dict[str, int] = {}
    for token in tokens:
        counts[token] = counts.get(token, 0) + 1
    ordered = sorted(counts, key=lambda t: (-counts[t], t))
    return ordered[:limit]
