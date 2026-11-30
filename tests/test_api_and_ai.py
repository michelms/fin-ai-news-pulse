from fastapi.testclient import TestClient
from sqlalchemy import create_engine
from sqlalchemy.orm import sessionmaker
from sqlalchemy.pool import StaticPool

from src.ai.analyzer import enrich_articles
from src.api.database import Base, upsert_articles
from src.api.main import app, get_db
from src.ingestion.models import NewsArticle


def test_enrich_and_query_feed() -> None:
    engine = create_engine(
        "sqlite:///:memory:",
        connect_args={"check_same_thread": False},
        poolclass=StaticPool,
    )
    TestingSession = sessionmaker(bind=engine, autoflush=False, autocommit=False)
    Base.metadata.create_all(engine)

    def override_get_db():
        db = TestingSession()
        try:
            yield db
        finally:
            db.close()

    app.dependency_overrides[get_db] = override_get_db

    sample = [
        NewsArticle(
            title="Copom sinaliza corte de juros e Ibovespa sobe com fluxo estrangeiro",
            url="https://example.com/br/1",
            source_name="InfoMoney",
            region="BR",
            topic="Economy",
            summary_raw="Analistas projetam queda da Selic nos próximos meses.",
            relevance_score=2.5,
        ),
        NewsArticle(
            title="Nvidia expands AI data center chips for enterprise LLM inference",
            url="https://example.com/us/1",
            source_name="TechCrunch",
            region="US",
            topic="AI",
            summary_raw="Demand for GPU clusters continues to surge.",
            relevance_score=1.8,
        ),
    ]

    db = TestingSession()
    upsert_articles(db, enrich_articles(sample))
    db.close()

    client = TestClient(app)
    res_br = client.get("/news/feed", params={"region": "BR"})
    assert res_br.status_code == 200
    data_br = res_br.json()
    assert len(data_br) == 1
    assert data_br[0]["sentiment"] == "Bullish"
    assert "SELIC" in data_br[0]["entities"]

    res_brief = client.get("/news/briefing")
    assert res_brief.status_code == 200
    assert res_brief.json()["total_articles"] == 2

    app.dependency_overrides.clear()