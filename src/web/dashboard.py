"""Streamlit dashboard and editorial studio.

The FastAPI-served front end at `/pulse` is the primary reading experience;
this Streamlit app stays as the no-build workflow and as the place where the
author actually writes. It carries the same intelligence layer: Market Board,
theme filters, corroborated stories, and an editorial studio that learns from
every edit.
"""

from __future__ import annotations

import asyncio
import sys
from pathlib import Path

ROOT_DIR = Path(__file__).resolve().parents[2]
if str(ROOT_DIR) not in sys.path:
    sys.path.insert(0, str(ROOT_DIR))

import streamlit as st

from src.ai.analyzer import enrich_articles, summarize_themes
from src.ai.editorial import EditionType, generate_editorial_post
from src.ai.llm import get_client
from src.ai.style_memory import learn_from_edit
from src.api.database import (
    SessionLocal,
    add_editorial_feedback,
    add_style_rule,
    deactivate_style_rule,
    finish_ingestion_run,
    get_latest_editorial_post,
    list_editorial_feedback,
    list_style_rules,
    query_articles,
    save_editorial_post,
    start_ingestion_run,
    upsert_articles,
)
from src.core.clustering import cluster_articles
from src.core.config import SETTINGS
from src.core.market_data import fetch_quotes, market_mood
from src.core.themes import theme_for_key
from src.ingestion.models import DayBucket
from src.ingestion.rss_fetcher import ingest_all_feeds_detailed

st.set_page_config(
    page_title="Fin-AI News Pulse — BR | US | Global",
    page_icon="📡",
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

STYLE_CSS = """
<style>
  .block-container { padding-top: 1.4rem; }
  .pulse-metric {
    font-size: 1.45rem; font-weight: 700; color: #f0b429; line-height: 1.1;
  }
  .pulse-label {
    font-size: .68rem; letter-spacing: .11em; text-transform: uppercase;
    color: #8b95ab;
  }
  .quote-tile {
    border: 1px solid rgba(128,128,128,.28); border-radius: .55rem;
    padding: .5rem .7rem; margin-bottom: .35rem;
  }
  .quote-up { color: #2ecc71; font-weight: 650; }
  .quote-down { color: #ff5f56; font-weight: 650; }
  .quote-sym { font-size: .68rem; letter-spacing: .09em; color: #8b95ab; }
  .quote-val { font-size: 1.08rem; font-weight: 650; }
</style>
"""
st.markdown(STYLE_CSS, unsafe_allow_html=True)


def sync_feeds() -> tuple[int, int, list[dict]]:
    """Ingest every feed and report per-source health."""
    db = SessionLocal()
    run = start_ingestion_run(db)
    try:
        raw, stats = asyncio.run(ingest_all_feeds_detailed())
        enriched = enrich_articles(raw)
        inserted = upsert_articles(db, enriched)
        finish_ingestion_run(db, run, len(raw), inserted, status="ok")
        return len(raw), inserted, stats
    except Exception as exc:
        finish_ingestion_run(db, run, 0, 0, status="error", detail=str(exc))
        raise
    finally:
        db.close()


def render_market_board() -> dict:
    """Render the Market Board as a horizontal strip of live quotes."""
    quotes = fetch_quotes()
    mood = market_mood(quotes)
    if not quotes:
        st.info("Sem dados de mercado disponíveis no momento.")
        return mood

    cols = st.columns(len(quotes))
    for col, quote in zip(cols, quotes, strict=False):
        with col:
            direction = (
                "quote-up" if (quote.change_pct or 0) > 0
                else "quote-down" if (quote.change_pct or 0) < 0
                else ""
            )
            pct = f"{quote.change_pct:+.2f}%" if quote.change_pct is not None else "n/d"
            st.markdown(
                f'<div class="quote-tile">'
                f'<div class="quote-sym">{quote.symbol}</div>'
                f'<div class="quote-val">{quote.price if quote.price is not None else "n/d"}</div>'
                f'<div class="{direction}">{pct}</div>'
                f"</div>",
                unsafe_allow_html=True,
            )

    best = mood.get("best") or {}
    worst = mood.get("worst") or {}
    tone = mood.get("tone", "—")
    icon = {"Risk-On": "🟢", "Risk-Off": "🔴"}.get(tone, "⚪")
    st.caption(
        f"{icon} **Tom de mercado: {tone}** · média {mood.get('avg_change_pct', 0):+.2f}% "
        f"({mood.get('advancers', 0)} em alta / {mood.get('decliners', 0)} em baixa) · "
        f"melhor {best.get('label', 'n/d')} ({best.get('change_pct', 0):+.2f}%) · "
        f"pior {worst.get('label', 'n/d')} ({worst.get('change_pct', 0):+.2f}%)"
    )
    return mood


def render_article_card(art) -> None:
    """One story card with its pulse score and explainability tags."""
    with st.container(border=True):
        meta_left, score_col, meta_right = st.columns([3, 1, 2])
        with meta_left:
            region_tag = REGION_FLAG.get(art.region, art.region)
            local_time = art.published_at.astimezone(
                __import__("zoneinfo").ZoneInfo(SETTINGS.market_tz)
            )
            st.markdown(
                f"**{region_tag}** · `{art.theme_label}` · *{art.source_name}* · "
                f"{local_time.strftime('%d/%m %H:%M')} BRT"
            )
        with score_col:
            st.markdown(
                f'<div class="pulse-metric">{art.pulse_score:.0f}</div>'
                f'<div class="pulse-label">pulse</div>',
                unsafe_allow_html=True,
            )
        with meta_right:
            st.markdown(
                f"<div style='text-align:right; font-weight:600;'>"
                f"{SENTIMENT_BADGE.get(art.sentiment, art.sentiment)} · "
                f"impact {art.impact_score:.0f}</div>",
                unsafe_allow_html=True,
            )

        st.markdown(f"#### [{art.title}]({art.url})")
        st.write(art.bullet_summary or art.executive_summary)

        tags = []
        if art.entities:
            tags.append("**Entities:** " + " ".join(f"`{e}`" for e in art.entities[:5]))
        if art.corroboration_count > 1:
            tags.append(f"**Confirmado por {art.corroboration_count} veículos**")
        if art.source_tier == "Tier 1":
            tags.append("**Tier 1**")
        if art.score_reasons:
            tags.append(" · ".join(art.score_reasons[:3]))
        if tags:
            st.caption(" · ".join(tags))


def render_clusters(articles) -> None:
    """Stories confirmed by more than one outlet."""
    clusters = [c for c in cluster_articles(articles) if c.corroboration > 1]
    if not clusters:
        st.caption("Nenhuma história confirmada por múltiplos veículos nesta janela.")
        return
    for cluster in clusters[:12]:
        with st.container(border=True):
            st.markdown(
                f"**{cluster.corroboration} veículos** · "
                f"{REGION_FLAG.get(cluster.regions[0], cluster.regions[0] if cluster.regions else '')} · "
                f"{theme_for_key(cluster.theme).label}"
            )
            st.markdown(f"#### [{cluster.lead.title}]({cluster.lead.url})")
            st.caption(
                f"{cluster.lead.source_name} · "
                + " · ".join(s for s in cluster.sources if s != cluster.lead.source_name)
            )


def render_editorial_studio(db) -> None:
    """Write, refine and publish the Morning Call / Closing Bell."""
    st.subheader("✍️ Authorial Columns — Morning Call & Closing Bell")
    st.caption(
        "AI-drafted market columns synthesised from your top Brazil, US & Global stories, "
        "grounded in live market data. Edit the text or add feedback notes below — the "
        "engine learns from your edits and applies the rules to future editions."
    )

    col_sel, col_gen, col_exp = st.columns([2, 1, 1])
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
    with col_exp:
        st.write("")
        export_clicked = st.button(
            "⬇️ Export Markdown",
            use_container_width=True,
        )

    feedback_rows = list_editorial_feedback(db, limit=25)
    active_notes = [r.feedback_note for r in reversed(feedback_rows)]
    rule_rows = list_style_rules(db, edition_type=edition_type, limit=20)
    learned_rules = [r.rule for r in reversed(rule_rows)]

    if generate_clicked:
        top_articles = query_articles(db, limit=60)
        quotes = fetch_quotes()
        with st.spinner(f"Drafting authorial {edition_type}…"):
            draft = generate_editorial_post(
                edition_type,
                top_articles,
                feedback_notes=active_notes,
                market_quotes=quotes,
                learned_rules=learned_rules,
            )
            save_editorial_post(
                db,
                edition_type=draft.edition_type,
                edition_date=draft.edition_date,
                headline=draft.headline,
                body_markdown=draft.body_markdown,
                provider=draft.provider,
                quality=draft.quality_issues,
                market_snapshot=draft.market_snapshot,
            )
        st.success(f"{edition_type} ({draft.edition_date}) generated!")
        if draft.quality_issues:
            with st.expander("Quality report"):
                for issue in draft.quality_issues:
                    st.text(f"• {issue}")

    post = get_latest_editorial_post(db, edition_type)
    if post is None:
        st.info(f"No {edition_type} drafted yet. Click **Generate Fresh {edition_type}** above.")
    else:
        st.markdown(f"### {post.headline}")
        st.caption(f"Edition Date: {post.edition_date} · provider: {post.provider}")
        st.markdown(post.body_markdown)

        if export_clicked:
            st.download_button(
                "Download column (.md)",
                data=(
                    f"# {post.headline}\n\n"
                    f"_{post.edition_type} - {post.edition_date}_\n\n{post.body_markdown}"
                ),
                file_name=f"{post.edition_type.lower().replace(' ', '-')}-{post.edition_date}.md",
                mime="text/markdown",
            )

        with st.expander("✏️ Edit Post & Give Writing Feedback (Trains Future Editions)", expanded=False):
            edited_headline = st.text_input("Headline", value=post.headline, key=f"hl_{edition_type}")
            edited_body = st.text_area(
                "Column Body (Markdown)",
                value=post.body_markdown,
                height=320,
                key=f"body_{edition_type}",
            )
            new_feedback = st.text_input(
                "Style / Editorial Feedback Note (optional — saved for future AI generations)",
                placeholder="e.g. Keep paragraphs shorter, emphasise Selic & DI curve impact first, avoid jargon…",
                key=f"fb_{edition_type}",
            )
            if st.button("💾 Save Edits & Feedback", key=f"save_{edition_type}"):
                new_rules: list[str] = []
                if post.body_markdown and len(edited_body.strip()) >= 200:
                    learning = learn_from_edit(post.body_markdown, edited_body)
                    new_rules = learning.rules
                    for rule in learning.rules:
                        add_style_rule(db, rule, edition_type=edition_type, source="learned")
                save_editorial_post(
                    db,
                    edition_type=edition_type,
                    edition_date=post.edition_date,
                    headline=edited_headline,
                    body_markdown=edited_body,
                    provider="author",
                )
                if new_feedback.strip():
                    add_editorial_feedback(db, new_feedback.strip(), edition_type=edition_type)
                if new_rules:
                    st.success(
                        "Saved — and learned "
                        f"{len(new_rules)} new style rule(s) from your edit."
                    )
                else:
                    st.success("Saved edited post and updated your editorial style memory!")
                st.rerun()

    if active_notes or learned_rules:
        with st.expander(
            f"🧠 Active Editorial Style Memory "
            f"({len(active_notes)} notes · {len(learned_rules)} learned)",
            expanded=False,
        ):
            if learned_rules:
                st.markdown("**Learned from your edits:**")
                for rule in learned_rules:
                    st.markdown(f"• {rule}")
            if active_notes:
                st.markdown("**Your notes:**")
                for idx, note in enumerate(active_notes, start=1):
                    st.markdown(f"{idx}. {note}")

            stale = list_style_rules(db, edition_type=edition_type, limit=50)
            if stale:
                st.markdown("**Remove a rule:**")
                for rule in stale:
                    if st.button(f"🗑️ {rule.rule[:70]}", key=f"del_{rule.id}"):
                        deactivate_style_rule(db, rule.id)
                        st.rerun()


def main() -> None:
    st.title("Fin-AI News Pulse")
    st.caption(
        "Brazil-weighted Economics & Finance + AI intelligence, with a live market board "
        "and authorial Morning Call / Closing Bell columns."
    )

    client = get_client()
    st.caption(
        f"LLM provider: **{client.provider}** · "
        f"Market data: **{'on' if SETTINGS.market_enabled else 'off'}** · "
        f"Window: **Today → Yesterday → 2 Days Ago**"
    )

    with st.sidebar:
        st.header("Feed Controls")
        if st.button("🔄 Refresh Live RSS Feeds", use_container_width=True):
            with st.spinner("Ingesting Brazil, US & Global feeds…"):
                fetched, inserted, stats = sync_feeds()
            healthy = sum(1 for s in stats if s.get("ok"))
            st.success(f"Fetched {fetched} articles ({inserted} new, {healthy}/{len(stats)} feeds healthy).")
            with st.expander("Feed health"):
                for status in stats:
                    icon = "✅" if status.get("ok") else "❌"
                    st.text(
                        f"{icon} {status['source']}: {status.get('count', 0)} items"
                        + (f" — {status.get('error', '')}" if status.get("error") else "")
                    )

        search_query = st.text_input(
            "Keyword / Ticker Search", placeholder="e.g. Selic, NVDA, Ibovespa…"
        )
        max_items = st.slider("Max Stories", min_value=15, max_value=200, value=80, step=15)
        window_days = st.radio(
            "Window",
            options=[3, 0],
            format_func=lambda w: "3 dias" if w == 3 else "Arquivo completo",
            index=0,
        )
        order_by = st.selectbox(
            "Order by",
            options=["pulse", "impact", "recency"],
            format_func=lambda o: {"pulse": "Pulse", "impact": "Impact", "recency": "Recência"}[o],
        )

    db = SessionLocal()
    try:
        if not query_articles(db, limit=1, window_days=0):
            with st.spinner("Initial ingestion of Brazil, US & Global news feeds…"):
                sync_feeds()

        articles = query_articles(
            db,
            search=search_query or None,
            window_days=window_days,
            order_by=order_by,
            limit=max_items,
        )
        cached = query_articles(db, window_days=0, limit=500)

        st.subheader("📈 Market Board")
        render_market_board()

        econ_count = sum(1 for a in cached if a.topic == "Economics and Finance")
        ai_count = sum(1 for a in cached if a.topic == "AI")
        br_count = sum(1 for a in cached if a.region == "BR")
        on_topic = sum(1 for a in cached if a.on_topic)

        k1, k2, k3, k4, k5 = st.columns(5)
        k1.metric("📊 Economics & Finance", econ_count)
        k2.metric("🤖 AI", ai_count)
        k3.metric("🇧🇷 Brazil Stories", br_count)
        k4.metric("🎯 On-topic", on_topic)
        k5.metric("📅 Today's News", sum(1 for a in cached if a.day_bucket == "Today"))

        tab_feed, tab_themes, tab_clusters, tab_editorial = st.tabs(
            [
                "📰 News Feed",
                "🧭 Themes",
                "🔗 Confirmed Stories",
                "✍️ Morning Call & Closing Bell",
            ]
        )

        with tab_feed:
            menu_col1, menu_col2, menu_col3 = st.columns([2.2, 1.8, 1.8])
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
                    key="topic_filter",
                )
            with menu_col2:
                region_filter = st.radio(
                    "Region Focus",
                    options=["ALL", "BR", "US", "GLOBAL"],
                    format_func=lambda r: "All (BR Priority)" if r == "ALL" else REGION_FLAG[r],
                    horizontal=True,
                    key="region_filter",
                )
            with menu_col3:
                sentiment_filter = st.selectbox(
                    "Sentiment",
                    ["ALL", "Bullish", "Bearish", "Neutral"],
                    key="sentiment_filter",
                )

            filtered = [
                a
                for a in articles
                if (selected_topic == "ALL" or a.topic == selected_topic)
                and (region_filter == "ALL" or a.region == region_filter)
                and (sentiment_filter == "ALL" or a.sentiment == sentiment_filter)
            ]

            if not filtered:
                st.info("No articles match the current filters in the 3-day window.")
            else:
                hero = max(filtered, key=lambda a: a.pulse_score)
                with st.container(border=True):
                    st.markdown("##### 🏆 Lead Story")
                    st.markdown(f"#### [{hero.title}]({hero.url})")
                    st.write(hero.bullet_summary or hero.executive_summary)
                    st.caption(
                        f"Pulse {hero.pulse_score:.0f} · Impact {hero.impact_score:.0f} · "
                        f"{hero.source_name} · {hero.theme_label}"
                    )

                for bucket in ("Today", "Yesterday", "2 Days Ago"):
                    bucket_items = [a for a in filtered if a.day_bucket == bucket]
                    st.subheader(f"{DAY_HEADERS[bucket]} ({len(bucket_items)})")
                    if not bucket_items:
                        st.caption("No stories in this day bucket for the current filter.")
                    else:
                        for art in bucket_items:
                            render_article_card(art)

        with tab_themes:
            theme_rows = summarize_themes(cached)
            if not theme_rows:
                st.info("No themes computed yet.")
            for row in theme_rows:
                left, right = st.columns([4, 1])
                with left:
                    st.markdown(f"**{row['label']}** · {row['count']} stories")
                    st.caption(
                        f"🟢 {row['bullish']} · 🔴 {row['bearish']} · ⚪ {row['neutral']}"
                        + (f" · Ativos: {', '.join(row['top_entities'])}" if row["top_entities"] else "")
                    )
                with right:
                    st.metric("Pulse", row["pulse"])
                st.progress(min(1.0, row["pulse"] / 100))

        with tab_clusters:
            st.caption(
                "Stories carried by more than one outlet — the strongest confirmation "
                "signal in the feed."
            )
            render_clusters(cached)

        with tab_editorial:
            render_editorial_studio(db)
    finally:
        db.close()


if __name__ == "__main__":
    main()
