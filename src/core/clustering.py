"""Cross-source story clustering.

When five outlets cover the same Copom decision, the feed should show one
cluster with five sources - not five near-identical cards. Clustering also
yields a free signal: a story corroborated by many independent outlets is
usually more important than a single-outlet scoop.
"""

from __future__ import annotations

import hashlib
from collections.abc import Sequence
from dataclasses import dataclass, field
from typing import Any

from src.core.entities import detect_entities
from src.core.text import build_idf, cosine, tokenize, weighted_vector


@dataclass
class StoryCluster:
    """A group of articles covering the same underlying story."""

    cluster_id: str
    theme: str
    lead: Any
    members: list[Any] = field(default_factory=list)
    sources: list[str] = field(default_factory=list)
    regions: list[str] = field(default_factory=list)
    entities: list[str] = field(default_factory=list)
    similarity: float = 0.0

    @property
    def corroboration(self) -> int:
        """Number of distinct outlets carrying the story."""
        return len(self.sources)

    @property
    def size(self) -> int:
        return len(self.members)

    @property
    def is_duplicate(self) -> bool:
        """True when several outlets carry the same story."""
        return self.corroboration >= 2

    @property
    def avg_sentiment(self) -> str:
        from src.core.sentiment import analyze

        scores: list[float] = []
        for member in self.members:
            text = f"{getattr(member, 'title', '')} {getattr(member, 'summary_raw', '')}"
            scores.append(analyze(text).score)
        if not scores:
            return "Neutral"
        avg = sum(scores) / len(scores)
        if avg > 0.15:
            return "Bullish"
        if avg < -0.15:
            return "Bearish"
        return "Neutral"

    def as_dict(self) -> dict[str, Any]:
        return {
            "cluster_id": self.cluster_id,
            "theme": self.theme,
            "title": getattr(self.lead, "title", ""),
            "summary": getattr(self.lead, "executive_summary", ""),
            "url": getattr(self.lead, "url", ""),
            "sources": self.sources,
            "regions": self.regions,
            "entities": self.entities,
            "corroboration": self.corroboration,
            "sentiment": self.avg_sentiment,
            "published_at": getattr(self.lead, "published_at", None),
            "members": [
                {
                    "title": getattr(m, "title", ""),
                    "url": getattr(m, "url", ""),
                    "source_name": getattr(m, "source_name", ""),
                    "region": getattr(m, "region", ""),
                    "published_at": getattr(m, "published_at", None),
                    "relevance_score": getattr(m, "relevance_score", 0.0),
                }
                for m in self.members
            ],
        }


def _cluster_id(lead: Any) -> str:
    raw = f"{getattr(lead, 'title', '')}|{getattr(lead, 'url', '')}"
    return hashlib.sha256(raw.encode("utf-8")).hexdigest()[:12]


def cluster_articles(
    articles: Sequence[Any],
    threshold: float = 0.22,
) -> list[StoryCluster]:
    """Group articles that cover the same story.

    Two articles join the same cluster when their IDF-weighted title tokens are
    similar enough *and* they share at least one financial entity, or when the
    title similarity alone is very high.
    """
    if not articles:
        return []

    docs = [tokenize(f"{getattr(a, 'title', '')} {getattr(a, 'summary_raw', '')[:160]}") for a in articles]
    idf = build_idf(docs)
    vectors = [weighted_vector(doc, idf) for doc in docs]

    ent_sets: list[set[str]] = []
    for article in articles:
        text = f"{getattr(article, 'title', '')} {getattr(article, 'summary_raw', '')[:220]}"
        ent_sets.append({e.symbol for e in detect_entities(text, limit=8)})

    # Union-find over pairwise links.
    parent = list(range(len(articles)))

    def find(x: int) -> int:
        while parent[x] != x:
            parent[x] = parent[parent[x]]
            x = parent[x]
        return x

    def union(a: int, b: int) -> None:
        ra, rb = find(a), find(b)
        if ra != rb:
            parent[rb] = ra

    best_link: dict[tuple[int, int], float] = {}
    for i in range(len(articles)):
        for j in range(i + 1, len(articles)):
            sim = cosine(vectors[i], vectors[j])
            if sim < threshold * 0.55:
                continue
            shared = ent_sets[i] & ent_sets[j]
            if shared:
                union(i, j)
                best_link[(i, j)] = max(best_link.get((i, j), 0.0), sim)
            elif sim >= threshold * 1.5:
                union(i, j)
                best_link[(i, j)] = max(best_link.get((i, j), 0.0), sim)

    groups: dict[int, list[int]] = {}
    for idx in range(len(articles)):
        groups.setdefault(find(idx), []).append(idx)

    clusters: list[StoryCluster] = []
    for members_idx in groups.values():
        members = [articles[i] for i in members_idx]
        # Lead = highest relevance, tie-broken by recency (published_at).
        members_sorted = sorted(
            members,
            key=lambda a: (
                -getattr(a, "relevance_score", 0.0),
                -_timestamp(a),
            ),
        )
        lead = members_sorted[0]
        sources: list[str] = []
        regions: list[str] = []
        for member in members:
            name = getattr(member, "source_name", "")
            if name and name not in sources:
                sources.append(name)
            region = getattr(member, "region", "")
            if region and region not in regions:
                regions.append(region)

        entities: list[str] = []
        for member in members:
            for symbol in getattr(member, "entities", []) or []:
                if symbol not in entities:
                    entities.append(symbol)
        entities = entities[:8]

        similarity = 0.0
        if len(members_idx) > 1:
            sims = [
                best_link.get((min(i, j), max(i, j)), 0.0)
                for a_i, i in enumerate(members_idx)
                for j in members_idx[a_i + 1 :]
            ]
            similarity = round(sum(sims) / len(sims), 3) if sims else 0.0

        clusters.append(
            StoryCluster(
                cluster_id=_cluster_id(lead),
                theme=getattr(lead, "theme", "equities"),
                lead=lead,
                members=members_sorted,
                sources=sources,
                regions=regions,
                entities=entities,
                similarity=similarity,
            )
        )

    clusters.sort(
        key=lambda c: (-len(c.sources), -getattr(c.lead, "relevance_score", 0.0))
    )
    return clusters


def _timestamp(article: Any) -> float:
    published = getattr(article, "published_at", None)
    if published is None:
        return 0.0
    try:
        return published.timestamp()
    except (AttributeError, TypeError, ValueError):
        return 0.0
