"""FastAPI application for Fin-AI News Pulse.

Endpoints
---------
News
    `GET  /news/feed`        filtered, scored 3-day feed
    `GET  /news/clusters`    the same stories grouped by cross-source clusters
    `GET  /news/themes`      per-theme aggregates
    `GET  /news/briefing`    executive briefing
    `POST /news/refresh`     re-ingest every feed

Market
    `GET  /market/board`     live quotes + risk tone

Editorial
    `POST /editorial/generate`   write a Morning Call / Closing Bell
    `GET  /editorial/latest`     latest saved edition
    `PUT  /editorial/edit`       edit an edition (and learn from the edit)
    `POST /editorial/feedback`   add a manual style note
    `GET  /editorial/rules`      active style memory
"""

from __future__ import annotations

from collections import Counter
from contextlib import asynccontextmanager
from datetime import UTC, datetime, timedelta
from pathlib import Path
from typing import Any

from fastapi import Depends, FastAPI, HTTPException, Query
from fastapi.middleware.cors import CORSMiddleware
from fastapi.responses import FileResponse, PlainTextResponse, RedirectResponse
from fastapi.staticfiles import StaticFiles
from pydantic import BaseModel
from sqlalchemy.orm import Session

from src.ai.analyzer import EnrichedArticle, enrich_articles, summarize_themes
from src.ai.editorial import EditionType, generate_editorial_post
from src.ai.llm import get_client
from src.ai.style_memory import learn_from_edit
from src.api.database import (
    SessionLocal,
    add_editorial_feedback,
    add_style_rule,
    deactivate_style_rule,
    finish_ingestion_run,
    get_latest_editorial_post,
    latest_ingestion_at,
    list_editorial_feedback,
    list_editorial_posts,
    list_editorial_versions,
    list_style_rules,
    query_articles,
    save_editorial_post,
    save_market_snapshot,
    start_ingestion_run,
    upsert_articles,
)
from src.core.clustering import cluster_articles
from src.core.config import SETTINGS
from src.core.market_data import fetch_quotes, market_mood
from src.ingestion.rss_fetcher import ingest_all_feeds_detailed


def get_db():
    db = SessionLocal()
    try:
        yield db
    finally:
        db.close()


def _should_refresh(db: Session) -> bool:
    """True when the cache is empty or the last run is stale."""
    if query_articles(db, limit=1, window_days=0):
        last = latest_ingestion_at(db)
        if last is None:
            return True
        if last.tzinfo is None:
            last = last.replace(tzinfo=UTC)
        age = datetime.now(UTC) - last
        return age > timedelta(minutes=SETTINGS.auto_ingest_stale_minutes)
    return True


async def _refresh(db: Session) -> dict[str, Any]:
    run = start_ingestion_run(db)
    try:
        raw, stats = await ingest_all_feeds_detailed()
        enriched = enrich_articles(raw)
        inserted = upsert_articles(db, enriched)
        finish_ingestion_run(db, run, len(raw), inserted, status="ok")
        return {
            "fetched": len(raw),
            "newly_inserted": inserted,
            "sources": stats,
            "healthy_feeds": sum(1 for s in stats if s.get("ok")),
            "total_feeds": len(stats),
        }
    except Exception as exc:
        finish_ingestion_run(db, run, 0, 0, status="error", detail=str(exc))
        raise


@asynccontextmanager
async def lifespan(app: FastAPI):
    if SETTINGS.auto_ingest:
        db = SessionLocal()
        try:
            if _should_refresh(db):
                try:
                    await _refresh(db)
                except Exception:
                    pass  # the API stays usable even if every feed is down
        finally:
            db.close()
    yield


app = FastAPI(
    title="Fin-AI News Pulse API",
    description=(
        "Brazil-emphasized Economics and Finance + AI news intelligence, "
        "with live market grounding and authorial Morning Call / Closing Bell columns."
    ),
    version="1.0.0",
    lifespan=lifespan,
)

# Local-first tool: the dashboard, the mobile app and the CLI all talk to this
# API, so permissive CORS keeps them from tripping over origin checks.
app.add_middleware(
    CORSMiddleware,
    allow_origins=["*"],
    allow_credentials=False,
    allow_methods=["*"],
    allow_headers=["*"],
)

STATIC_DIR = Path(__file__).resolve().parents[1] / "web" / "static"
if STATIC_DIR.exists():
    app.mount("/pulse/static", StaticFiles(directory=str(STATIC_DIR)), name="pulse-static")


# ---------------------------------------------------------------------------
# Schemas
# ---------------------------------------------------------------------------
class BriefingResponse(BaseModel):
    total_articles: int
    day_breakdown: dict[str, int]
    region_breakdown: dict[str, int]
    topic_breakdown: dict[str, int]
    sentiment_breakdown: dict[str, int]
    top_brazil_headlines: list[EnrichedArticle]
    top_us_global_headlines: list[EnrichedArticle]
    themes: list[dict[str, Any]] = []
    market_mood: dict[str, Any] = {}
    lead: EnrichedArticle | None = None
    generated_at: str = ""


class EditorialResponse(BaseModel):
    id: int
    edition_type: str
    edition_date: str
    headline: str
    body_markdown: str
    feedback_rules: list[str]
    learned_rules: list[str] = []
    provider: str = "offline"
    quality_issues: list[str] = []
    market_snapshot: dict[str, Any] = {}
    sections: list[dict[str, str]] = []
    version: int = 1
    updated_at: str = ""


class EditorialEditRequest(BaseModel):
    edition_type: EditionType
    edition_date: str
    headline: str
    body_markdown: str
    feedback_note: str | None = None
    learn: bool = True


class FeedbackCreateRequest(BaseModel):
    feedback_note: str
    edition_type: str = "ALL"


class RefreshResponse(BaseModel):
    fetched: int
    newly_inserted: int
    healthy_feeds: int = 0
    total_feeds: int = 0
    sources: list[dict[str, Any]] = []


# ---------------------------------------------------------------------------
# Health & news
# ---------------------------------------------------------------------------
@app.get("/", include_in_schema=False)
def root_redirect() -> RedirectResponse:
    """Send browsers straight to the editorial dashboard."""
    return RedirectResponse(url="/pulse")


@app.get("/pulse", include_in_schema=False)
def pulse_dashboard() -> FileResponse:
    """The Fin-AI News Pulse editorial dashboard."""
    return FileResponse(STATIC_DIR / "index.html")


@app.get("/health")
def health_check(db: Session = Depends(get_db)) -> dict[str, Any]:
    client = get_client()
    articles = query_articles(db, limit=1, window_days=0)
    return {
        "status": "ok",
        "version": SETTINGS.app_version,
        "llm_provider": client.provider,
        "articles_cached": len(articles),
        "market_enabled": SETTINGS.market_enabled,
        "last_ingestion": (latest_ingestion_at(db).isoformat() if latest_ingestion_at(db) else None),
    }


@app.post("/news/refresh", response_model=RefreshResponse)
async def refresh_news(db: Session = Depends(get_db)) -> RefreshResponse:
    result = await _refresh(db)
    return RefreshResponse(**result)


@app.get("/news/feed", response_model=list[EnrichedArticle])
def get_news_feed(
    region: str = Query(default="ALL", description="ALL, BR, US or GLOBAL"),
    topic: str = Query(default="ALL", description="ALL, Economics and Finance or AI"),
    theme: str = Query(default="ALL", description="Theme key, e.g. monetary, fiscal, ai_infra"),
    sentiment: str = Query(default="ALL", description="ALL, Bullish, Bearish or Neutral"),
    q: str | None = Query(default=None, description="Keyword or ticker search"),
    min_pulse: float | None = Query(default=None, ge=0, le=100),
    window_days: int = Query(default=3, ge=0, le=30, description="0 = full archive"),
    order_by: str = Query(default="pulse", description="pulse, impact or recency"),
    off_topic: bool = Query(default=False, description="Include non-market stories"),
    limit: int = Query(default=60, ge=1, le=300),
    db: Session = Depends(get_db),
) -> list[EnrichedArticle]:
    return query_articles(
        db,
        region=region,
        topic=topic,
        theme=theme,
        sentiment=sentiment,
        search=q,
        min_pulse=min_pulse,
        window_days=window_days,
        order_by=order_by,
        on_topic_only=not off_topic,
        limit=limit,
    )


@app.get("/news/clusters")
def get_clusters(
    window_days: int = Query(default=3, ge=0, le=30),
    limit: int = Query(default=40, ge=1, le=120),
    db: Session = Depends(get_db),
) -> dict[str, Any]:
    """Group the feed into stories, merging the same story from several outlets."""
    articles = query_articles(db, window_days=window_days, limit=300)
    clusters = cluster_articles(articles)
    return {
        "total_stories": len(clusters),
        "corroborated_stories": sum(1 for c in clusters if c.corroboration > 1),
        "clusters": [c.as_dict() for c in clusters[:limit]],
    }


@app.get("/news/themes")
def get_themes(
    window_days: int = Query(default=3, ge=0, le=30),
    db: Session = Depends(get_db),
) -> dict[str, Any]:
    articles = query_articles(db, window_days=window_days, limit=300)
    return {"themes": summarize_themes(articles)}


@app.get("/news/briefing", response_model=BriefingResponse)
def get_executive_briefing(
    window_days: int = Query(default=3, ge=0, le=30),
    db: Session = Depends(get_db),
) -> BriefingResponse:
    all_items = query_articles(db, window_days=window_days, limit=200)
    br_items = [a for a in all_items if a.region == "BR"][:6]
    intl_items = [a for a in all_items if a.region in ("US", "GLOBAL")][:6]

    quotes = fetch_quotes()
    mood = market_mood(quotes)

    return BriefingResponse(
        total_articles=len(all_items),
        day_breakdown=dict(Counter(a.day_bucket for a in all_items)),
        region_breakdown=dict(Counter(a.region for a in all_items)),
        topic_breakdown=dict(Counter(a.topic for a in all_items)),
        sentiment_breakdown=dict(Counter(a.sentiment for a in all_items)),
        top_brazil_headlines=br_items,
        top_us_global_headlines=intl_items,
        themes=summarize_themes(all_items),
        market_mood=mood,
        lead=all_items[0] if all_items else None,
        generated_at=datetime.now(UTC).isoformat(),
    )


# ---------------------------------------------------------------------------
# Market
# ---------------------------------------------------------------------------
@app.get("/market/board")
def get_market_board(
    refresh: bool = Query(default=False),
    db: Session = Depends(get_db),
) -> dict[str, Any]:
    quotes = fetch_quotes(force=refresh)
    mood = market_mood(quotes)
    try:
        save_market_snapshot(db, {"quotes": [q.as_dict() for q in quotes], "mood": mood})
    except Exception:
        pass
    return {
        "quotes": [q.as_dict() for q in quotes],
        "mood": mood,
        "as_of": mood.get("as_of", ""),
    }


# ---------------------------------------------------------------------------
# Editorial
# ---------------------------------------------------------------------------
def _active_rules(db: Session, edition_type: str) -> tuple[list[str], list[str]]:
    """Return `(explicit notes, learned rules)`."""
    feedback_rows = list_editorial_feedback(db, limit=25)
    explicit = [r.feedback_note for r in reversed(feedback_rows)]
    learned_rows = list_style_rules(db, edition_type=edition_type, limit=20)
    learned = [r.rule for r in reversed(learned_rows)]
    return explicit, learned


@app.post("/editorial/generate", response_model=EditorialResponse)
def create_editorial(
    edition_type: EditionType = Query(default="Morning Call"),
    use_market: bool = Query(default=True),
    db: Session = Depends(get_db),
) -> EditorialResponse:
    articles = query_articles(db, limit=60)
    explicit, learned = _active_rules(db, edition_type)
    quotes = fetch_quotes() if use_market else []

    draft = generate_editorial_post(
        edition_type,
        articles,
        feedback_notes=explicit,
        market_quotes=quotes,
        learned_rules=learned,
    )
    saved = save_editorial_post(
        db,
        edition_type=draft.edition_type,
        edition_date=draft.edition_date,
        headline=draft.headline,
        body_markdown=draft.body_markdown,
        provider=draft.provider,
        quality=draft.quality_issues,
        market_snapshot=draft.market_snapshot,
    )
    return EditorialResponse(
        id=saved.id,
        edition_type=saved.edition_type,
        edition_date=saved.edition_date,
        headline=saved.headline,
        body_markdown=saved.body_markdown,
        feedback_rules=explicit[-12:],
        learned_rules=learned[-12:],
        provider=saved.provider,
        quality_issues=draft.quality_issues,
        market_snapshot=draft.market_snapshot,
        sections=draft.sections,
        version=saved.version or 1,
        updated_at=saved.updated_at.isoformat() if saved.updated_at else "",
    )


@app.get("/editorial/latest", response_model=EditorialResponse)
def read_latest_editorial(
    edition_type: EditionType = Query(default="Morning Call"),
    db: Session = Depends(get_db),
) -> EditorialResponse:
    post = get_latest_editorial_post(db, edition_type)
    if post is None:
        raise HTTPException(status_code=404, detail=f"No {edition_type} generated yet.")
    explicit, learned = _active_rules(db, edition_type)
    return EditorialResponse(
        id=post.id,
        edition_type=post.edition_type,
        edition_date=post.edition_date,
        headline=post.headline,
        body_markdown=post.body_markdown,
        feedback_rules=explicit[-12:],
        learned_rules=learned[-12:],
        provider=post.provider,
        quality_issues=__import__("json").loads(post.quality_json or "[]"),
        market_snapshot=__import__("json").loads(post.market_snapshot_json or "{}"),
        version=post.version or 1,
        updated_at=post.updated_at.isoformat() if post.updated_at else "",
    )


@app.get("/editorial/list")
def list_editorials(
    limit: int = Query(default=30, ge=1, le=100),
    db: Session = Depends(get_db),
) -> dict[str, Any]:
    posts = list_editorial_posts(db, limit=limit)
    return {
        "posts": [
            {
                "id": p.id,
                "edition_type": p.edition_type,
                "edition_date": p.edition_date,
                "headline": p.headline,
                "provider": p.provider,
                "version": p.version or 1,
                "updated_at": p.updated_at.isoformat() if p.updated_at else "",
            }
            for p in posts
        ]
    }


@app.get("/editorial/versions/{post_id}")
def list_versions(
    post_id: int,
    limit: int = Query(default=20, ge=1, le=100),
    db: Session = Depends(get_db),
) -> dict[str, Any]:
    versions = list_editorial_versions(db, post_id, limit=limit)
    return {
        "versions": [
            {
                "id": v.id,
                "headline": v.headline,
                "provider": v.provider,
                "created_at": v.created_at.isoformat() if v.created_at else "",
                "body_markdown": v.body_markdown,
            }
            for v in versions
        ]
    }


@app.put("/editorial/edit", response_model=EditorialResponse)
def edit_editorial(
    payload: EditorialEditRequest,
    db: Session = Depends(get_db),
) -> EditorialResponse:
    """Save an author edit and, optionally, learn style rules from the diff."""
    previous = get_latest_editorial_post(db, payload.edition_type)

    if payload.learn and previous is not None and previous.body_markdown:
        learning = learn_from_edit(previous.body_markdown, payload.body_markdown)
        for rule in learning.rules:
            add_style_rule(db, rule, edition_type=payload.edition_type, source="learned")

    if payload.feedback_note and payload.feedback_note.strip():
        add_editorial_feedback(db, payload.feedback_note, edition_type=payload.edition_type)

    saved = save_editorial_post(
        db,
        edition_type=payload.edition_type,
        edition_date=payload.edition_date,
        headline=payload.headline,
        body_markdown=payload.body_markdown,
        provider="author",
    )
    explicit, learned = _active_rules(db, payload.edition_type)
    return EditorialResponse(
        id=saved.id,
        edition_type=saved.edition_type,
        edition_date=saved.edition_date,
        headline=saved.headline,
        body_markdown=saved.body_markdown,
        feedback_rules=explicit[-12:],
        learned_rules=learned[-12:],
        provider="author",
        quality_issues=[],
        market_snapshot={},
        version=saved.version or 1,
        updated_at=saved.updated_at.isoformat() if saved.updated_at else "",
    )


@app.post("/editorial/feedback")
def submit_feedback(
    payload: FeedbackCreateRequest,
    db: Session = Depends(get_db),
) -> dict[str, str]:
    rec = add_editorial_feedback(db, payload.feedback_note, edition_type=payload.edition_type)
    return {"status": "saved", "feedback_note": rec.feedback_note}


@app.get("/editorial/rules")
def list_rules(
    edition_type: str = Query(default="ALL"),
    db: Session = Depends(get_db),
) -> dict[str, Any]:
    rules = list_style_rules(db, edition_type=edition_type, limit=50)
    return {
        "rules": [
            {
                "id": r.id,
                "rule": r.rule,
                "edition_type": r.edition_type,
                "source": r.source,
                "created_at": r.created_at.isoformat() if r.created_at else "",
            }
            for r in rules
        ]
    }


@app.delete("/editorial/rules/{rule_id}")
def delete_rule(rule_id: int, db: Session = Depends(get_db)) -> dict[str, Any]:
    ok = deactivate_style_rule(db, rule_id)
    if not ok:
        raise HTTPException(status_code=404, detail="Rule not found.")
    return {"status": "deactivated", "id": rule_id}


@app.get("/export/editorial.md", response_class=PlainTextResponse)
def export_editorial(
    edition_type: EditionType = Query(default="Morning Call"),
    db: Session = Depends(get_db),
) -> str:
    """Export the latest edition as Markdown for sharing."""
    post = get_latest_editorial_post(db, edition_type)
    if post is None:
        raise HTTPException(status_code=404, detail=f"No {edition_type} generated yet.")
    # The stored body already carries the headline and the edition line.
    return post.body_markdown
