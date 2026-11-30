from src.ingestion.models import NewsArticle
from src.ingestion.rss_fetcher import classify_topic, load_sources_config


def test_load_sources_has_brazil_emphasis() -> None:
    weights, sources = load_sources_config("config/sources.yaml")
    assert weights["BR"] > weights["US"] > weights["GLOBAL"]
    br_count = sum(1 for s in sources if s.region == "BR")
    assert br_count >= 4


def test_topic_classifier_detects_ai_and_brazil_macro() -> None:
    assert classify_topic("Copom mantém Selic e avalia IPCA", "", "Finance") == "Economy"
    assert classify_topic("Nvidia anuncia nova geração de GPUs para LLM", "", "Finance") == "AI"


def test_article_id_deduplicates_trailing_slash() -> None:
    a1 = NewsArticle(
        title="Teste",
        url="https://example.com/news/1/",
        source_name="Fonte",
        region="BR",
        topic="Finance",
    )
    a2 = NewsArticle(
        title="Teste",
        url="https://example.com/news/1",
        source_name="Fonte",
        region="BR",
        topic="Finance",
    )
    assert a1.article_id == a2.article_id