from __future__ import annotations

import asyncio
from pathlib import Path
import sys

ROOT_DIR = Path(__file__).resolve().parents[2]
if str(ROOT_DIR) not in sys.path:
    sys.path.insert(0, str(ROOT_DIR))

import streamlit as st

from src.ai.analyzer import enrich_articles
from src.api.database import SessionLocal, query_articles, upsert_articles
from src.ingestion.rss_fetcher import ingest_all_feeds

st.set_page_config(
    page_title="Fin-AI News Pulse — BR | US | Global",
    page_icon="📰",
    layout="wide",
)

SENTIMENT_BADGE = {
    "Bullish": "🟢 Bullish",
    "Bearish": "🔴 Bearish",
    "Neutral": "⚪ Neutral",
}

REGION_FLAG = {
    "BR": "🇧🇷 Brazil",
    "US": "🇺🇸 US",
    "GLOBAL": "🌐 Global",
}


def sync_feeds() -> tuple[int, int]:
    raw = asyncio.run(ingest_all_feeds())
    enriched = enrich_articles(raw)
    db = SessionLocal()
    try:
        inserted = upsert_articles(db, enriched)
    finally:
        db.close()
    return len(raw), inserted


def main() -> None:
    st.title("Fin-AI News Pulse")
    st.caption(
        "Brazil-emphasized Economic, AI & Finance intelligence feed — Phase 1 Web Prototype & Android API Backend."
    )

    with st.sidebar:
        st.header("Feed Controls")
        if st.button("🔄 Refresh Live RSS Feeds", use_container_width=True):
            with st.spinner("Ingesting Brazil, US & Global feeds..."):
                fetched, inserted = sync_feeds()
            st.success(f"Fetched {fetched} articles ({inserted} new).")

        region_filter = st.selectbox(
            "Region Emphasis",
            options=["ALL", "BR", "US", "GLOBAL"],
            format_func=lambda r: "All Regions (BR Priority)" if r == "ALL" else REGION_FLAG[r],
        )
        topic_filter = st.selectbox(
            "Vertical / Topic",
            options=["ALL", "Economy", "AI", "Finance"],
        )
        search_query = st.text_input("Keyword / Ticker Search", placeholder="e.g. Selic, NVDA, Ibovespa...")
        max_items = st.slider("Max Stories", min_value=10, max_value=120, value=40, step=10)

    db = SessionLocal()
    try:
        if not query_articles(db, limit=1):
            with st.spinner("Initial ingestion of Brazil, US & Global news feeds..."):
                sync_feeds()
        articles = query_articles(
            db,
            region=region_filter,
            topic=topic_filter,
            search=search_query or None,
            limit=max_items,
        )
        all_cached = query_articles(db, limit=200)
    finally:
        db.close()

    br_count = sum(1 for a in all_cached if a.region == "BR")
    us_count = sum(1 for a in all_cached if a.region == "US")
    gl_count = sum(1 for a in all_cached if a.region == "GLOBAL")
    ai_count = sum(1 for a in all_cached if a.topic == "AI")

    k1, k2, k3, k4 = st.columns(4)
    k1.metric("🇧🇷 Brazil Stories", br_count)
    k2.metric("🇺🇸 US Stories", us_count)
    k3.metric("🌐 Global Stories", gl_count)
    k4.metric("🤖 AI Vertical Stories", ai_count)

    st.divider()

    if not articles:
        st.info("No articles match the current filters. Try clearing the search box or clicking Refresh.")
        return

    for art in articles:
        with st.container(border=True):
            meta_left, meta_right = st.columns([3, 1])
            with meta_left:
                region_tag = REGION_FLAG.get(art.region, art.region)
                st.markdown(
                    f"**{region_tag}** · `{art.topic}` · *{art.source_name}* · "
                    f"{art.published_at.strftime('%Y-%m-%d %H:%M UTC')}"
                )
            with meta_right:
                st.markdown(
                    f"<div style='text-align:right; font-weight:600;'>"
                    f"{SENTIMENT_BADGE.get(art.sentiment, art.sentiment)} · Score {art.relevance_score:.2f}"
                    f"</div>",
                    unsafe_allow_html=True,
                )

            st.markdown(f"#### [{art.title}]({art.url})")
            st.write(art.executive_summary)

            if art.entities:
                pills = " ".join(f"`{ent}`" for ent in art.entities)
                st.markdown(f"**Entities / Tickers:** {pills}")


if __name__ == "__main__":
    main()
