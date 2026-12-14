# Fin-AI News Pulse

**Brazil-weighted Economics & Finance + AI intelligence**, with a live market board and
authorial *Morning Call* / *Closing Bell* columns that improve every time you edit them.

* **Rust backend:** async multi-region RSS ingestion, a strict 3-day rolling window
  (Today → Yesterday → 2 Days Ago), market-relevance gating, sentiment and entity
  enrichment, cross-source story clustering, a scored feed with explainable rankings,
  live market data, and an authorial column engine with persistent style memory.
* **Static front end:** a magazine dashboard served by the Axum API at `/pulse`.
* **Next:** a native Kotlin + Jetpack Compose app consuming the same REST endpoints
  (`/news/feed`, `/news/clusters`, `/news/briefing`, `/market/board`,
  `/editorial/latest`).

---

## Quickstart

Requires a stable Rust toolchain (edition 2024):

```bash
# 1. Validate configuration, sources and SQLite migrations
cargo run -- check

# 2. (Optional) export LLM credentials - the engine degrades gracefully without them
export GEMINI_API_KEY=your_key

# 3. Ingest the feeds
cargo run -- ingest

# 4. Write a column (persisted in data/news_pulse.db)
cargo run -- editorial --edition "Morning Call"

# 5. Run the API + the magazine dashboard (http://127.0.0.1:8000/pulse)
cargo run -- serve

# 6. Release build
cargo build --release
./target/release/fin-ai-news-pulse serve --host 0.0.0.0 --port 8000
```

Settings are read from process environment variables only; `.env` files are not loaded
implicitly. Export variables in your shell or use a runner such as
`env $(grep -v '^#' .env | xargs) cargo run -- check`.

---

## Architecture

```text
fin-ai-news-pulse/
├── Cargo.toml
├── config/
│   └── sources.yaml            # 13 weighted feeds (BR ~62%, US ~23%, Global ~15%)
├── src/
│   ├── main.rs                 # CLI: check | ingest | editorial | serve
│   ├── config.rs               # env-driven settings, sources YAML
│   ├── domain/                 # the intelligence layer
│   │   ├── text.rs             # normalisation, stemming, similarity, truncation
│   │   ├── entities.rs         # ticker & macro entity universe
│   │   ├── sentiment.rs        # weighted bilingual lexicon
│   │   ├── themes.rs           # 10-driver taxonomy + classifier
│   │   ├── relevance.rs        # market-relevance gate
│   │   ├── clustering.rs       # cross-source story clustering
│   │   ├── scoring.rs          # pulse / impact scores
│   │   ├── analyzer.rs         # enrichment pipeline
│   │   └── time.rs             # São Paulo day buckets
│   ├── ingestion/              # RSS/Atom fetching, parsing, persistence
│   ├── market/                 # live quotes, caching, risk tone
│   ├── ai/                     # editorial planning, LLM access, renderers, style memory
│   ├── db/                     # SQLx pool, additive migrations, repositories
│   └── web/                    # Axum routes, DTOs, static dashboard serving
├── static/                     # the magazine front end (HTML/CSS/JS)
├── tests/                      # unit & integration tests
└── data/                       # local SQLite database & market cache (gitignored)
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

The dashboard is served at `/` and `/pulse`, with assets under `/pulse/static`.

---

## Configuration

Everything is env-driven; see `src/config.rs`.

| Variable | Default | Purpose |
| --- | --- | --- |
| `GEMINI_API_KEY` | — | Gemini access for LLM-written columns |
| `OPENAI_API_KEY` / `OPENAI_BASE_URL` | — | any OpenAI-compatible endpoint |
| `LLM_PROVIDER` | `none` | `gemini`, `openai`, `none` |
| `LLM_MODEL` | `gemini-2.5-flash` | model id |
| `MARKET_DATA_ENABLED` | `1` | set to `0` to run without live quotes |
| `MARKET_CACHE_TTL` | `900` | market board cache lifetime (seconds) |
| `AUTO_INGEST` | `1` | ingest on startup when the cache is stale |
| `MAX_ITEMS_PER_FEED` | `30` | per-feed item cap |
| `CLUSTER_SIMILARITY_THRESHOLD` | `0.22` | clustering sensitivity |
| `RECENCY_HALF_LIFE_HOURS` | `18` | pulse decay |
| `FIN_AI_ROOT_DIR` | crate root | repository root used for `config/`, `data/` and `static/` |
| `DB_PATH` / `SOURCES_CONFIG_PATH` | under root | explicit database and sources paths |

For a fully offline server:

```bash
AUTO_INGEST=0 MARKET_DATA_ENABLED=0 LLM_PROVIDER=none cargo run -- serve
```

Editorial generation has a deterministic fallback and needs no API key. `OPENAI_BASE_URL`
must be an absolute HTTP(S) URL with a host; relative values are rejected at startup.

---

## Development

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo run -- check
```

Tests use in-memory SQLite and never touch `data/news_pulse.db`. CI runs the same checks on
pushes and pull requests to `main` (`.github/workflows/rust.yml`).

---

## Notes on sources

The 3-day window and São Paulo bucketing are strict product requirements, so a feed that
publishes less often will contribute little in any given window — `MIT Technology Review`,
for example, is weekly. Feeds publish their own state: the dashboard and the CLI report
per-source health, and `InfoMoney`'s section feeds are currently empty while its root feed
is healthy.
