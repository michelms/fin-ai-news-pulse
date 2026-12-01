from __future__ import annotations

from datetime import datetime, timedelta, timezone

from src.ingestion.models import NewsArticle
from src.ingestion.rss_fetcher import classify_topic, load_sources_config, resolve_day_bucket


def test_load_sources_has_brazil_emphasis_and_two_topics() -> None:
    weights, sources = load_sources_config("config/sources.yaml")
    assert weights["BR"] > weights["US"] > weights["GLOBAL"]
    br_count = sum(1 for s in sources if s.region == "BR")
    assert br_count >= 4
    assert {s.default_topic for s in sources} == {"Economics and Finance", "AI"}


def test_topic_classifier_maps_to_two_main_verticals() -> None:
    assert (
        classify_topic("Copom mantém Selic e avalia IPCA", "", "Economics and Finance")
        == "Economics and Finance"
    )
    assert (
        classify_topic(
            "Nvidia anuncia nova geração de GPUs para LLM", "", "Economics and Finance"
        )
        == "AI"
    )


def test_resolve_day_bucket_enforces_three_day_window() -> None:
    ref_now = datetime(2026, 12, 1, 15, 0, tzinfo=timezone.utc)  # 12:00 BRT
    assert resolve_day_bucket(ref_now - timedelta(hours=2), reference_now=ref_now) == "Today"
    assert resolve_day_bucket(ref_now - timedelta(days=1), reference_now=ref_now) == "Yesterday"
    assert resolve_day_bucket(ref_now - timedelta(days=2), reference_now=ref_now) == "2 Days Ago"
    assert resolve_day_bucket(ref_now - timedelta(days=3), reference_now=ref_now) is None


def test_article_id_deduplicates_trailing_slash() -> None:
    a1 = NewsArticle(
        title="Teste",
        url="https://example.com/news/1/",
        source_name="Fonte",
        region="BR",
        topic="Economics and Finance",
    )
    a2 = NewsArticle(
        title="Teste",
        url="https://example.com/news/1",
        source_name="Fonte",
        region="BR",
        topic="Economics and Finance",
    )
    assert a1.article_id == a2.article_id