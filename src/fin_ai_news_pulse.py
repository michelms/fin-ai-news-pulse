"""Command line interface for Fin-AI News Pulse.

```bash
uv run fin-ai-news-pulse refresh          # ingest every feed
uv run fin-ai-news-pulse board            # live market board
uv run fin-ai-news-pulse feed --limit 20  # scored feed
uv run fin-ai-news-pulse morning-call     # write and store the column
uv run fin-ai-news-pulse serve            # run the API + dashboard
```
"""

from __future__ import annotations

import argparse
import asyncio
import sys
from pathlib import Path

ROOT_DIR = Path(__file__).resolve().parents[1]
if str(ROOT_DIR) not in sys.path:
    sys.path.insert(0, str(ROOT_DIR))

from src.ai.analyzer import enrich_articles, summarize_themes
from src.ai.editorial import generate_editorial_post
from src.api.database import (
    SessionLocal,
    finish_ingestion_run,
    get_latest_editorial_post,
    list_editorial_feedback,
    list_style_rules,
    query_articles,
    save_editorial_post,
    start_ingestion_run,
    upsert_articles,
)
from src.core.market_data import fetch_quotes, market_mood
from src.ingestion.rss_fetcher import ingest_all_feeds_detailed


def _db():
    return SessionLocal()


def cmd_refresh(args: argparse.Namespace) -> int:
    """Ingest every feed and report per-source health."""
    db = _db()
    run = start_ingestion_run(db)
    try:
        raw, stats = asyncio.run(ingest_all_feeds_detailed())
        enriched = enrich_articles(raw)
        inserted = upsert_articles(db, enriched)
        finish_ingestion_run(db, run, len(raw), inserted, status="ok")
    except Exception as exc:
        finish_ingestion_run(db, run, 0, 0, status="error", detail=str(exc))
        print(f"✗ ingestion failed: {exc}", file=sys.stderr)
        db.close()
        return 1

    print(f"✓ fetched {len(raw)} articles · {inserted} new · {len(enriched)} enriched")
    print()
    for status in stats:
        icon = "✓" if status.get("ok") else "✗"
        detail = f" — {status.get('error')}" if status.get("error") else ""
        print(f"  {icon} {status['source']:<28} {status.get('count', 0):>3} items{detail}")
    on_topic = sum(1 for a in enriched if a.on_topic)
    print(f"\n  on-topic after relevance gate: {on_topic}/{len(enriched)}")
    db.close()
    return 0


def cmd_board(args: argparse.Namespace) -> int:
    """Print the live market board."""
    quotes = fetch_quotes(force=args.refresh)
    mood = market_mood(quotes)
    print(f"Tom de mercado: {mood['tone']}  (média {mood['avg_change_pct']:+.2f}%)\n")
    for quote in quotes:
        price = quote.price if quote.price is not None else "n/d"
        pct = f"{quote.change_pct:+.2f}%" if quote.change_pct is not None else "n/d"
        print(f"  {quote.symbol:<12} {quote.label:<22} {str(price):>12}  {pct:>8}  [{quote.status}]")
    return 0


def cmd_feed(args: argparse.Namespace) -> int:
    """Print the scored feed."""
    db = _db()
    articles = query_articles(
        db,
        region=args.region,
        topic=args.topic,
        window_days=args.window,
        order_by=args.order,
        limit=args.limit,
    )
    if not articles:
        print("No stories in the current window. Try: fin-ai-news-pulse refresh")
        db.close()
        return 0

    print(f"{len(articles)} stories\n")
    for bucket in ("Today", "Yesterday", "2 Days Ago"):
        items = [a for a in articles if a.day_bucket == bucket]
        if not items:
            continue
        print(f"── {bucket} ({len(items)}) " + "─" * 46)
        for article in items:
            confirm = f" ×{article.corroboration_count}" if article.corroboration_count > 1 else ""
            entities = ",".join(article.entities[:3])
            print(
                f"  {article.pulse_score:5.1f} | {article.sentiment:<8} | "
                f"{article.theme_label[:22]:<22} | {article.title[:64]}{confirm}"
            )
            if entities:
                print(f"          {entities}")

    if args.themes:
        print("\n── Themes " + "─" * 56)
        for row in summarize_themes(articles):
            print(
                f"  {row['label']:<34} {row['count']:>3} stories · "
                f"pulse {row['pulse']:.0f} · "
                f"🟢{row['bullish']} 🔴{row['bearish']} ⚪{row['neutral']}"
            )
    db.close()
    return 0


def _generate(edition_type: str, export_to: str | None) -> int:
    db = _db()
    articles = query_articles(db, limit=60)
    feedback = [r.feedback_note for r in reversed(list_editorial_feedback(db, limit=25))]
    learned = [r.rule for r in reversed(list_style_rules(db, edition_type=edition_type, limit=20))]
    quotes = fetch_quotes()

    draft = generate_editorial_post(
        edition_type,
        articles,
        feedback_notes=feedback,
        market_quotes=quotes,
        learned_rules=learned,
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
    db.close()

    print(draft.body_markdown)
    if draft.quality_issues:
        print("\n── Quality report ──")
        for issue in draft.quality_issues:
            print(f"  • {issue}")

    if export_to:
        path = Path(export_to)
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(draft.body_markdown, encoding="utf-8")
        print(f"\n✓ written to {path}")
    return 0


def cmd_morning_call(args: argparse.Namespace) -> int:
    return _generate("Morning Call", args.out)


def cmd_closing_bell(args: argparse.Namespace) -> int:
    return _generate("Closing Bell", args.out)


def cmd_export(args: argparse.Namespace) -> int:
    """Export the latest stored edition."""
    db = _db()
    post = get_latest_editorial_post(db, args.edition)
    db.close()
    if post is None:
        print(f"No {args.edition} generated yet.", file=sys.stderr)
        return 1
    text = post.body_markdown
    if args.out:
        path = Path(args.out)
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")
        print(f"✓ written to {path}")
    else:
        print(text)
    return 0


def cmd_serve(args: argparse.Namespace) -> int:
    """Run the FastAPI server (API + dashboard)."""
    import uvicorn

    uvicorn.run(
        "src.api.main:app",
        host=args.host,
        port=args.port,
        reload=args.reload,
    )
    return 0


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="fin-ai-news-pulse",
        description="Fin-AI News Pulse — Brazil-weighted finance & AI intelligence.",
    )
    sub = parser.add_subparsers(dest="command", required=True)

    p = sub.add_parser("refresh", help="ingest every RSS feed")
    p.set_defaults(func=cmd_refresh)

    p = sub.add_parser("board", help="print the live market board")
    p.add_argument("--refresh", action="store_true", help="bypass the cache")
    p.set_defaults(func=cmd_board)

    p = sub.add_parser("feed", help="print the scored feed")
    p.add_argument("--limit", type=int, default=40)
    p.add_argument("--region", default="ALL", choices=["ALL", "BR", "US", "GLOBAL"])
    p.add_argument("--topic", default="ALL", choices=["ALL", "Economics and Finance", "AI"])
    p.add_argument("--window", type=int, default=3, help="days back (0 = archive)")
    p.add_argument("--order", default="pulse", choices=["pulse", "impact", "recency"])
    p.add_argument("--themes", action="store_true", help="also print the theme breakdown")
    p.set_defaults(func=cmd_feed)

    p = sub.add_parser("morning-call", help="generate the Morning Call column")
    p.add_argument("--out", help="write the column to this Markdown file")
    p.set_defaults(func=cmd_morning_call)

    p = sub.add_parser("closing-bell", help="generate the Closing Bell column")
    p.add_argument("--out", help="write the column to this Markdown file")
    p.set_defaults(func=cmd_closing_bell)

    p = sub.add_parser("export", help="export the latest stored column")
    p.add_argument("--edition", default="Morning Call", choices=["Morning Call", "Closing Bell"])
    p.add_argument("--out", help="write to this file (default: stdout)")
    p.set_defaults(func=cmd_export)

    p = sub.add_parser("serve", help="run the API and the dashboard")
    p.add_argument("--host", default="127.0.0.1")
    p.add_argument("--port", type=int, default=8000)
    p.add_argument("--reload", action="store_true")
    p.set_defaults(func=cmd_serve)

    return parser


def main(argv: list[str] | None = None) -> int:
    """Entry point for the `fin-ai-news-pulse` console script."""
    parser = build_parser()
    args = parser.parse_args(argv)
    try:
        return int(args.func(args) or 0)
    except KeyboardInterrupt:
        return 130


if __name__ == "__main__":
    raise SystemExit(main())
