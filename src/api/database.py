"""Persistence layer.

Holds ingested articles, generated editions, the author's manual feedback, the
rules learned from their edits, ingestion run history and market snapshots.

The schema is additive and migrated in place: new columns are attached to
existing tables at startup, so an older local database keeps working.
"""

from __future__ import annotations

import json
from collections.abc import Iterable
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

from sqlalchemy import (
    Boolean,
    Float,
    Integer,
    String,
    Text,
    create_engine,
    inspect,
    select,
    text,
)
from sqlalchemy.orm import DeclarativeBase, Mapped, Session, mapped_column, sessionmaker
from sqlalchemy.types import TypeDecorator

from src.ai.analyzer import EnrichedArticle
from src.core.config import SETTINGS
from src.ingestion.models import DayBucket
from src.ingestion.rss_fetcher import resolve_day_bucket

DB_PATH = SETTINGS.db_path
DAY_ORDER: dict[DayBucket, int] = {"Today": 0, "Yesterday": 1, "2 Days Ago": 2}


class UTCDateTime(TypeDecorator):
    """Timestamps stored as naive UTC and returned as aware UTC.

    SQLite's DATETIME has no timezone support and SQLAlchemy's driver
    converts aware values to the *machine's* local time before storing them,
    silently shifting every timestamp by the host's UTC offset. That shift is
    enough to move a story across the Sao Paulo day boundary and mis-bucket
    it, so timestamps are normalised to UTC on the way in and back on the way
    out.
    """

    impl = String(32)
    cache_ok = True

    def process_bind_param(self, value, dialect):
        if value is None:
            return None
        if value.tzinfo is None:
            value = value.replace(tzinfo=UTC)
        # Fixed-width ISO-8601 in UTC: sorts chronologically as text and is
        # immune to the driver's local-time conversion.
        return value.astimezone(UTC).isoformat(timespec="microseconds")

    def process_result_value(self, value, dialect):
        if value is None:
            return None
        if isinstance(value, str):
            parsed = datetime.fromisoformat(value)
        else:
            parsed = value
        if parsed.tzinfo is None:
            parsed = parsed.replace(tzinfo=UTC)
        return parsed.astimezone(UTC)


class Base(DeclarativeBase):
    pass


class ArticleRecord(Base):
    __tablename__ = "articles"

    article_id: Mapped[str] = mapped_column(String(32), primary_key=True)
    title: Mapped[str] = mapped_column(String(500), nullable=False)
    url: Mapped[str] = mapped_column(String(1000), nullable=False)
    source_name: Mapped[str] = mapped_column(String(120), nullable=False)
    region: Mapped[str] = mapped_column(String(16), index=True, nullable=False)
    topic: Mapped[str] = mapped_column(String(48), index=True, nullable=False)
    summary_raw: Mapped[str] = mapped_column(Text, default="")
    executive_summary: Mapped[str] = mapped_column(Text, default="")
    sentiment: Mapped[str] = mapped_column(String(16), default="Neutral")
    sentiment_score: Mapped[float] = mapped_column(Float, default=0.0)
    entities_json: Mapped[str] = mapped_column(Text, default="[]")
    relevance_score: Mapped[float] = mapped_column(Float, default=1.0, index=True)
    published_at: Mapped[datetime] = mapped_column(UTCDateTime, index=True)

    # --- v1.0 intelligence columns ---------------------------------------
    theme: Mapped[str] = mapped_column(String(32), default="equities", index=True)
    pulse_score: Mapped[float] = mapped_column(Float, default=0.0, index=True)
    impact_score: Mapped[float] = mapped_column(Float, default=0.0, index=True)
    corroboration_count: Mapped[int] = mapped_column(Integer, default=1)
    cluster_id: Mapped[str] = mapped_column(String(32), default="", index=True)
    sentiment_confidence: Mapped[float] = mapped_column(Float, default=0.0)
    read_minutes: Mapped[int] = mapped_column(Integer, default=1)
    source_tier: Mapped[str] = mapped_column(String(16), default="Tier 3")
    keywords_json: Mapped[str] = mapped_column(Text, default="[]")
    score_reasons_json: Mapped[str] = mapped_column(Text, default="[]")
    bullet_summary: Mapped[str] = mapped_column(Text, default="")
    market_relevance: Mapped[float] = mapped_column(Float, default=0.0)
    on_topic: Mapped[bool] = mapped_column(Boolean, default=True, index=True)
    relevance_reason: Mapped[str] = mapped_column(String(120), default="")


class EditorialPostRecord(Base):
    __tablename__ = "editorial_posts"

    id: Mapped[int] = mapped_column(Integer, primary_key=True, autoincrement=True)
    edition_type: Mapped[str] = mapped_column(String(32), index=True, nullable=False)
    edition_date: Mapped[str] = mapped_column(String(16), index=True, nullable=False)
    headline: Mapped[str] = mapped_column(String(300), nullable=False)
    body_markdown: Mapped[str] = mapped_column(Text, nullable=False)
    updated_at: Mapped[datetime] = mapped_column(
        UTCDateTime, default=lambda: datetime.now(UTC)
    )
    provider: Mapped[str] = mapped_column(String(32), default="offline")
    quality_json: Mapped[str] = mapped_column(Text, default="[]")
    market_snapshot_json: Mapped[str] = mapped_column(Text, default="{}")
    version: Mapped[int] = mapped_column(Integer, default=1)


class EditorialPostVersion(Base):
    """Every saved revision, so the author can see how an edition evolved."""

    __tablename__ = "editorial_post_versions"

    id: Mapped[int] = mapped_column(Integer, primary_key=True, autoincrement=True)
    post_id: Mapped[int] = mapped_column(Integer, index=True, nullable=False)
    headline: Mapped[str] = mapped_column(String(300), default="")
    body_markdown: Mapped[str] = mapped_column(Text, default="")
    provider: Mapped[str] = mapped_column(String(32), default="offline")
    created_at: Mapped[datetime] = mapped_column(
        UTCDateTime, default=lambda: datetime.now(UTC)
    )


class EditorialFeedbackRecord(Base):
    __tablename__ = "editorial_feedback"

    id: Mapped[int] = mapped_column(Integer, primary_key=True, autoincrement=True)
    edition_type: Mapped[str] = mapped_column(String(32), default="ALL")
    feedback_note: Mapped[str] = mapped_column(Text, nullable=False)
    created_at: Mapped[datetime] = mapped_column(
        UTCDateTime, default=lambda: datetime.now(UTC)
    )


class EditorialStyleRule(Base):
    """Rules the engine learned from the author's edits (not manual notes)."""

    __tablename__ = "editorial_style_rules"

    id: Mapped[int] = mapped_column(Integer, primary_key=True, autoincrement=True)
    rule: Mapped[str] = mapped_column(Text, nullable=False)
    edition_type: Mapped[str] = mapped_column(String(32), default="ALL", index=True)
    source: Mapped[str] = mapped_column(String(16), default="learned")
    active: Mapped[bool] = mapped_column(Boolean, default=True, index=True)
    created_at: Mapped[datetime] = mapped_column(
        UTCDateTime, default=lambda: datetime.now(UTC)
    )


class IngestionRunRecord(Base):
    """Audit trail of ingestion runs - useful for spotting a broken feed."""

    __tablename__ = "ingestion_runs"

    id: Mapped[int] = mapped_column(Integer, primary_key=True, autoincrement=True)
    started_at: Mapped[datetime] = mapped_column(
        UTCDateTime, default=lambda: datetime.now(UTC)
    )
    finished_at: Mapped[datetime | None] = mapped_column(UTCDateTime, nullable=True)
    fetched: Mapped[int] = mapped_column(Integer, default=0)
    inserted: Mapped[int] = mapped_column(Integer, default=0)
    status: Mapped[str] = mapped_column(String(16), default="running")
    detail: Mapped[str] = mapped_column(Text, default="")


class MarketSnapshotRecord(Base):
    """Historical market board captures, for later comparison."""

    __tablename__ = "market_snapshots"

    id: Mapped[int] = mapped_column(Integer, primary_key=True, autoincrement=True)
    captured_at: Mapped[datetime] = mapped_column(
        UTCDateTime, default=lambda: datetime.now(UTC), index=True
    )
    payload_json: Mapped[str] = mapped_column(Text, default="{}")


def get_engine(db_url: str | None = None):
    """Create the engine, the schema and run the additive migration."""
    if db_url is None:
        SETTINGS.data_dir.mkdir(parents=True, exist_ok=True)
        db_url = f"sqlite:///{DB_PATH.as_posix()}"
    engine = create_engine(db_url, connect_args={"check_same_thread": False})
    Base.metadata.create_all(engine)
    _migrate(engine)
    return engine


def _migrate(engine) -> None:
    """Attach any missing v1.0 columns to an existing database."""
    new_columns: dict[str, dict[str, str]] = {
        "articles": {
            "theme": "VARCHAR(32) DEFAULT 'equities'",
            "pulse_score": "FLOAT DEFAULT 0.0",
            "impact_score": "FLOAT DEFAULT 0.0",
            "corroboration_count": "INTEGER DEFAULT 1",
            "cluster_id": "VARCHAR(32) DEFAULT ''",
            "sentiment_confidence": "FLOAT DEFAULT 0.0",
            "read_minutes": "INTEGER DEFAULT 1",
            "source_tier": "VARCHAR(16) DEFAULT 'Tier 3'",
            "keywords_json": "TEXT DEFAULT '[]'",
            "score_reasons_json": "TEXT DEFAULT '[]'",
            "bullet_summary": "TEXT DEFAULT ''",
            "market_relevance": "FLOAT DEFAULT 0.0",
            "on_topic": "BOOLEAN DEFAULT 1",
            "relevance_reason": "VARCHAR(120) DEFAULT ''",
        },
        "editorial_posts": {
            "provider": "VARCHAR(32) DEFAULT 'offline'",
            "quality_json": "TEXT DEFAULT '[]'",
            "market_snapshot_json": "TEXT DEFAULT '{}'",
            "version": "INTEGER DEFAULT 1",
        },
    }
    inspector = inspect(engine)
    with engine.begin() as connection:
        for table, columns in new_columns.items():
            if table not in inspector.get_table_names():
                continue
            existing = {c["name"] for c in inspector.get_columns(table)}
            for name, ddl in columns.items():
                if name not in existing:
                    connection.execute(text(f"ALTER TABLE {table} ADD COLUMN {name} {ddl}"))


SessionLocal = sessionmaker(bind=get_engine(), autoflush=False, autocommit=False)


# ---------------------------------------------------------------------------
# Articles
# ---------------------------------------------------------------------------
def upsert_articles(session: Session, articles: Iterable[EnrichedArticle]) -> int:
    """Insert new articles; existing ones are left untouched."""
    inserted = 0
    for art in articles:
        existing = session.get(ArticleRecord, art.article_id)
        if existing is None:
            session.add(
                ArticleRecord(
                    article_id=art.article_id,
                    title=art.title,
                    url=art.url,
                    source_name=art.source_name,
                    region=art.region,
                    topic=art.topic,
                    summary_raw=art.summary_raw,
                    executive_summary=art.executive_summary,
                    sentiment=art.sentiment,
                    sentiment_score=art.sentiment_score,
                    entities_json=json.dumps(art.entities, ensure_ascii=False),
                    relevance_score=art.relevance_score,
                    published_at=art.published_at,
                    theme=art.theme,
                    pulse_score=art.pulse_score,
                    impact_score=art.impact_score,
                    corroboration_count=art.corroboration_count,
                    cluster_id=art.cluster_id,
                    sentiment_confidence=art.sentiment_confidence,
                    read_minutes=art.read_minutes,
                    source_tier=art.source_tier,
                    keywords_json=json.dumps(art.keywords, ensure_ascii=False),
                    score_reasons_json=json.dumps(art.score_reasons, ensure_ascii=False),
                    bullet_summary=art.bullet_summary,
                    market_relevance=art.market_relevance,
                    on_topic=art.on_topic,
                    relevance_reason=art.relevance_reason,
                )
            )
            inserted += 1
    session.commit()
    return inserted


def _row_to_article(r) -> EnrichedArticle:
    pub_dt = r.published_at
    if pub_dt.tzinfo is None:
        pub_dt = pub_dt.replace(tzinfo=UTC)
    bucket = resolve_day_bucket(pub_dt)
    norm_topic = (
        "Economics and Finance"
        if r.topic in ("Economy", "Finance", "Economics and Finance")
        else "AI"
    )
    return EnrichedArticle(
        title=r.title,
        url=r.url,
        source_name=r.source_name,
        region=r.region,
        topic=norm_topic,
        summary_raw=r.summary_raw,
        published_at=pub_dt,
        relevance_score=r.relevance_score,
        day_bucket=bucket or "2 Days Ago",
        executive_summary=r.executive_summary,
        sentiment=r.sentiment,
        sentiment_score=r.sentiment_score,
        entities=json.loads(r.entities_json or "[]"),
        sentiment_confidence=r.sentiment_confidence or 0.0,
        theme=r.theme or "equities",
        theme_label=_theme_label(r.theme),
        pulse_score=r.pulse_score or 0.0,
        impact_score=r.impact_score or 0.0,
        corroboration_count=r.corroboration_count or 1,
        cluster_id=r.cluster_id or "",
        read_minutes=r.read_minutes or 1,
        source_tier=r.source_tier or "Tier 3",
        keywords=json.loads(r.keywords_json or "[]"),
        score_reasons=json.loads(r.score_reasons_json or "[]"),
        bullet_summary=r.bullet_summary or "",
        market_relevance=r.market_relevance or 0.0,
        on_topic=bool(r.on_topic) if r.on_topic is not None else True,
        relevance_reason=r.relevance_reason or "",
    )


def _theme_label(key: str | None) -> str:
    from src.core.themes import theme_for_key

    return theme_for_key(key or "").label


def query_articles(
    session: Session,
    region: str | None = None,
    topic: str | None = None,
    theme: str | None = None,
    sentiment: str | None = None,
    search: str | None = None,
    min_pulse: float | None = None,
    window_days: int = 3,
    order_by: str = "pulse",
    on_topic_only: bool = True,
    limit: int = 100,
) -> list[EnrichedArticle]:
    """Query the feed.

    `window_days=3` (the default) keeps the original Today / Yesterday /
    2 Days Ago behaviour. `window_days=0` returns the full archive.
    """
    stmt = select(ArticleRecord)
    if region and region != "ALL":
        stmt = stmt.where(ArticleRecord.region == region)
    if topic and topic != "ALL":
        if topic == "Economics and Finance":
            stmt = stmt.where(
                ArticleRecord.topic.in_(["Economics and Finance", "Economy", "Finance"])
            )
        else:
            stmt = stmt.where(ArticleRecord.topic == topic)
    if theme and theme != "ALL":
        stmt = stmt.where(ArticleRecord.theme == theme)
    if sentiment and sentiment != "ALL":
        stmt = stmt.where(ArticleRecord.sentiment == sentiment)
    if search:
        pattern = f"%{search.strip()}%"
        stmt = stmt.where(
            ArticleRecord.title.ilike(pattern)
            | ArticleRecord.executive_summary.ilike(pattern)
            | ArticleRecord.entities_json.ilike(pattern)
        )
    if min_pulse is not None:
        stmt = stmt.where(ArticleRecord.pulse_score >= min_pulse)
    if on_topic_only:
        stmt = stmt.where(ArticleRecord.on_topic.is_(True))

    rows = session.scalars(stmt).all()

    results: list[EnrichedArticle] = []
    for r in rows:
        article = _row_to_article(r)
        if window_days and window_days > 0:
            live_bucket = resolve_day_bucket(article.published_at)
            if live_bucket is None:
                continue
            article.day_bucket = live_bucket
        results.append(article)

    if order_by == "recency":
        results.sort(key=lambda a: (DAY_ORDER.get(a.day_bucket, 3), -a.published_at.timestamp()))
    elif order_by == "impact":
        results.sort(key=lambda a: (DAY_ORDER.get(a.day_bucket, 3), -a.impact_score))
    else:
        results.sort(
            key=lambda a: (
                DAY_ORDER.get(a.day_bucket, 3),
                -a.pulse_score,
                -a.published_at.timestamp(),
            )
        )
    return results[:limit]


def count_articles(session: Session) -> int:
    return int(session.scalar(select(func_count()) ) or 0)


def func_count():
    from sqlalchemy import func

    return func.count(ArticleRecord.article_id)


# ---------------------------------------------------------------------------
# Editorial
# ---------------------------------------------------------------------------
def save_editorial_post(
    session: Session,
    edition_type: str,
    edition_date: str,
    headline: str,
    body_markdown: str,
    provider: str = "offline",
    quality: list[str] | None = None,
    market_snapshot: dict[str, Any] | None = None,
) -> EditorialPostRecord:
    """Create or update the edition for a given type and date."""
    stmt = (
        select(EditorialPostRecord)
        .where(
            EditorialPostRecord.edition_type == edition_type,
            EditorialPostRecord.edition_date == edition_date,
        )
        .order_by(EditorialPostRecord.id.desc())
    )
    existing = session.scalars(stmt).first()
    if existing:
        session.add(
            EditorialPostVersion(
                post_id=existing.id,
                headline=existing.headline,
                body_markdown=existing.body_markdown,
                provider=existing.provider,
            )
        )
        existing.headline = headline
        existing.body_markdown = body_markdown
        existing.provider = provider
        existing.quality_json = json.dumps(quality or [], ensure_ascii=False)
        existing.market_snapshot_json = json.dumps(market_snapshot or {}, ensure_ascii=False)
        existing.updated_at = datetime.now(UTC)
        existing.version = (existing.version or 1) + 1
        session.commit()
        session.refresh(existing)
        return existing

    post = EditorialPostRecord(
        edition_type=edition_type,
        edition_date=edition_date,
        headline=headline,
        body_markdown=body_markdown,
        provider=provider,
        quality_json=json.dumps(quality or [], ensure_ascii=False),
        market_snapshot_json=json.dumps(market_snapshot or {}, ensure_ascii=False),
    )
    session.add(post)
    session.commit()
    session.refresh(post)
    return post


def get_latest_editorial_post(
    session: Session, edition_type: str
) -> EditorialPostRecord | None:
    stmt = (
        select(EditorialPostRecord)
        .where(EditorialPostRecord.edition_type == edition_type)
        .order_by(EditorialPostRecord.id.desc())
    )
    return session.scalars(stmt).first()


def list_editorial_posts(
    session: Session, limit: int = 30
) -> list[EditorialPostRecord]:
    stmt = (
        select(EditorialPostRecord)
        .order_by(EditorialPostRecord.id.desc())
        .limit(limit)
    )
    return list(session.scalars(stmt).all())


def list_editorial_versions(
    session: Session, post_id: int, limit: int = 20
) -> list[EditorialPostVersion]:
    stmt = (
        select(EditorialPostVersion)
        .where(EditorialPostVersion.post_id == post_id)
        .order_by(EditorialPostVersion.id.desc())
        .limit(limit)
    )
    return list(session.scalars(stmt).all())


def add_editorial_feedback(
    session: Session, feedback_note: str, edition_type: str = "ALL"
) -> EditorialFeedbackRecord:
    rec = EditorialFeedbackRecord(edition_type=edition_type, feedback_note=feedback_note.strip())
    session.add(rec)
    session.commit()
    session.refresh(rec)
    return rec


def list_editorial_feedback(session: Session, limit: int = 20) -> list[EditorialFeedbackRecord]:
    stmt = select(EditorialFeedbackRecord).order_by(EditorialFeedbackRecord.id.desc()).limit(limit)
    return list(session.scalars(stmt).all())


def add_style_rule(
    session: Session, rule: str, edition_type: str = "ALL", source: str = "learned"
) -> EditorialStyleRule:
    rec = EditorialStyleRule(rule=rule.strip(), edition_type=edition_type, source=source)
    session.add(rec)
    session.commit()
    session.refresh(rec)
    return rec


def list_style_rules(
    session: Session, edition_type: str | None = None, limit: int = 30
) -> list[EditorialStyleRule]:
    stmt = select(EditorialStyleRule).where(EditorialStyleRule.active.is_(True))
    if edition_type and edition_type != "ALL":
        stmt = stmt.where(
            (EditorialStyleRule.edition_type == edition_type)
            | (EditorialStyleRule.edition_type == "ALL")
        )
    stmt = stmt.order_by(EditorialStyleRule.id.desc()).limit(limit)
    return list(session.scalars(stmt).all())


def deactivate_style_rule(session: Session, rule_id: int) -> bool:
    rec = session.get(EditorialStyleRule, rule_id)
    if rec is None:
        return False
    rec.active = False
    session.commit()
    return True


# ---------------------------------------------------------------------------
# Operational records
# ---------------------------------------------------------------------------
def start_ingestion_run(session: Session) -> IngestionRunRecord:
    rec = IngestionRunRecord(status="running")
    session.add(rec)
    session.commit()
    session.refresh(rec)
    return rec


def finish_ingestion_run(
    session: Session,
    run: IngestionRunRecord,
    fetched: int,
    inserted: int,
    status: str = "ok",
    detail: str = "",
) -> None:
    run.finished_at = datetime.now(UTC)
    run.fetched = fetched
    run.inserted = inserted
    run.status = status
    run.detail = detail[:1000]
    session.commit()


def last_ingestion_run(session: Session) -> IngestionRunRecord | None:
    stmt = select(IngestionRunRecord).order_by(ingestion_run_id_desc())
    return session.scalars(stmt).first()


def ingestion_run_id_desc():
    return IngestionRunRecord.id.desc()


def save_market_snapshot(session: Session, payload: dict[str, Any]) -> MarketSnapshotRecord:
    rec = MarketSnapshotRecord(payload_json=json.dumps(payload, ensure_ascii=False))
    session.add(rec)
    session.commit()
    session.refresh(rec)
    return rec


def latest_ingestion_at(session: Session) -> datetime | None:
    """Timestamp of the last completed ingestion, always timezone-aware.

    SQLite hands back naive datetimes, which would otherwise blow up on the
    first aware/naive subtraction in the staleness check.
    """
    run = last_ingestion_run(session)
    if run is not None and run.finished_at:
        finished = run.finished_at
        if finished.tzinfo is None:
            finished = finished.replace(tzinfo=UTC)
        return finished
    return None


def db_file_path() -> Path:
    return Path(DB_PATH)
