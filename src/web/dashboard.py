from __future__ import annotations

import asyncio
from pathlib import Path
import sys

ROOT_DIR = Path(__file__).resolve().parents[2]
if str(ROOT_DIR) not in sys.path:
    sys.path.insert(0, str(ROOT_DIR))

import streamlit as st

from src.ai.analyzer import enrich_articles
from src.ai.editorial import EditionType, generate_editorial_post
from src.api.database import (
    SessionLocal,
    add_editorial_feedback,
    get_latest_editorial_post,
    list_editorial_feedback,
    query_articles,
    save_editorial_post,
    upsert_articles,
)
from src.ingestion.models import DayBucket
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

DAY_HEADERS: dict[DayBucket, str] = {
    "Today": "📅 Today's News",
    "Yesterday": "⏪ Yesterday's News",
    "2 Days Ago": "🗓️ 2 Days Ago",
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


def render_article_card(art) -> None:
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


def render_editorial_studio(db) -> None:
    st.subheader("✍️ Authorial Columns — Morning Call & Closing Bell")
    st.caption(
        "AI-drafted market columns synthesized from your top Brazil, US & Global stories. "
        "Edit the text or add feedback notes below to sharpen future editions over time."
    )

    col_sel, col_gen = st.columns([2, 1])
    with col_sel:
        edition_type: EditionType = st.radio(
            "Select Column Edition",
            options=["Morning Call", "Closing Bell"],
            horizontal=True,
        )
    with col_gen:
        st.write("")
        generate_clicked = st.button(
            f"✨ Generate Fresh {edition_type}",
            use_container_width=True,
            type="primary",
        )

    feedback_rows = list_editorial_feedback(db, limit=15)
    active_notes = [r.feedback_note for r in reversed(feedback_rows)]

    if generate_clicked:
        top_articles = query_articles(db, limit=40)
        with st.spinner(f"Drafting authorial {edition_type}..."):
            draft = generate_editorial_post(edition_type, top_articles, feedback_notes=active_notes)
            save_editorial_post(
                db,
                edition_type=draft.edition_type,
                edition_date=draft.edition_date,
                headline=draft.headline,
                body_markdown=draft.body_markdown,
            )
        st.success(f"{edition_type} ({draft.edition_date}) generated!")

    post = get_latest_editorial_post(db, edition_type)
    if post is None:
        st.info(f"No {edition_type} drafted yet. Click **Generate Fresh {edition_type}** above.")
    else:
        st.markdown(f"### {post.headline}")
        st.caption(f"Edition Date: {post.edition_date}")
        st.markdown(post.body_markdown)

        with st.expander("✏️ Edit Post & Give Writing Feedback (Trains Future Editions)", expanded=False):
            edited_headline = st.text_input("Headline", value=post.headline, key=f"hl_{edition_type}")
            edited_body = st.text_area(
                "Column Body (Markdown)",
                value=post.body_markdown,
                height=300,
                key=f"body_{edition_type}",
            )
            new_feedback = st.text_input(
                "Style / Editorial Feedback Note (optional — saved for future AI generations)",
                placeholder="e.g. Keep paragraphs shorter, emphasize Selic & DI curve impact first, avoid jargon...",
                key=f"fb_{edition_type}",
            )
            if st.button("💾 Save Edits & Feedback", key=f"save_{edition_type}"):
                save_editorial_post(
                    db,
                    edition_type=edition_type,
                    edition_date=post.edition_date,
                    headline=edited_headline,
                    body_markdown=edited_body,
                )
                if new_feedback.strip():
                    add_editorial_feedback(db, new_feedback.strip(), edition_type=edition_type)
                st.success("Saved edited post and updated your editorial style memory!")
                st.rerun()

    if active_notes:
        with st.expander(f"🧠 Active Editorial Style Memory ({len(active_notes)} rules)", expanded=False):
            for idx, note in enumerate(active_notes, start=1):
                st.markdown(f"{idx}. {note}")


def main() -> None:
    st.title("Fin-AI News Pulse")
    st.caption(
        "Brazil-emphasized Economics & Finance + AI intelligence feed (Today → Yesterday → 2 Days Ago)."
    )

    # Initial Top Menu: Highlight the two main topics right up front
    menu_col1, menu_col2 = st.columns([2.2, 1.8])
    with menu_col1:
        selected_topic = st.radio(
            "Main Topics",
            options=["ALL", "Economics and Finance", "AI"],
            format_func=lambda t: (
                "📊 Economics and Finance"
                if t == "Economics and Finance"
                else ("🤖 AI" if t == "AI" else "🌐 All Main Topics")
            ),
            horizontal=True,
        )
    with menu_col2:
        region_filter = st.radio(
            "Region Focus",
            options=["ALL", "BR", "US", "GLOBAL"],
            format_func=lambda r: "All (BR Priority)" if r == "ALL" else REGION_FLAG[r],
            horizontal=True,
        )

    with st.sidebar:
        st.header("Feed Controls")
        if st.button("🔄 Refresh Live RSS Feeds", use_container_width=True):
            with st.spinner("Ingesting Today, Yesterday & 2 Days Ago feeds..."):
                fetched, inserted = sync_feeds()
            st.success(f"Fetched {fetched} articles ({inserted} new).")

        search_query = st.text_input(
            "Keyword / Ticker Search", placeholder="e.g. Selic, NVDA, Ibovespa..."
        )
        max_items = st.slider("Max Stories", min_value=15, max_value=150, value=60, step=15)

    db = SessionLocal()
    try:
        if not query_articles(db, limit=1):
            with st.spinner("Initial ingestion of Brazil, US & Global news feeds..."):
                sync_feeds()

        articles = query_articles(
            db,
            region=region_filter,
            topic=selected_topic,
            search=search_query or None,
            limit=max_items,
        )
        all_cached = query_articles(db, limit=250)

        # KPI Strip across the two main topics + regions
        econ_count = sum(1 for a in all_cached if a.topic == "Economics and Finance")
        ai_count = sum(1 for a in all_cached if a.topic == "AI")
        br_count = sum(1 for a in all_cached if a.region == "BR")
        today_count = sum(1 for a in all_cached if a.day_bucket == "Today")

        k1, k2, k3, k4 = st.columns(4)
        k1.metric("📊 Economics & Finance", econ_count)
        k2.metric("🤖 AI", ai_count)
        k3.metric("🇧🇷 Brazil Stories", br_count)
        k4.metric("📅 Today's News", today_count)

        tab_feed, tab_editorial = st.tabs(
            ["📰 3-Day News Feed (Today → Yesterday → 2 Days Ago)", "✍️ Morning Call & Closing Bell"]
        )

        with tab_feed:
            if not articles:
                st.info("No articles match the current filters in the 3-day window.")
            else:
                for bucket in ("Today", "Yesterday", "2 Days Ago"):
                    bucket_items = [a for a in articles if a.day_bucket == bucket]
                    st.subheader(f"{DAY_HEADERS[bucket]} ({len(bucket_items)})")
                    if not bucket_items:
                        st.caption("No stories in this day bucket for the current filter.")
                    else:
                        for art in bucket_items:
                            render_article_card(art)

        with tab_editorial:
            render_editorial_studio(db)
    finally:
        db.close()


if __name__ == "__main__":
    main()