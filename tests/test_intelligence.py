"""Tests for the intelligence layer: relevance, sentiment, themes, clustering, scoring."""

from __future__ import annotations

from datetime import UTC, datetime

from src.ai.analyzer import enrich_articles
from src.core.clustering import cluster_articles
from src.core.entities import detect_entities
from src.core.relevance import market_relevance
from src.core.scoring import score_article
from src.core.sentiment import analyze
from src.core.themes import classify_theme
from src.ingestion.models import NewsArticle


def _article(title: str, summary: str = "", region: str = "BR", **kwargs) -> NewsArticle:
    defaults = dict(
        url=f"https://example.com/{abs(hash(title))}",
        source_name="InfoMoney",
        region=region,
        topic="Economics and Finance",
        summary_raw=summary,
        published_at=datetime.now(UTC),
    )
    defaults.update(kwargs)
    return NewsArticle(title=title, **defaults)


# --------------------------------------------------------------- relevance
def test_market_story_is_on_topic() -> None:
    verdict = market_relevance(
        "Copom mantém a Selic em 10,5% e sinaliza corte de juros", ""
    )
    assert verdict.on_topic is True
    assert verdict.score > 0.2


def test_celebrity_story_is_off_topic() -> None:
    verdict = market_relevance(
        "O astro de Hollywood mobiliza o mercado financeiro para apostar na corrida",
        "Uma celebridade conhecida pela mídia."
    )
    assert verdict.on_topic is False


def test_consumer_guide_is_off_topic() -> None:
    verdict = market_relevance(
        "Qual o melhor \"primeiro carro\" para voce comprar? Confira 5 opcoes",
        "Preco de compra, facilidade de manutencao e consumo.",
    )
    assert verdict.on_topic is False


def test_consumer_guide_with_market_anchor_survives() -> None:
    verdict = market_relevance(
        "Qual o melhor banco para investir? Compare os 5 maiores",
        "O Banco do Brasil e Itau Unibanco disputam o market share com a Selic em alta.",
    )
    assert verdict.on_topic is True


def test_entertainment_story_is_off_topic() -> None:
    verdict = market_relevance("Quem e Claire Temple e por que o retorno importa para o MCU", "")
    assert verdict.on_topic is False


def test_prefix_duplicates_are_counted_once() -> None:
    a = market_relevance("A nova CPU AMD traz chips de sobra", "")
    b = market_relevance("A nova CPU AMD traz chip de sobra", "")
    assert a.score == b.score


# --------------------------------------------------------------- sentiment
def test_sentiment_detects_direction() -> None:
    assert analyze("Ibovespa sobe com corte de juros do Copom").label == "Bullish"
    assert analyze("Mercado desaba com risco fiscal e alta da Selic").label == "Bearish"
    assert analyze("Empresa publica relatorio anual de governanca").label == "Neutral"


def test_phrase_beats_single_word() -> None:
    """\"queda da selic\" is a rate cut (bullish); a bare \"queda\" is not."""
    bullish = analyze("Copom sinaliza queda da Selic")
    bearish = analyze("Bovespa registra queda forte")
    assert bullish.score > 0
    assert bearish.score < 0


def test_negation_flips_polarity() -> None:
    positive = analyze("Ibovespa sobe em Nova York")
    negated = analyze("Ibovespa nao sobe")
    assert positive.score > 0
    assert negated.score < 0


def test_sentiment_confidence_grows_with_evidence() -> None:
    weak = analyze("Relatorio anual da companhia")
    strong = analyze(
        "Ibovespa sobe com corte de juros, lucro recorde e forte alta "
        "com aprovacao do regulator e expansao da demanda"
    )
    assert strong.confidence > weak.confidence


# ------------------------------------------------------------------ themes
def test_theme_classifier_uses_content_not_feed_default() -> None:
    assert classify_theme("Copom mantem a Selic e avalia o IPCA", "", "Economics and Finance").key == "monetary"
    assert classify_theme("Nvidia anuncia nova geracao de GPUs para LLM", "", "Economics and Finance").key in (
        "ai_infra",
        "ai_models",
    )
    assert classify_theme("Tesouro Nacional amplia risco fiscal", "", "Economics and Finance").key == "fiscal"


# --------------------------------------------------------------- clustering
def test_same_story_from_two_outlets_forms_one_cluster() -> None:
    articles = enrich_articles(
        [
            _article(
                "Copom mantem a Selic em 10,5% e sinaliza corte de juros",
                "O Copom decidiu manter a taxa da Selic e sinalizou corte de juros.",
                source_name="InfoMoney",
                url="https://example.com/a",
            ),
            _article(
                "Copom mantem a Selic e sinaliza corte de juros",
                "O Copom manteve a taxa da Selic e sinalizou corte de juros.",
                source_name="Brazil Journal",
                url="https://example.com/b",
            ),
        ]
    )
    clusters = cluster_articles(articles)
    assert len(clusters) == 1
    assert clusters[0].corroboration == 2
    assert set(clusters[0].sources) == {"InfoMoney", "Brazil Journal"}
    assert articles[0].corroboration_count == 2


def test_unrelated_stories_do_not_cluster() -> None:
    articles = enrich_articles(
        [
            _article("Copom mantem a Selic", "Selic e juros em foco.", url="https://example.com/a"),
            _article(
                "Nvidia anuncia novo data center para LLM",
                "GPUs para inferencia de modelos de linguagem.",
                source_name="TechCrunch",
                region="US",
                url="https://example.com/b",
            ),
        ]
    )
    assert len(cluster_articles(articles)) == 2


# ----------------------------------------------------------------- entities
def test_entity_detection_resolves_aliases() -> None:
    symbols = {e.symbol for e in detect_entities("Petrobras e Vale disputam o Ibovespa")}
    assert {"PETR4", "VALE3", "IBOV"} <= symbols


def test_entity_detection_finds_explicit_ticker() -> None:
    symbols = {e.symbol for e in detect_entities("A PETR4 publica resultado em NY")}
    assert "PETR4" in symbols


# ----------------------------------------------------------------- scoring
def test_pulse_prefers_confirmed_and_fresh_stories() -> None:
    base = _article("Copom mantem a Selic", "Selic e juros.")
    strong = score_article(base, corroboration=3)
    weak = score_article(base, corroboration=1)
    assert strong.pulse_score > weak.pulse_score


def test_impact_does_not_saturate() -> None:
    articles = enrich_articles(
        [
            _article("Copom mantem a Selic em 10,5%", "Selic e IPCA no radar do Ibovespa."),
            _article("Serie de television_review do fim de semana", "Assista ao novo episodio."),
        ]
    )
    scores = [a.impact_score for a in articles]
    assert max(scores) < 100.0
    assert len(set(scores)) > 1


def test_off_topic_articles_are_flagged() -> None:
    articles = enrich_articles(
        [_article("Lula retira novo cancer de pele e passa por cirurgia", "")]
    )
    assert articles[0].on_topic is False
    assert articles[0].market_relevance < 0.2


def test_sentiment_scores_are_bounded() -> None:
    articles = enrich_articles(
        [_article("Ibovespa sobe muito com corte de juros e lucro recorde", "")]
    )
    assert -1.0 <= articles[0].sentiment_score <= 1.0
    assert 0.0 <= articles[0].sentiment_confidence <= 1.0
