from __future__ import annotations

from datetime import datetime, timezone
import json
from pathlib import Path

from sqlalchemy import DateTime, Float, String, Text, create_engine, select
from sqlalchemy.orm import DeclarativeBase, Mapped, Session, mapped_column, sessionmaker

from src.ai.analyzer import EnrichedArticle

DB_PATH = Path("data/news_pulse.db")


class Base(DeclarativeBase):
    pass


class ArticleRecord(Base):
    __tablename__ = "articles"

    article_id: Mapped[str] = mapped_column(String(32), primary_key=True)
    title: Mapped[str] = mapped_column(String(500), nullable=False)
    url: Mapped[str] = mapped_column(String(1000), nullable=False)
    source_name: Mapped[str] = mapped_column(String(120), nullable=False)
    region: Mapped[str] = mapped_column(String(16), index=True, nullable=False)
    topic: Mapped[str] = mapped_column(String(32), index=True, nullable=False)
    summary_raw: Mapped[str] = mapped_column(Text, default="")
    executive_summary: Mapped[str] = mapped_column(Text, default="")
    sentiment: Mapped[str] = mapped_column(String(16), default="Neutral")
    sentiment_score: Mapped[float] = mapped_column(Float, default=0.0)
    entities_json: Mapped[str] = mapped_column(Text, default="[]")
    relevance_score: Mapped[float] = mapped_column(Float, default=1.0, index=True)
    published_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), index=True)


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
    limit: int = 50,
) -> list[EnrichedArticle]:
    stmt = select(ArticleRecord).order_by(
        ArticleRecord.relevance_score.desc(),
        ArticleRecord.published_at.desc(),
    )
    if region and region != "ALL":
        stmt = stmt.where(ArticleRecord.region == region)
    if topic and topic != "ALL":
        stmt = stmt.where(ArticleRecord.topic == topic)
    if search:
        pattern = f"%{search.strip()}%"
        stmt = stmt.where(
            ArticleRecord.title.ilike(pattern) | ArticleRecord.executive_summary.ilike(pattern)
        )

    rows = session.scalars(stmt.limit(limit)).all()
    results: list[EnrichedArticle] = []
    for r in rows:
        pub_dt = r.published_at
        if pub_dt.tzinfo is None:
            pub_dt = pub_dt.replace(tzinfo=timezone.utc)
        results.append(
            EnrichedArticle(
                title=r.title,
                url=r.url,
                source_name=r.source_name,
                region=r.region,  # type: ignore[arg-type]
                topic=r.topic,  # type: ignore[arg-type]
                summary_raw=r.summary_raw,
                published_at=pub_dt,
                relevance_score=r.relevance_score,
                executive_summary=r.executive_summary,
                sentiment=r.sentiment,  # type: ignore[arg-type]
                sentiment_score=r.sentiment_score,
                entities=json.loads(r.entities_json or "[]"),
            )
        )
    return results