# Deploying Fin-AI News Pulse on Cloudflare Workers

The workspace has three crates:

| Crate | Role | Target |
| --- | --- | --- |
| `crates/core` (`fin-ai-news-pulse-core`) | Pure config parsing, intelligence domain, RSS parsing, editorial engine, LLM client, market models/fetch. | Native **and** `wasm32-unknown-unknown` |
| root (`fin-ai-news-pulse`) | CLI and Axum server backed by SQLx/SQLite (`src/db`, `src/web`, `src/ingestion/fetcher.rs`). | Native only |
| `crates/worker` (`fin-ai-news-pulse-worker`) | Thin Cloudflare Worker using `worker` + D1 + `ASSETS` + cron triggers. | `wasm32-unknown-unknown` |

## wasm32-unknown-unknown dependency audit

Verified with `cargo check -p fin-ai-news-pulse-core --target wasm32-unknown-unknown`,
`cargo check -p fin-ai-news-pulse-worker --target wasm32-unknown-unknown` and
`worker-build --release`.

### `crates/core` — wasm32 compatible

| Dependency | Status | Notes |
| --- | --- | --- |
| `chrono` (with `serde`) | ✅ Compiles | Uses `wasm-bindgen` clock bindings on wasm. |
| `chrono-tz` | ✅ Compiles | Pure timezone data; `America/Sao_Paulo` works. |
| `serde`, `serde_json`, `serde_yaml` | ✅ Compile | JSON/YAML in-memory parsing has no OS dependency. |
| `sha2`, `unicode-normalization` | ✅ Compile | Pure Rust. |
| `thiserror`, `tracing`, `backon` | ✅ Compile | `backon` uses `gloo-timers` on wasm instead of Tokio. |
| `reqwest 0.12` (`default-features = false`, `rustls-tls`, `json`) | ✅ Compiles | On wasm it switches to the browser Fetch client; TLS/native socket code is `cfg`-gated out. Timeout/connect-inspection APIs are native-only and are `cfg`-guarded in the core. |
| `feed-rs 2` + `quick-xml` | ✅ Compiles with RNG feature | `feed-rs` pulls `uuid` with `v4`; on `wasm32-unknown-unknown` `uuid` needs an RNG source, so `crates/core/Cargo.toml` adds `uuid = { version = "1", features = ["js"] }`. Without it compilation stops in `uuid`. |

### Native-only crate — wasm32 blockers

These dependencies of the root Axum/CLI crate cannot build for
`wasm32-unknown-unknown`, which is why the Worker uses `crates/core` instead of
the root library:

| Dependency | Status | Why |
| --- | --- | --- |
| `tokio` with `features = ["full"]` | ❌ Blocks | Pulls `mio` with the `net` feature: `This wasm target is unsupported by mio (only the WASI and Emscripten wasm targets are supported)`. Tokio's `sync`/`time`/`macros` subsets do compile. |
| `sqlx` (`runtime-tokio`, `sqlite`, `chrono`, `derive`) | ❌ Blocks | `runtime-tokio` pulls `tokio/net` + `mio`; `sqlx-sqlite` uses `libsqlite3-sys`, a C SQLite build with no `wasm32-unknown-unknown` support (only `wasm32-wasi-vfs`). Replaced by the Worker's D1 `DB` binding. |
| `rusqlite` | ❌ Not used here, also native-only | Bundles C SQLite via `cc`; only has WASI VFS support, not `wasm32-unknown-unknown`. The project uses `sqlx-sqlite` natively and D1 at the edge. |
| `axum 0.8` (default) + `tower-http` (`fs`, `trace`, `cors`) | ❌ Native server | Serving requires a Tokio `TcpListener`/Tokio net; `tower-http` filesystem serving uses native filesystem IO. The Worker serves `static/` through the `ASSETS` binding instead. |
| `clap`, `anyhow`, `tracing-subscriber` | Native CLI | Not required at the edge. |

Because the full native Axum binary cannot target `wasm32-unknown-unknown`, this
repository also includes a native fallback: the multi-stage `Dockerfile` and
`render.yaml` at the repository root deploy the complete Axum + SQLite server on
Render (or any container host). The Worker is the thin edge runtime: it runs
ingestion/enrichment/editorial generation in the cron handler and serves the
static dashboard plus read APIs backed by D1.

## Worker bindings and triggers

`wrangler.toml` configures:

- `main = "build/worker/shim.mjs"` with `[build] command = "cd crates/worker && worker-build --release --out-dir ../../build"`.
- `[assets]` (`directory = "./static"`, `binding = "ASSETS"`, `run_worker_first = true`):
  `/` and `/pulse` serve `index.html`, `/pulse/static/*` serves the existing
  `app.js`/`styles.css` through the `ASSETS` binding.
- `[[d1_databases]]` with `binding = "DB"`, `database_name = "fin-ai-news-pulse"` and
  `migrations_dir = "migrations"` replacing local file SQLite on Cloudflare.
- `[triggers] crons = ["0 9,20 * * *"]`: 09:00 UTC (~06:00 America/Sao_Paulo)
  ingests feeds, refreshes the market snapshot and generates **Morning Call**;
  20:00 UTC (~17:00 America/Sao_Paulo) does the same and generates **Closing Bell**.
  Keeping ingestion/editorial CPU work in cron avoids the 10 ms HTTP CPU limit
  on read requests.
- `[vars]` only contains non-secret configuration. `GEMINI_API_KEY` is never
  committed; set it with `wrangler secret put GEMINI_API_KEY`. If the secret is
  absent, the scheduled job logs a warning and uses the deterministic offline
  editorial renderer.

Supported Worker endpoints: `GET /health`, `/news/feed`, `/news/clusters`,
`/news/themes`, `/news/briefing`, `/market/board`, `/editorial/latest`,
`/editorial/list`, `/editorial/versions/{id}`, `/export/editorial.md`;
`POST /editorial/generate`; `POST /news/refresh` returns `202` because ingestion
is owned by the cron trigger. Editorial feedback/style-rule mutations remain on
the native Axum server (Render fallback) for full API parity.

## Prerequisites

```bash
rustup target add wasm32-unknown-unknown
cargo install worker-build
npm install -g wrangler      # or use `npx wrangler` for every command below
wrangler login
```

## 1. Create the D1 database

```bash
wrangler d1 create fin-ai-news-pulse
```

Copy the `database_id` printed by the command into `wrangler.toml`:

```toml
[[d1_databases]]
binding = "DB"
database_name = "fin-ai-news-pulse"
database_id = "<paste-the-id-from-wrangler-d1-create>"
migrations_dir = "migrations"
```

## 2. Apply schema migrations

Apply the D1 migration (`migrations/0001_init.sql`, which mirrors
`src/db/migrations.rs`) to production and optionally to the local dev database:

```bash
wrangler d1 migrations apply fin-ai-news-pulse --remote
wrangler d1 migrations apply fin-ai-news-pulse --local
```

Optional verification:

```bash
wrangler d1 execute fin-ai-news-pulse --remote \
  --command "SELECT name FROM sqlite_master WHERE type='table' ORDER BY name"
```

## 3. Set secrets

```bash
wrangler secret put GEMINI_API_KEY
```

Paste the API key when prompted. Verify with:

```bash
wrangler secret list
```

No secrets are stored in `wrangler.toml` or source control. `LLM_PROVIDER = "gemini"`
is already set in `[vars]`; if you want offline-only generation, change it to
`none` or leave `GEMINI_API_KEY` unset (the Worker falls back to the deterministic
renderer). OpenAI-compatible providers can be configured with
`wrangler secret put OPENAI_API_KEY` plus `LLM_PROVIDER = "openai"` and
`OPENAI_BASE_URL` as non-secret vars.

## 4. Deploy

```bash
wrangler deploy
```

The `[build]` command compiles the Worker crate for
`wasm32-unknown-unknown` and writes `build/worker/shim.mjs` (verified locally with
`worker-build --release`). Wrangler uploads the Worker, static assets and the
cron trigger together.

Useful follow-ups:

```bash
wrangler tail
curl https://fin-ai-news-pulse.<your-subdomain>.workers.dev/health
curl https://fin-ai-news-pulse.<your-subdomain>.workers.dev/pulse
```

## 5. Local development

```bash
wrangler d1 migrations apply fin-ai-news-pulse --local
wrangler dev
```

To exercise the cron handler locally while `wrangler dev` is running (Wrangler 4):

```bash
curl "http://127.0.0.1:8787/cdn-cgi/local/scheduled"
```

This runs the same ingestion, market snapshot refresh and Morning Call /
Closing Bell generation path as the deployed cron trigger.

To run a full manual cycle once without waiting for cron, call the generation
endpoint after seeding via `wrangler dev`:

```bash
curl -X POST "http://localhost:8787/editorial/generate?edition_type=Morning%20Call&use_market=false"
```

## Native Axum fallback (Docker + Render)

Because `tokio/full`, `sqlx/sqlite` and `axum` cannot build for
`wasm32-unknown-unknown`, use the included `Dockerfile` when you need the full
native API (SQLite file DB, editorial edit/feedback/rules endpoints, live market
refresh in the HTTP server).

### Docker

```bash
docker build -t fin-ai-news-pulse .
docker run --rm -p 8000:8000 \
  -v fin-ai-news-data:/data \
  -e LLM_PROVIDER=none \
  fin-ai-news-pulse
# Dashboard: http://127.0.0.1:8000/pulse
# Health:    http://127.0.0.1:8000/health
```

To enable Gemini in the container, pass `-e LLM_PROVIDER=gemini -e GEMINI_API_KEY=...`
(prefer your platform's secret manager over shell history). The image defaults to
`AUTO_INGEST=0 MARKET_DATA_ENABLED=0 LLM_PROVIDER=none` so it starts deterministically
offline; override those env vars for live ingestion and quotes.

### Render

Commit `render.yaml`, push to GitHub, then in Render choose **New → Blueprint**
and select this repository. The blueprint builds the root `Dockerfile`, mounts a
1 GB persistent disk at `/data` for `news_pulse.db`, health-checks `/health`, and
leaves `GEMINI_API_KEY` as a dashboard-managed secret (`sync: false`). Set it in
the Render dashboard and change `LLM_PROVIDER` to `gemini` if you want LLM-written
columns. The persistent disk requires a paid Render instance type; on an
ephemeral free instance SQLite state is lost on redeploy/sleep.
