# Fin-AI News Pulse

A two-phase **Economics and Finance + AI** news intelligence and editorial platform with primary emphasis on **Brazil** alongside **US** and **Global** coverage.

* **Phase 1 (Complete — Python):** Async multi-region RSS ingestion engine, strict 3-day rolling window (`Today` $\rightarrow$ `Yesterday` $\rightarrow$ `2 Days Ago`), financial sentiment/entity enrichment, authorial `Morning Call` & `Closing Bell` generator with persistent editorial feedback learning, FastAPI REST API, and an interactive Streamlit web dashboard.
* **Phase 2 (Next — Android):** Native Kotlin + Jetpack Compose mobile app consuming the FastAPI REST endpoints (`/news/feed`, `/news/briefing`, `/editorial/latest`).

---

## Core Features

* **Brazil-Weighted Regional Scoring:** Prioritizes Brazilian financial and tech outlets (*Brazil Journal*, *InfoMoney*, *NeoFeed*, *Money Times*) alongside US (*CNBC*, *TechCrunch*) and Global (*Financial Times*, *MIT Technology Review*) sources.
* **Two Unified Main Verticals:** Categorizes coverage cleanly into **`Economics and Finance`** and **`AI`**, surfaced directly in the top navigation menu.
* **Standardized 3-Day Feed Window:** Organizes stories sequentially in São Paulo time (`America/Sao_Paulo`) starting with **Today's News**, followed by **Yesterday's News**, and **2 Days Ago**.
* **Authorial `Morning Call` & `Closing Bell` Studio:** Synthesizes original pre-market and market-wrap columns from top-ranked stories (via Gemini 2.5 Flash when `GEMINI_API_KEY` is configured, with a structured offline fallback) and stores your manual edits and style feedback rules to sharpen future editions over time.

---

## Architecture

```text
fin-ai-news-pulse/
├── config/
│   └── sources.yaml          # Weighted BR (~55%), US (~30%), Global (~15%) feeds
├── src/
│   ├── ingestion/
│   │   ├── models.py         # Pydantic schemas, 2-topic taxonomy & SHA-256 deduplication
│   │   └── rss_fetcher.py    # Async httpx + feedparser fetcher with 3-day window filter
│   ├── ai/
│   │   ├── analyzer.py       # Financial sentiment scoring, takeaways & ticker extraction
│   │   └── editorial.py      # Authorial Morning Call & Closing Bell generator + style memory
│   ├── api/
│   │   ├── database.py       # SQLAlchemy + SQLite persistence (articles, columns & feedback)
│   │   └── main.py           # FastAPI REST endpoints (/news/* & /editorial/*)
│   └── web/
│       └── dashboard.py      # Streamlit web prototype & editorial feedback studio
└── tests/                    # Pytest unit & FastAPI integration suite
```

---

## Quickstart

Requires Python >=3.14 and [uv](https://docs.astral.sh/uv/):

```powershell
# 1. Sync dependencies
uv sync

# 2. (Optional) Configure Gemini API key in .env for LLM-written Morning Call / Closing Bell columns
Set-Content -Path .env -Value "GEMINI_API_KEY=your_api_key_here"

# 3. Run the test suite
uv run pytest -v

# 4. Launch the Streamlit Web Dashboard & Editorial Studio
uv run streamlit run src/web/dashboard.py

# 5. Or start the FastAPI backend (Swagger UI at [http://127.0.0.1:8000/docs](http://127.0.0.1:8000/docs))
uv run uvicorn src.api.main:app --reload
```