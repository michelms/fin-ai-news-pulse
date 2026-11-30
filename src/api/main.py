from __future__ import annotations

from collections import Counter
from contextlib import asynccontextmanager

from fastapi import Depends, FastAPI, Query
from pydantic import BaseModel
from sqlalchemy.orm import Session

from src.ai.analyzer import EnrichedArticle, enrich_articles
from src.api.database import SessionLocal, query_articles, upsert_articles
from src.ingestion.rss_fetcher import ingest_all_feeds


def get_db():
    db = SessionLocal()
    try:
        yield db
    finally:
        db.close()


@asynccontextmanager
async def lifespan(app: FastAPI):
    # Populate initial feed on startup if DB is empty
    db = SessionLocal()
    try:
        if not query_articles(db, limit=1):
            raw_articles = await ingest_all_feeds()
            enriched = enrich_articles(raw_articles)
            upsert_articles(db, enriched)
    finally:
        db.close()
    yield


app = FastAPI(
    title="Fin-AI News Pulse API",
    description="Brazil-emphasized Economic, AI, and Finance news intelligence API.",
    version="0.1.0",
    lifespan=lifespan,
)


class BriefingResponse(BaseModel):
    total_articles: int
    region_breakdown: dict[str, int]
    topic_breakdown: dict[str, int]
    sentiment_breakdown: dict[str, int]
    top_brazil_headlines: list[EnrichedArticle]
    top_us_global_headlines: list[EnrichedArticle]


@app.get("/health")
def health_check() -> dict[str, str]:
    return {"status": "ok"}


@app.post("/news/refresh")
async def refresh_news(db: Session = Depends(get_db)) -> dict[str, int]:
    raw_articles = await ingest_all_feeds()
    enriched = enrich_articles(raw_articles)
    inserted = upsert_articles(db, enriched)
    return {"fetched": len(raw_articles), "newly_inserted": inserted}


@app.get("/news/feed", response_model=list[EnrichedArticle])
def get_news_feed(
    region: str = Query(default="ALL", description="ALL, BR, US, or GLOBAL"),
    topic: str = Query(default="ALL", description="ALL, Economy, AI, or Finance"),
    q: str | None = Query(default=None, description="Keyword search"),
    limit: int = Query(default=40, ge=1, le=200),
    db: Session = Depends(get_db),
) -> list[EnrichedArticle]:
    return query_articles(db, region=region, topic=topic, search=q, limit=limit)


@app.get("/news/briefing", response_model=BriefingResponse)
def get_executive_briefing(db: Session = Depends(get_db)) -> BriefingResponse:
    all_items = query_articles(db, limit=150)
    br_items = [a for a in all_items if a.region == "BR"][:5]
    intl_items = [a for a in all_items if a.region in ("US", "GLOBAL")][:5]

    return BriefingResponse(
        total_articles=len(all_items),
        region_breakdown=dict(Counter(a.region for a in all_items)),
        topic_breakdown=dict(Counter(a.topic for a in all_items)),
        sentiment_breakdown=dict(Counter(a.sentiment for a in all_items)),
        top_brazil_headlines=br_items,
        top_us_global_headlines=intl_items,
    )