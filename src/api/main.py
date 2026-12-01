from __future__ import annotations

from collections import Counter
from contextlib import asynccontextmanager

from fastapi import Depends, FastAPI, HTTPException, Query
from pydantic import BaseModel
from sqlalchemy.orm import Session

from src.ai.analyzer import EnrichedArticle, enrich_articles
from src.ai.editorial import EditionType, generate_editorial_post
from src.api.database import (
    SessionLocal,
    add_editorial_feedback,
    get_latest_editorial_post,
    list_editorial_feedback,
    query_articles,
    save_editorial_post,
    upsert_articles,
)
from src.ingestion.rss_fetcher import ingest_all_feeds


def get_db():
    db = SessionLocal()
    try:
        yield db
    finally:
        db.close()


@asynccontextmanager
async def lifespan(app: FastAPI):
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
    description="Brazil-emphasized Economics and Finance + AI news intelligence & editorial API.",
    version="0.2.0",
    lifespan=lifespan,
)


class BriefingResponse(BaseModel):
    total_articles: int
    day_breakdown: dict[str, int]
    region_breakdown: dict[str, int]
    topic_breakdown: dict[str, int]
    sentiment_breakdown: dict[str, int]
    top_brazil_headlines: list[EnrichedArticle]
    top_us_global_headlines: list[EnrichedArticle]


class EditorialResponse(BaseModel):
    id: int
    edition_type: str
    edition_date: str
    headline: str
    body_markdown: str
    feedback_rules: list[str]


class EditorialEditRequest(BaseModel):
    edition_type: EditionType
    edition_date: str
    headline: str
    body_markdown: str
    feedback_note: str | None = None


class FeedbackCreateRequest(BaseModel):
    feedback_note: str
    edition_type: str = "ALL"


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
    topic: str = Query(default="ALL", description="ALL, Economics and Finance, or AI"),
    q: str | None = Query(default=None, description="Keyword search"),
    limit: int = Query(default=60, ge=1, le=200),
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
        day_breakdown=dict(Counter(a.day_bucket for a in all_items)),
        region_breakdown=dict(Counter(a.region for a in all_items)),
        topic_breakdown=dict(Counter(a.topic for a in all_items)),
        sentiment_breakdown=dict(Counter(a.sentiment for a in all_items)),
        top_brazil_headlines=br_items,
        top_us_global_headlines=intl_items,
    )


@app.post("/editorial/generate", response_model=EditorialResponse)
def create_editorial(
    edition_type: EditionType = Query(default="Morning Call"),
    db: Session = Depends(get_db),
) -> EditorialResponse:
    articles = query_articles(db, limit=40)
    feedback_rows = list_editorial_feedback(db, limit=15)
    notes = [r.feedback_note for r in reversed(feedback_rows)]

    draft = generate_editorial_post(edition_type, articles, feedback_notes=notes)
    saved = save_editorial_post(
        db,
        edition_type=draft.edition_type,
        edition_date=draft.edition_date,
        headline=draft.headline,
        body_markdown=draft.body_markdown,
    )
    return EditorialResponse(
        id=saved.id,
        edition_type=saved.edition_type,
        edition_date=saved.edition_date,
        headline=saved.headline,
        body_markdown=saved.body_markdown,
        feedback_rules=notes,
    )


@app.get("/editorial/latest", response_model=EditorialResponse)
def read_latest_editorial(
    edition_type: EditionType = Query(default="Morning Call"),
    db: Session = Depends(get_db),
) -> EditorialResponse:
    post = get_latest_editorial_post(db, edition_type)
    if post is None:
        raise HTTPException(status_code=404, detail=f"No {edition_type} generated yet.")
    notes = [r.feedback_note for r in reversed(list_editorial_feedback(db, limit=15))]
    return EditorialResponse(
        id=post.id,
        edition_type=post.edition_type,
        edition_date=post.edition_date,
        headline=post.headline,
        body_markdown=post.body_markdown,
        feedback_rules=notes,
    )


@app.put("/editorial/edit", response_model=EditorialResponse)
def edit_editorial(
    payload: EditorialEditRequest,
    db: Session = Depends(get_db),
) -> EditorialResponse:
    if payload.feedback_note and payload.feedback_note.strip():
        add_editorial_feedback(db, payload.feedback_note, edition_type=payload.edition_type)
    saved = save_editorial_post(
        db,
        edition_type=payload.edition_type,
        edition_date=payload.edition_date,
        headline=payload.headline,
        body_markdown=payload.body_markdown,
    )
    notes = [r.feedback_note for r in reversed(list_editorial_feedback(db, limit=15))]
    return EditorialResponse(
        id=saved.id,
        edition_type=saved.edition_type,
        edition_date=saved.edition_date,
        headline=saved.headline,
        body_markdown=saved.body_markdown,
        feedback_rules=notes,
    )


@app.post("/editorial/feedback")
def submit_feedback(
    payload: FeedbackCreateRequest,
    db: Session = Depends(get_db),
) -> dict[str, str]:
    rec = add_editorial_feedback(db, payload.feedback_note, edition_type=payload.edition_type)
    return {"status": "saved", "feedback_note": rec.feedback_note}