# AGENTS.md

## Commands

- Requires Python 3.14 and `uv`; install with `uv sync`. Run from the repository root: ingestion defaults to the relative path `config/sources.yaml`.
- Verify Python changes with `uv run ruff check . && uv run pytest -q`.
- Focus tests with `uv run pytest tests/test_intelligence.py -q`, or one test with `uv run pytest tests/test_intelligence.py::test_sentiment_detects_direction -q`.
- There is no JavaScript build/test toolchain. The pytest suite also regression-checks `src/web/static/app.js`, so run it after frontend changes.

## Entry points and data flow

- `src` is the actual Python package (`from src...`), not a conventional src-layout container. Keep those imports and the console entry point `src.fin_ai_news_pulse:main` intact.
- `uv run fin-ai-news-pulse serve --reload` starts FastAPI, the static UI at `/pulse`, and docs at `/docs`. `uv run streamlit run src/web/dashboard.py` starts the separate Streamlit editorial studio; both share the same persistence and intelligence layers.
- Populate the local feed with `uv run fin-ai-news-pulse refresh`; inspect it with `uv run fin-ai-news-pulse feed --limit 20 --themes`. Refresh and market-board operations use external network services.
- Ingestion flows from `config/sources.yaml` through `src/ingestion/rss_fetcher.py`, then `src/ai/analyzer.py::enrich_articles`, then `src/api/database.py`. Enrich articles as a batch: clustering and cross-source corroboration affect pulse/impact scores.
- The feed window is three calendar days in `America/Sao_Paulo` (`Today`, `Yesterday`, `2 Days Ago`), not rolling 72 hours. Reuse `resolve_day_bucket`; persist timestamps through `UTCDateTime` so SQLite cannot shift them across day boundaries.

## State and schema

- Importing `src.api.database` initializes `SessionLocal` against `data/news_pulse.db`; market quotes cache under `data/cache/`. All of `data/` is gitignored local state.
- There is no Alembic. When adding a column to an existing table, update both the SQLAlchemy model and the additive DDL in `src/api/database.py::_migrate`; `get_engine()` runs schema creation and migration together.
- API tests use in-memory SQLite with `StaticPool` and override `get_db`; follow that pattern instead of letting endpoint tests write through global `SessionLocal`.

## Environment and offline behavior

- Settings come from process environment variables. Despite the README example, neither the app nor `uv run` auto-loads `.env`; export variables or use `uv run --env-file .env fin-ai-news-pulse ...` (the option goes before the command).
- `SETTINGS` and the database binding are created at import time. Set environment overrides before importing app modules in tests; call `src.ai.llm.reset_client()` after changing LLM settings in a running process.
- `tests/conftest.py` only defaults startup ingestion and market data off. If provider credentials are set, use `LLM_PROVIDER=none uv run pytest -q` for deterministic offline tests.
- For a fully offline server: `AUTO_INGEST=0 MARKET_DATA_ENABLED=0 LLM_PROVIDER=none uv run fin-ai-news-pulse serve`.
- Editorial generation has a deterministic fallback and needs no API key. `OPENAI_BASE_URL` must be an absolute HTTP(S) URL for the OpenAI-compatible provider; relative values deliberately disable it rather than calling the FastAPI server itself.
