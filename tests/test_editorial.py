"""Tests for the editorial engine, style memory and the extended API."""

from __future__ import annotations

from fastapi.testclient import TestClient
from sqlalchemy import create_engine
from sqlalchemy.orm import sessionmaker
from sqlalchemy.pool import StaticPool

from src.ai.analyzer import enrich_articles
from src.ai.editorial import generate_editorial_post, strip_unknown_tickers
from src.ai.style_memory import learn_from_edit, merge_rules
from src.api.database import Base, upsert_articles
from src.api.main import app, get_db
from src.core.market_data import Quote
from src.ingestion.models import NewsArticle


def _sample() -> list[NewsArticle]:
    now = __import__("datetime").datetime.now(__import__("datetime").timezone.utc)
    return [
        NewsArticle(
            title="Copom mantem a Selic e sinaliza corte de juros",
            url="https://example.com/br/selic",
            source_name="InfoMoney",
            region="BR",
            topic="Economics and Finance",
            summary_raw="O Copom manteve a taxa da Selic e sinalizou corte de juros.",
            published_at=now,
        ),
        NewsArticle(
            title="Nvidia anuncia nova geracao de GPUs para LLM",
            url="https://example.com/us/nvda",
            source_name="TechCrunch",
            region="US",
            topic="AI",
            summary_raw="Demanda por data centers de IA continua a crescer.",
            published_at=now,
        ),
    ]


def _quotes() -> list[Quote]:
    return [
        Quote(
            symbol="IBOV",
            label="Ibovespa",
            price=170284.48,
            change=2720.48,
            change_pct=1.62,
            currency="BRL",
            region="BR",
            kind="index",
            status="live",
            as_of="2026-12-07T12:00:00+00:00",
            history=[169000.0, 169500.0, 170284.48],
        ),
        Quote(
            symbol="VIX",
            label="VIX",
            price=21.67,
            change=5.06,
            change_pct=30.46,
            currency="",
            region="US",
            kind="vol",
            status="live",
            as_of="2026-12-07T12:00:00+00:00",
            history=[16.0, 18.0, 21.67],
        ),
    ]


# ----------------------------------------------------------------- columns
def test_both_editions_render_every_section() -> None:
    articles = enrich_articles(_sample())
    for edition in ("Morning Call", "Closing Bell"):
        draft = generate_editorial_post(
            edition, articles, feedback_notes=[], market_quotes=_quotes()
        )
        body = draft.body_markdown
        assert draft.provider == "offline"
        assert body.startswith("# ")
        for title in (
            "## O Radar do Dia",
            "## Brasil em Foco",
            "## EUA & Global",
            "## Fronteira de Inteligência Artificial",
            "## Takeaway Estratégico",
        ):
            assert title in body
        assert "## Placar do Mercado" in body or "## Placar do Dia" in body


def test_market_numbers_are_exact() -> None:
    articles = enrich_articles(_sample())
    draft = generate_editorial_post(
        "Morning Call", articles, feedback_notes=[], market_quotes=_quotes()
    )
    assert "170.284" in draft.body_markdown
    assert "+1.62%" in draft.body_markdown


def test_vix_is_ranked_inverted() -> None:
    """A rising VIX is bad news, so it must not be reported as the best asset."""
    articles = enrich_articles(_sample())
    draft = generate_editorial_post(
        "Closing Bell", articles, feedback_notes=[], market_quotes=_quotes()
    )
    assert "Melhor: Ibovespa" in draft.body_markdown
    assert "Pior: VIX" in draft.body_markdown


def test_morning_call_and_closing_bell_read_differently() -> None:
    articles = enrich_articles(_sample())
    morning = generate_editorial_post(
        "Morning Call", articles, feedback_notes=[], market_quotes=_quotes()
    )
    closing = generate_editorial_post(
        "Closing Bell", articles, feedback_notes=[], market_quotes=_quotes()
    )
    assert morning.body_markdown != closing.body_markdown
    assert "abertura" in morning.body_markdown
    assert "fechamento" in closing.body_markdown.lower()


def test_unconfirmed_tickers_are_stripped() -> None:
    body = "A nota menciona MSFT e TSLA e tambem PETR4."
    cleaned, stripped = strip_unknown_tickers(body, {"PETR4", "IBOV"})
    assert "MSFT" not in cleaned
    assert "TSLA" not in cleaned
    assert "PETR4" in cleaned
    assert set(stripped) == {"MSFT", "TSLA"}


def test_hallucinated_ticker_is_removed_from_generated_column() -> None:
    articles = enrich_articles(_sample())
    draft = generate_editorial_post(
        "Morning Call", articles, feedback_notes=[], market_quotes=_quotes()
    )
    assert "MSFT" not in draft.body_markdown


# ------------------------------------------------------------ style memory
def test_style_memory_learns_length_and_sections_from_edit() -> None:
    draft = "## O Radar do Dia\n\n" + ("Frase longa de contexto com detalhes. " * 20)
    edited = (
        "## O Radar do Dia\n\n"
        "Versao curta do autor. "
        + "Trecho curto mas suficiente. " * 8
        + "\n\n## Takeaway Estratégico\n\nPosicionamento final do autor aqui."
    )
    learning = learn_from_edit(draft, edited)
    assert learning.length_ratio < 0.7
    assert learning.sections_removed == []
    assert any("Takeaway" in r for r in learning.rules)


def test_style_memory_ignores_placeholder_edits() -> None:
    learning = learn_from_edit("## A\n\n" + ("texto " * 200), "Texto editado pelo autor.")
    assert learning.rules == []


def test_merge_rules_prefers_learned_then_explicit() -> None:
    learned = learn_from_edit(
        "## A\n\n" + ("palavra " * 300),
        "## A\n\n" + ("palavra " * 40),
    )
    merged = merge_rules(["Regra manual do autor."], [learned])
    assert merged
    assert merged[-1] == "Regra manual do autor."


# ------------------------------------------------------------------- API
def _client():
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


def test_new_api_endpoints() -> None:
    client, TestingSession = _client()
    try:
        db = TestingSession()
        upsert_articles(db, enrich_articles(_sample()))
        db.close()

        assert client.get("/health").status_code == 200

        themes = client.get("/news/themes")
        assert themes.status_code == 200
        assert isinstance(themes.json()["themes"], list)

        clusters = client.get("/news/clusters")
        assert clusters.status_code == 200
        assert "clusters" in clusters.json()

        feed = client.get("/news/feed", params={"theme": "monetary"})
        assert feed.status_code == 200

        rules = client.get("/editorial/rules")
        assert rules.status_code == 200
        assert "rules" in rules.json()

        briefing = client.get("/news/briefing")
        assert briefing.status_code == 200
        assert "market_mood" in briefing.json()
    finally:
        app.dependency_overrides.clear()


def test_editing_an_edition_teaches_the_engine() -> None:
    client, TestingSession = _client()
    try:
        db = TestingSession()
        upsert_articles(db, enrich_articles(_sample()))
        db.close()

        gen = client.post("/editorial/generate", params={"edition_type": "Morning Call"})
        assert gen.status_code == 200
        draft = gen.json()

        long_body = (
            "## O Radar do Dia\n\n"
            + "Detalhe relevante sobre a curva de juros e o fluxo estrangeiro. " * 30
            + "\n\n## Takeaway Estratégico\n\nPosicionamento."
        )
        edited = client.put(
            "/editorial/edit",
            json={
                "edition_type": "Morning Call",
                "edition_date": draft["edition_date"],
                "headline": draft["headline"],
                "body_markdown": long_body,
                "feedback_note": "Sempre cite a curva DI.",
            },
        )
        assert edited.status_code == 200
        payload = edited.json()
        assert payload["body_markdown"] == long_body
        assert any("DI" in note for note in payload["feedback_rules"])

        rules = client.get("/editorial/rules", params={"edition_type": "Morning Call"})
        assert rules.status_code == 200
        assert len(rules.json()["rules"]) >= 1
    finally:
        app.dependency_overrides.clear()


def test_market_board_degrades_without_network() -> None:
    from src.core.market_data import market_mood

    quotes = [
        Quote(symbol="IBOV", label="Ibovespa", price=100.0, change=1.0, change_pct=1.0,
              currency="BRL", region="BR", kind="index", status="live", as_of="", history=[]),
        Quote(symbol="VIX", label="VIX", price=20.0, change=5.0, change_pct=30.0,
              currency="", region="US", kind="vol", status="live", as_of="", history=[]),
    ]
    mood = market_mood(quotes)
    assert mood["tone"] in ("Risk-On", "Risk-Off", "Neutro")
    # The VIX rise is risk-off, so it counts as a decliner, not an advancer.
    assert mood["advancers"] == 1
    assert mood["decliners"] == 1
    assert mood["best"]["symbol"] == "IBOV"
    assert mood["worst"]["symbol"] == "VIX"


def test_market_mood_handles_empty_board() -> None:
    from src.core.market_data import market_mood

    mood = market_mood([])
    assert mood["tone"] == "Sem dados"
    assert mood["live_assets"] == 0
