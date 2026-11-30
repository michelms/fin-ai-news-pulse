# Fin-AI News Pulse

A two-phase **Economic, AI, and Finance** news intelligence platform with primary emphasis on **Brazil** alongside **US** and **Global** coverage.

* **Phase 1 (Current — Python):** Async multi-region RSS ingestion engine, AI sentiment/entity enrichment, SQLite persistence, FastAPI REST API, and an interactive Streamlit web dashboard.
* **Phase 2 (Next — Android):** Native Kotlin + Jetpack Compose mobile app consuming the FastAPI REST endpoints (`/news/feed`, `/news/briefing`).

---

## Architecture

```text
fin-ai-news-pulse/
├── config/
│   └── sources.yaml          # Weighted BR (~55%), US (~30%), Global (~15%) feeds
├── src/
│   ├── ingestion/
│   │   ├── models.py         # Pydantic news schemas & SHA-256 URL deduplication
│   │   └── rss_fetcher.py    # Async httpx + feedparser multi-source aggregator
│   ├── ai/
│   │   └── analyzer.py       # Financial sentiment scoring, takeaways & ticker extraction
│   ├── api/
│   │   ├── database.py       # SQLAlchemy + SQLite persistence layer
│   │   └── main.py           # FastAPI REST endpoints (/news/feed, /news/briefing)
│   └── web/
│       └── dashboard.py      # Streamlit web prototype
└── tests/                    # Pytest unit & FastAPI integration suite