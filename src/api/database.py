from __future__ import annotations

from datetime import datetime, timezone
import json
from pathlib import Path

from sqlalchemy import DateTime, Float, Integer, String, Text, create_engine, select
from sqlalchemy.orm import DeclarativeBase, Mapped, Session, mapped_column, sessionmaker

from src.ai.analyzer import EnrichedArticle
from src.ingestion.models import DayBucket
from src.ingestion.rss_fetcher import resolve_day_bucket

DB_PATH = Path("data/news_pulse.db")
DAY_ORDER: dict[DayBucket, int] = {"Today": 0, "Yesterday": 1, "2 Days Ago": 2}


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
    published_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), index=True)


class EditorialPostRecord(Base):
    __tablename__ = "editorial_posts"

    id: Mapped[int] = mapped_column(Integer, primary_key=True, autoincrement=True)
    edition_type: Mapped[str] = mapped_column(String(32), index=True, nullable=False)
    edition_date: Mapped[str] = mapped_column(String(16), index=True, nullable=False)
    headline: Mapped[str] = mapped_column(String(300), nullable=False)
    body_markdown: Mapped[str] = mapped_column(Text, nullable=False)
    updated_at: Mapped[datetime] = mapped_column(
        DateTime(timezone=True), default=lambda: datetime.now(timezone.utc)
    )


class EditorialFeedbackRecord(Base):
    __tablename__ = "editorial_feedback"

    id: Mapped[int] = mapped_column(Integer, primary_key=True, autoincrement=True)
    edition_type: Mapped[str] = mapped_column(String(32), default="ALL")
    feedback_note: Mapped[str] = mapped_column(Text, nullable=False)
    created_at: Mapped[datetime] = mapped_column(
        DateTime(timezone=True), default=lambda: datetime.now(timezone.utc)
    )


def get_engine(db_url: str | None = None):
    if db_url is None:
        DB_PATH.parent.mkdir(parents=True, exist_ok=True)
        db_url = f"sqlite:///{DB_PATH.as_posix()}"
    engine = create_engine(db_url, connect_args={"check_same_thread": False})
    Base.metadata.create_all(engine)
    return engine


SessionLocal = sessionmaker(bind=get_engine(), autoflush=False, autocommit=False)


def upsert_articles(session: Session, articles: list[EnrichedArticle]) -> int:
    inserted = 0
    for art in articles:
        existing = session.get(ArticleRecord, art.article_id)
        if existing is None:
            record = ArticleRecord(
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
            )
            session.add(record)
            inserted += 1
    session.commit()
    return inserted


def query_articles(
    session: Session,
    region: str | None = None,
    topic: str | None = None,
    search: str | None = None,
    limit: int = 100,
) -> list[EnrichedArticle]:
    stmt = select(ArticleRecord).order_by(
        ArticleRecord.published_at.desc(),
        ArticleRecord.relevance_score.desc(),
    )
    if region and region != "ALL":
        stmt = stmt.where(ArticleRecord.region == region)
    if topic and topic != "ALL":
        # Normalize legacy 'Economy'/'Finance' rows if any exist in an older local DB
        if topic == "Economics and Finance":
            stmt = stmt.where(ArticleRecord.topic.in_(["Economics and Finance", "Economy", "Finance"]))
        else:
            stmt = stmt.where(ArticleRecord.topic == topic)
    if search:
        pattern = f"%{search.strip()}%"
        stmt = stmt.where(
            ArticleRecord.title.ilike(pattern) | ArticleRecord.executive_summary.ilike(pattern)
        )

    rows = session.scalars(stmt.limit(limit * 3)).all()
    results: list[EnrichedArticle] = []
    for r in rows:
        pub_dt = r.published_at
        if pub_dt.tzinfo is None:
            pub_dt = pub_dt.replace(tzinfo=timezone.utc)
        bucket = resolve_day_bucket(pub_dt)
        if bucket is None:
            continue  # Enforce strictly Today -> Yesterday -> 2 Days Ago

        norm_topic = (
            "Economics and Finance"
            if r.topic in ("Economy", "Finance", "Economics and Finance")
            else "AI"
        )
        results.append(
            EnrichedArticle(
                title=r.title,
                url=r.url,
                source_name=r.source_name,
                region=r.region,  # type: ignore[arg-type]
                topic=norm_topic,  # type: ignore[arg-type]
                summary_raw=r.summary_raw,
                published_at=pub_dt,
                relevance_score=r.relevance_score,
                day_bucket=bucket,
                executive_summary=r.executive_summary,
                sentiment=r.sentiment,  # type: ignore[arg-type]
                sentiment_score=r.sentiment_score,
                entities=json.loads(r.entities_json or "[]"),
            )
        )

    # Sort strictly: Today -> Yesterday -> 2 Days Ago, then relevance_score & recency
    results.sort(
        key=lambda a: (DAY_ORDER[a.day_bucket], -a.relevance_score, -a.published_at.timestamp())
    )
    return results[:limit]


def save_editorial_post(
    session: Session,
    edition_type: str,
    edition_date: str,
    headline: str,
    body_markdown: str,
) -> EditorialPostRecord:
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
        existing.headline = headline
        existing.body_markdown = body_markdown
        existing.updated_at = datetime.now(timezone.utc)
        session.commit()
        session.refresh(existing)
        return existing

    post = EditorialPostRecord(
        edition_type=edition_type,
        edition_date=edition_date,
        headline=headline,
        body_markdown=body_markdown,
    )
    session.add(post)
    session.commit()
    session.refresh(post)
    return post


def get_latest_editorial_post(session: Session, edition_type: str) -> EditorialPostRecord | None:
    stmt = (
        select(EditorialPostRecord)
        .where(EditorialPostRecord.edition_type == edition_type)
        .order_by(EditorialPostRecord.id.desc())
    )
    return session.scalars(stmt).first()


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