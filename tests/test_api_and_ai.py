from __future__ import annotations

from datetime import UTC, datetime, timedelta
from pathlib import Path
from urllib.parse import quote
from zoneinfo import ZoneInfo

from fastapi.testclient import TestClient
from sqlalchemy import create_engine
from sqlalchemy.orm import sessionmaker
from sqlalchemy.pool import StaticPool

from src.ai.analyzer import enrich_articles
from src.api.database import Base, upsert_articles
from src.api.main import app, get_db
from src.ingestion.models import NewsArticle

SAO_PAULO = ZoneInfo("America/Sao_Paulo")


def _sp_midnight(days_ago: int) -> datetime:
    """Midnight in Sao Paulo time, N days back.

    The three-day window is defined in Sao Paulo time, so a fixture built as
    "one hour ago" silently changes bucket when the suite runs just after
    local midnight. Anchoring on Sao Paulo midnight keeps the test
    deterministic whatever time it runs.
    """
    now_sp = datetime.now(SAO_PAULO)
    target = (now_sp - timedelta(days=days_ago)).replace(
        hour=0, minute=0, second=0, microsecond=0
    )
    return target.astimezone(UTC)


def _build_test_client() -> tuple[TestClient, sessionmaker]:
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
    return TestClient(app), TestingSession


def test_feed_enforces_three_day_order_and_two_topics() -> None:
    client, TestingSession = _build_test_client()
    try:
        sample = [
            NewsArticle(
                title="Notícia de 2 dias atrás sobre PIB",
                url="https://example.com/br/2days",
                source_name="InfoMoney",
                region="BR",
                topic="Economics and Finance",
                published_at=_sp_midnight(2),
                relevance_score=2.6,
                day_bucket="2 Days Ago",
            ),
            NewsArticle(
                title="Copom sinaliza corte de juros e Ibovespa sobe hoje",
                url="https://example.com/br/today",
                source_name="InfoMoney",
                region="BR",
                topic="Economics and Finance",
                summary_raw="Analistas projetam queda da Selic nos próximos meses.",
                published_at=_sp_midnight(0),
                relevance_score=2.5,
                day_bucket="Today",
            ),
            NewsArticle(
                title="Nvidia expands AI data center chips for LLM inference yesterday",
                url="https://example.com/us/yesterday",
                source_name="TechCrunch",
                region="US",
                topic="AI",
                summary_raw="Demand for GPU clusters continues to surge.",
                published_at=_sp_midnight(1),
                relevance_score=1.8,
                day_bucket="Yesterday",
            ),
            NewsArticle(
                title="Old story from 5 days ago that must be excluded",
                url="https://example.com/us/old",
                source_name="CNBC",
                region="US",
                topic="Economics and Finance",
                published_at=_sp_midnight(5),
                relevance_score=3.0,
                day_bucket="2 Days Ago",
            ),
        ]

        db = TestingSession()
        upsert_articles(db, enrich_articles(sample))
        db.close()

        res_all = client.get("/news/feed")
        assert res_all.status_code == 200
        items = res_all.json()
        # Only Today, Yesterday, and 2 Days Ago are returned in exact day order
        assert [item["day_bucket"] for item in items] == ["Today", "Yesterday", "2 Days Ago"]
        assert items[0]["sentiment"] == "Bullish"
        assert "SELIC" in items[0]["entities"]

        res_ai = client.get("/news/feed", params={"topic": "AI"})
        assert res_ai.status_code == 200
        assert len(res_ai.json()) == 1
        assert res_ai.json()[0]["topic"] == "AI"
    finally:
        app.dependency_overrides.clear()


def test_editorial_morning_call_closing_bell_and_feedback_loop() -> None:
    client, TestingSession = _build_test_client()
    try:
        db = TestingSession()
        sample = [
            NewsArticle(
                title="Selic e câmbio ditam ritmo do Ibovespa na abertura",
                url="https://example.com/br/macro",
                source_name="Brazil Journal",
                region="BR",
                topic="Economics and Finance",
                summary_raw="Mercado acompanha curva de juros futuros e fluxo externo.",
                relevance_score=2.6,
            )
        ]
        upsert_articles(db, enrich_articles(sample))
        db.close()

        # 1. Submit authorial style feedback
        fb_res = client.post(
            "/editorial/feedback",
            json={
                "feedback_note": "Priorizar impacto na curva DI e manter parágrafos curtos.",
                "edition_type": "Morning Call",
            },
        )
        assert fb_res.status_code == 200

        # 2. Generate Morning Call using stored feedback rule
        gen_res = client.post("/editorial/generate", params={"edition_type": "Morning Call"})
        assert gen_res.status_code == 200
        draft = gen_res.json()
        assert draft["edition_type"] == "Morning Call"
        assert "Priorizar impacto na curva DI" in draft["feedback_rules"][0]

        # 3. Edit post & attach additional feedback
        edit_res = client.put(
            "/editorial/edit",
            json={
                "edition_type": "Morning Call",
                "edition_date": draft["edition_date"],
                "headline": "Morning Call — Curva DI e Fluxo Gringo em Foco",
                "body_markdown": "Texto editado pelo autor.",
                "feedback_note": "Incluir sempre fechamento do dólar PTAX.",
            },
        )
        assert edit_res.status_code == 200
        assert edit_res.json()["headline"] == "Morning Call — Curva DI e Fluxo Gringo em Foco"
        assert len(edit_res.json()["feedback_rules"]) == 2

        # 4. Verify GET /editorial/latest returns the edited version
        latest_res = client.get("/editorial/latest", params={"edition_type": "Morning Call"})
        assert latest_res.status_code == 200
        assert latest_res.json()["body_markdown"] == "Texto editado pelo autor."
    finally:
        app.dependency_overrides.clear()


# ------------------------------------------------------- HTTP method regressions
ROOT_DIR = Path(__file__).resolve().parents[1]


def test_frontend_api_helper_forwards_post_options() -> None:
    """Regression for the 405s: `api()` used to drop its options argument.

    Callers already passed `{method: "POST"}` for /editorial/generate and
    /news/refresh, but `fetch(path)` ignored it, so both fired as GET and
    FastAPI (POST-only routes) answered 405 Method Not Allowed.
    """
    js = (ROOT_DIR / "src" / "web" / "static" / "app.js").read_text(encoding="utf-8")
    assert "async function api(path, options" in js
    assert "...options" in js  # forwarded into fetch(), not discarded
    assert 'method: "POST"' in js
    assert 'api("/news/refresh", { method: "POST" })' in js
    assert '/editorial/generate?edition_type=' in js


def test_frontend_post_generate_pattern_returns_200_not_405() -> None:
    """The exact request shape app.js now sends must succeed for both editions."""
    client, TestingSession = _build_test_client()
    try:
        db = TestingSession()
        sample = [
            NewsArticle(
                title="Selic e câmbio ditam ritmo do Ibovespa na abertura",
                url="https://example.com/br/macro2",
                source_name="Brazil Journal",
                region="BR",
                topic="Economics and Finance",
                summary_raw="Mercado acompanha curva de juros futuros e fluxo externo.",
                relevance_score=2.6,
            )
        ]
        upsert_articles(db, enrich_articles(sample))
        db.close()

        for edition in ("Morning Call", "Closing Bell"):
            url = "/editorial/generate?edition_type=" + quote(edition)
            res = client.post(url, headers={"Accept": "application/json"})
            assert res.status_code == 200, res.text
            assert res.json()["edition_type"] == edition

        # POST stays canonical: generation saves an edition (and may call an
        # LLM), so a plain GET must not silently trigger it.
        legacy = client.get("/editorial/generate?edition_type=" + quote("Morning Call"))
        assert legacy.status_code == 405
    finally:
        app.dependency_overrides.clear()


def test_relative_openai_base_url_never_probes_app_and_health_stays_clean(
    monkeypatch,
) -> None:
    """A relative/empty OPENAI_BASE_URL must not become a probe of this app.

    Regression for repeated models-discovery 404 lines next to `GET /health`:
    nothing may build OpenAI-compatible URLs from a relative base (which would
    resolve against the FastAPI origin on :8000), and /health must report the
    provider without any network probe.
    """
    from src.ai.llm import LLMClient, reset_client
    from src.core.config import Settings

    # Empty/unset base URL falls back to the real OpenAI endpoint, trailing
    # slashes are normalised away.
    monkeypatch.setenv("OPENAI_BASE_URL", "")
    assert Settings().openai_base_url == "https://api.openai.com/v1"
    monkeypatch.setenv("OPENAI_BASE_URL", "  https://api.openai.com/v1/  ")
    assert Settings().openai_base_url == "https://api.openai.com/v1"

    # A relative base is not an explicit external endpoint: the OpenAI
    # provider is not selected and generation short-circuits with no HTTP.
    monkeypatch.setenv("OPENAI_BASE_URL", "/v1")
    monkeypatch.setenv("OPENAI_API_KEY", "test-key")
    monkeypatch.setenv("GEMINI_API_KEY", "")
    monkeypatch.setenv("LLM_PROVIDER", "openai")
    assert LLMClient().provider == "none"
    assert LLMClient().generate("hello") is None

    # An explicit absolute external base (e.g. local Ollama) still selects it;
    # construction alone performs no /models discovery request.
    monkeypatch.setenv("OPENAI_BASE_URL", "http://127.0.0.1:11434/v1")
    assert LLMClient().provider == "openai"

    # No client/UI code in the repo performs model discovery at all: no
    # request-building call may embed a models path.
    for rel in ("src/ai/llm.py", "src/core/config.py", "src/web/static/app.js"):
        src_text = (ROOT_DIR / rel).read_text(encoding="utf-8")
        assert "/models" not in src_text

    monkeypatch.setenv("OPENAI_BASE_URL", "/v1")
    reset_client()
    client, _TestingSession = _build_test_client()
    try:
        res = client.get("/health")
        assert res.status_code == 200
        assert res.json()["status"] == "ok"
        assert res.json()["llm_provider"] == "none"
    finally:
        reset_client()
        app.dependency_overrides.clear()