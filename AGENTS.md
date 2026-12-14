# AGENTS.md

## Commands

- Requires a stable Rust toolchain (edition 2024). Run every command from the repository root.
- Verify changes with `cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test`.
- Focus a test with `cargo test --test api_m5 -q`, or one case with `cargo test --test api_m5 static_dashboard_and_assets_are_served -q`.
- There is no JavaScript build/test toolchain. `tests/api_m5.rs` regression-checks the static client, so run `cargo test` after frontend changes.
- `cargo run -- check` validates settings, `config/sources.yaml` and SQLite migrations without touching the network.

## Entry points and data flow

- `cargo run -- check|ingest|editorial|serve` is the CLI (`src/main.rs`); `serve` starts Axum, the static UI at `/pulse` and the REST API.
- Paths resolve from the crate root (`CARGO_MANIFEST_DIR`): `config/sources.yaml`, `data/news_pulse.db`, `data/cache/` and `static/`. Override the root with `FIN_AI_ROOT_DIR`, or individual paths with `DB_PATH` / `SOURCES_CONFIG_PATH`.
- Ingestion flows from `config/sources.yaml` through `src/ingestion/` into `src/domain/analyzer.rs`, then `src/db/repo.rs`. Enrich articles as a batch: clustering and cross-source corroboration affect pulse/impact scores.
- The feed window is three calendar days in `America/Sao_Paulo` (`Today`, `Yesterday`, `2 Days Ago`), not rolling 72 hours. Reuse `src/domain/time.rs`; persist timestamps through `src/db/timestamp.rs` so SQLite cannot shift them across day boundaries.

## State and schema

- `src/db/pool.rs` initializes SQLx against `data/news_pulse.db`; market quotes cache under `data/cache/`. All of `data/` is local state; the databases and cache are gitignored.
- There is no ORM migration framework. When adding a column to an existing table, update both the base schema and the additive DDL in `src/db/migrations.rs`; `init_pool` runs schema creation and migration together.
- API tests use `sqlite::memory:` and build `AppState` directly; follow that pattern instead of letting endpoint tests write through the on-disk database.

## Environment and offline behavior

- Settings come from process environment variables; no `.env` file is loaded implicitly. Export variables in your shell or wrap the command with an env loader.
- Set `LLM_PROVIDER=none` for deterministic offline runs. Provider selection is explicit; omitting it defaults to `none` rather than probing credentials.
- For a fully offline server: `AUTO_INGEST=0 MARKET_DATA_ENABLED=0 LLM_PROVIDER=none cargo run -- serve`.
- Editorial generation has a deterministic fallback and needs no API key. `OPENAI_BASE_URL` must be an absolute HTTP(S) URL with a host; relative values are rejected at startup.
