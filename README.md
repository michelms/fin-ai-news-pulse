# Fin-AI News Pulse

**Brazil-weighted Economics & Finance + AI intelligence**, with a live market board and
authorial *Morning Call* / *Closing Bell* columns that improve every time you edit them.

* **Phase 1 (Python — complete):** async multi-region RSS ingestion, a strict 3-day
  rolling window (Today → Yesterday → 2 Days Ago), market-relevance gating, sentiment and
  entity enrichment, cross-source story clustering, a scored feed with explainable
  rankings, live market data, and an authorial column engine with persistent style memory.
* **Phase 2 (Android — next):** native Kotlin + Jetpack Compose app consuming the REST
  endpoints (`/news/feed`, `/news/clusters`, `/news/briefing`, `/market/board`,
  `/editorial/latest`).

---

## What changed in v1.0

The original pipeline was sound but flat: every headline from the same outlet scored the
same, the same story appeared five times, and the columns were generated from a flat list
of links. v1.0 rebuilds the intelligence layer and the reading experience around it.

### Intelligence

| Capability | What it does |
| --- | --- |
| **Market relevance gate** | Scores every story for market/AI signal and rejects celebrity, politics, sport and consumer-buying-guide content. A microSD card review can no longer lead a Morning Call. |
| **Cross-source clustering** | The same story from five outlets becomes one cluster with five sources — and corroboration becomes a free importance signal. |
| **Pulse & Impact scores** | Two distinct, explainable numbers: *pulse* (how hot and confirmed is this story) and *impact* (how much it matters for a Brazilian investor). Every score carries its reasons. |
| **Weighted sentiment** | Bilingual pt-BR/EN lexicon with phrase precedence (*"queda da Selic"* is bullish), negation handling and intensifiers. |
| **Theme taxonomy** | Ten drivers — monetary policy, fiscal, equities, FX, AI infrastructure, AI models, regulation, commodities, tech, global macro — used for filtering, clustering and column structure. |
| **Entity universe** | B3 equities and ADRs, global index proxies, FX, rates, commodities, crypto and macro indicators, with Portuguese/English alias resolution (`"Petrobras" → PETR4`). |
| **Live Market Board** | Ibovespa, USD/BRL, S&P 500, Nasdaq, VIX, US 10Y, gold, oil, BTC and more, with sparklines, a risk tone (`Risk-On` / `Risk-Off`) and a disk cache that degrades to *stale* rather than to zeros. |

### The columns

* **Plan-driven.** Stories are selected against per-section quotas, so Brazilian macro
  cannot be drowned out by global AI news.
* **Grounded.** The Market Board is injected as exact numbers, and the scorecard section is
  always rendered deterministically — a price can never be hallucinated.
* **Complete.** Sections the model omits are filled by a data-driven renderer, so the column
  is well formed even with no LLM available.
* **Validated.** Tickers that do not exist in the source material are stripped, and thin
  drafts fall back to the deterministic renderer.
* **Distinct.** A Morning Call frames the session ahead; a Closing Bell frames what the
  session priced. They read differently by construction.
* **Learning.** Every edit is diffed against the draft the engine produced, and concrete
  rules are extracted — preferred length, sentence length, bullet density, section usage,
  vocabulary — and applied to future editions.

### Experience

* **A magazine front end** at `/pulse`: market board with sparklines, lead story, theme
  filters, corroborated-story rail, and the column rendered inline.
* **An upgraded Streamlit dashboard** with the same intelligence layer plus the editorial
  studio, export and rule management.
* **A real CLI** (`fin-ai-news-pulse`) — the entry point declared in `pyproject.toml` now
  exists.
* **Extended API** with clusters, themes, market board, style rules, version history and
  Markdown export.

---

## Quickstart

Requires Python `>=3.14` and [uv](https://docs.astral.sh/uv/):

```bash
# 1. Install
uv sync

# 2. (Optional) LLM key for LLM-written columns - the engine degrades gracefully without it
echo "GEMINI_API_KEY=your_key" > .env

# 3. Ingest the feeds
uv run fin-ai-news-pulse refresh

# 4. Read the feed, the board, or write a column
uv run fin-ai-news-pulse feed --limit 20 --themes
uv run fin-ai-news-pulse board
uv run fin-ai-news-pulse morning-call --out data/morning-call.md

# 5. Run the API + the magazine dashboard (http://127.0.0.1:8000/pulse)
uv run fin-ai-news-pulse serve --reload

# 6. Or the Streamlit dashboard + editorial studio
uv run streamlit run src/web/dashboard.py

# 7. Tests
uv run pytest -q
```

---

## Architecture

```text
fin-ai-news-pulse/
├── config/
│   └── sources.yaml            # 13 weighted feeds (BR ~62%, US ~23%, Global ~15%)
├── src/
│   ├── core/                   # the intelligence layer
│   │   ├── config.py           # env-driven settings
│   │   ├── text.py             # normalisation, stemming, similarity, truncation
│   │   ├── entities.py         # ticker & macro entity universe
│   │   ├── sentiment.py        # weighted bilingual lexicon
│   │   ├── themes.py           # 10-driver taxonomy + classifier
│   │   ├── relevance.py        # market-relevance gate
│   │   ├── clustering.py       # cross-source story clustering
│   │   ├── scoring.py          # pulse / impact scores
│   │   └── market_data.py      # live quotes, caching, risk tone
│   ├── ingestion/
│   │   ├── models.py           # Pydantic schemas, 2-topic taxonomy, dedup keys
│   │   └── rss_fetcher.py      # async ingestion, per-feed health, 3-day window
│   ├── ai/
│   │   ├── analyzer.py         # 4-pass enrichment pipeline
│   │   ├── editorial.py        # plan → prompt → compose → validate
│   │   ├── renderers.py        # deterministic section renderers
│   │   ├── llm.py              # Gemini / OpenAI-compatible abstraction
│   │   └── style_memory.py     # learns rules from your edits
│   ├── api/
│   │   ├── database.py         # SQLAlchemy + SQLite, additive migrations
│   │   └── main.py             # FastAPI endpoints
│   ├── web/
│   │   ├── dashboard.py        # Streamlit dashboard + editorial studio
│   │   └── static/             # the magazine front end (HTML/CSS/JS)
│   └── fin_ai_news_pulse.py    # CLI
└── tests/                      # 38 unit & integration tests
```

---

## How the ranking works

A story's **pulse score** (0–100) is a weighted geometric mean of six factors:

| Factor | Weight | Meaning |
| --- | --- | --- |
| Recency | 1.7 | exponential decay, 18h half-life |
| Authority | 1.1 | source priority × region weight (Tier 1/2/3) |
| Corroboration | 1.4 | number of independent outlets carrying it |
| Salience | 1.0 | strength of the directional signal |
| Density | 0.6 | is there enough body text to be worth reading |
| Importance | 2.2 | theme weight × market relevance |

Its **impact score** answers a different question: what does this mean for a Brazilian
investor? It weights the theme, the region, anchor assets (Selic, IPCA, Ibovespa, Petrobras)
and source authority.

Both are explainable — each article carries the reasons behind its score.

---

## API

| Method | Endpoint | Purpose |
| --- | --- | --- |
| `GET` | `/health` | status, version, LLM provider, cache state |
| `POST` | `/news/refresh` | re-ingest every feed, with per-source health |
| `GET` | `/news/feed` | the scored feed (theme, region, sentiment, ticker, window filters) |
| `GET` | `/news/clusters` | the same stories, grouped and corroborated |
| `GET` | `/news/themes` | per-theme aggregates and pulse |
| `GET` | `/news/briefing` | executive briefing + market mood |
| `GET` | `/market/board` | live quotes and risk tone |
| `POST` | `/editorial/generate` | write a Morning Call / Closing Bell |
| `GET` | `/editorial/latest` | latest stored edition |
| `GET` | `/editorial/list` | recent editions |
| `GET` | `/editorial/versions/{id}` | revision history |
| `PUT` | `/editorial/edit` | save an edit (and learn from it) |
| `POST` | `/editorial/feedback` | add a manual style note |
| `GET` | `/editorial/rules` | active style memory |
| `DELETE` | `/editorial/rules/{id}` | retire a learned rule |
| `GET` | `/export/editorial.md` | export the latest edition |

Interactive docs at `/docs`.

---

## Configuration

Everything is env-driven; see `src/core/config.py`.

| Variable | Default | Purpose |
| --- | --- | --- |
| `GEMINI_API_KEY` | — | Gemini access for LLM-written columns |
| `OPENAI_API_KEY` / `OPENAI_BASE_URL` | — | any OpenAI-compatible endpoint |
| `LLM_PROVIDER` | `auto` | `auto`, `gemini`, `openai`, `none` |
| `LLM_MODEL` | `gemini-2.5-flash` | model id |
| `MARKET_DATA_ENABLED` | `1` | set to `0` to run without live quotes |
| `MARKET_CACHE_TTL` | `900` | market board cache lifetime (seconds) |
| `AUTO_INGEST` | `1` | ingest on startup when the cache is stale |
| `MAX_ITEMS_PER_FEED` | `30` | per-feed item cap |
| `CLUSTER_SIMILARITY_THRESHOLD` | `0.22` | clustering sensitivity |
| `RECENCY_HALF_LIFE_HOURS` | `18` | pulse decay |

---

## Notes on sources

The 3-day window and São Paulo bucketing are strict product requirements, so a feed that
publishes less often will contribute little in any given window — `MIT Technology Review`,
for example, is weekly. Feeds publish their own state: the dashboard and the CLI report
per-source health, and `InfoMoney`'s section feeds are currently empty while its root feed
is healthy.
