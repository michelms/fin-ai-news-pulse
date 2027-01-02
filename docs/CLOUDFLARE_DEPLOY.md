# Deploying Fin-AI News Pulse on Cloudflare Workers

The workspace has three crates:

| Crate | Role | Target |
| --- | --- | --- |
| `crates/core` (`fin-ai-news-pulse-core`) | Pure config parsing, intelligence domain, RSS parsing, editorial engine, LLM client, market models/fetch, shared sync wire types and DTOs. | Native **and** `wasm32-unknown-unknown` |
| root (`fin-ai-news-pulse`) | CLI and Axum server backed by SQLx/SQLite, plus the `sync` command that runs native ingestion/enrichment/editorial generation and pushes a compact payload to the Worker. | Native only |
| `crates/worker` (`fin-ai-news-pulse-worker`) | Cloudflare Worker using `worker` + D1 + `ASSETS`; serves the complete API for `/pulse` and future Flutter Android clients. | `wasm32-unknown-unknown` |

## Runtime architecture

- **GitHub Actions** (`.github/workflows/sync-worker.yml`) owns the schedule
  (`0 9,20 * * *` UTC) and manual dispatch (`auto`, `morning-call`,
  `closing-bell`, `none`). It builds the native Rust CLI and runs:
  `fin-ai-news-pulse sync --url "$FIN_AI_WORKER_URL" --edition ... --token-env SYNC_TOKEN`.
- **Native CLI** performs RSS ingestion, enrichment, clustering, live market
  snapshot fetch and optional editorial generation locally, then POSTs the
  compact `SyncPayload` (shared types in `crates/core/src/sync.rs`) to
  `POST /internal/sync`.
- **Worker** verifies `Authorization: Bearer <SYNC_TOKEN>` with a constant-time
  comparison (401 when missing/invalid, 503 when the `SYNC_TOKEN` secret is
  unset) and applies articles, clusters, market snapshot, ingestion run metadata
  and editorial posts to D1 using batched statements. Generated editorial posts
  are archived/versioned the same way as the native server.
- **D1** replaces local file SQLite at the edge. The Worker also implements the
  remaining editorial routes (`PUT /editorial/edit`, `POST /editorial/feedback`,
  `GET/POST /editorial/rules`, `DELETE /editorial/rules/{id}`) and serves the
  dashboard and assets through the `ASSETS` binding. No Worker cron trigger is
  configured, so Workers Free HTTP read requests stay within the 10 ms CPU
  limit and ingestion has no 50-subrequest wasm cron cap.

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

## Worker bindings and configuration

`wrangler.toml` configures:

- `main = "build/worker/shim.mjs"` with `[build] command = "cd crates/worker && worker-build --release --out-dir ../../build"`.
- `workers_dev = true`, `preview_urls = false`.
- `[assets]` (`directory = "./static"`, `binding = "ASSETS"`, `run_worker_first = true`):
  `/` and `/pulse` serve `index.html`, `/pulse/static/*` serves the existing
  `app.js`/`styles.css` through the `ASSETS` binding.
- `[[d1_databases]]` with `binding = "DB"`, `database_name = "fin-ai-news-pulse"`,
  the configured `database_id`, and `migrations_dir = "migrations"` replacing
  local file SQLite on Cloudflare.
- `[vars]` only contains non-secret configuration (`LLM_PROVIDER`, `LLM_MODEL`).
  Secrets are never hardcoded: set `SYNC_TOKEN` and `GEMINI_API_KEY` with
  `wrangler secret put ...`.
- No `[triggers]` section: scheduled ingestion/editorial generation is owned by
  GitHub Actions instead of a Workers cron trigger.

Supported Worker endpoints: `GET /health`, `/news/feed`, `/news/clusters`,
`/news/themes`, `/news/briefing`, `/market/board`, `/editorial/latest`,
`/editorial/list`, `/editorial/versions/{id}`, `/editorial/rules`,
`/export/editorial.md`; `POST /editorial/generate`, `/editorial/feedback`,
`/editorial/rules`; `PUT /editorial/edit`; `DELETE /editorial/rules/{id}`;
`POST /internal/sync` (bearer-authenticated native sync endpoint);
`POST /news/refresh` returns `202` because ingestion is owned by the GitHub
Actions sync pipeline.

## Prerequisites

```bash
rustup target add wasm32-unknown-unknown
cargo install worker-build
npm install -g wrangler      # or use `npx wrangler` for every command below
wrangler login
```

## 1. Create or reuse the D1 database

`wrangler.toml` already carries the D1 `database_id`. To recreate a database
from scratch:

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

## 3. Set Worker secrets

```bash
wrangler secret put SYNC_TOKEN
wrangler secret put GEMINI_API_KEY
```

Paste each value when prompted (`GEMINI_API_KEY` is optional; when it is absent
the Worker logs a warning and uses the deterministic offline editorial
renderer). `SYNC_TOKEN` is required for `POST /internal/sync`; the same token
must be stored in GitHub Actions as `FIN_AI_SYNC_TOKEN`. Verify with:

```bash
wrangler secret list
```

No secrets are stored in `wrangler.toml` or source control.

## 4. Deploy the Worker

```bash
wrangler deploy
```

The `[build]` command compiles the Worker crate for
`wasm32-unknown-unknown` and writes `build/worker/shim.mjs`. Wrangler uploads
the Worker, static assets and D1/ASSETS bindings together.

Useful follow-ups (export the Worker base URL from your shell/secret manager):

```bash
wrangler tail
curl "$FIN_AI_WORKER_URL/health"
curl "$FIN_AI_WORKER_URL/pulse"
```

## 5. Configure GitHub Actions secrets

The scheduled workflow `.github/workflows/sync-worker.yml` needs repository
secrets (never commit their values):

```bash
gh secret set FIN_AI_WORKER_URL --body "https://<your-worker-host>"
gh secret set FIN_AI_SYNC_TOKEN --body "$SYNC_TOKEN"
gh secret set GEMINI_API_KEY --body "$GEMINI_API_KEY"   # optional
```

- `FIN_AI_WORKER_URL`: base URL of the deployed Worker.
- `FIN_AI_SYNC_TOKEN`: must equal the Worker `SYNC_TOKEN` secret.
- `GEMINI_API_KEY`: optional; when present the workflow sets
  `LLM_PROVIDER=gemini`, otherwise `none`.

The workflow runs on `schedule: ["0 9,20 * * *"]` UTC and
`workflow_dispatch` with an optional `edition` input
(`auto` / `morning-call` / `closing-bell` / `none`). At 09:00 UTC `auto`
generates Morning Call; at 20:00 UTC it generates Closing Bell. It builds the
native CLI with Cargo caching, runs native ingestion/enrichment/clustering/live
market fetch/editorial generation, and POSTs the result to `/internal/sync`,
keeping heavy work off the Worker CPU budget.

## 6. Run sync manually

Export `FIN_AI_WORKER_URL` and `SYNC_TOKEN` from your shell or secret manager
first. Dry-run prints payload counts without POSTing and does not require the
token:

```bash
cargo run --release -- sync \
  --url "$FIN_AI_WORKER_URL" \
  --edition auto \
  --token-env SYNC_TOKEN \
  --dry-run

cargo run --release -- sync \
  --url "$FIN_AI_WORKER_URL" \
  --edition auto \
  --token-env SYNC_TOKEN
```

HTTP errors (401/503/5xx) exit non-zero with the upstream status and body.

## 7. Local development

Add a local `.dev.vars` file (gitignored) containing `SYNC_TOKEN=<local-token>`
for `wrangler dev`, then:

```bash
wrangler d1 migrations apply fin-ai-news-pulse --local
wrangler dev
```

In another shell, sync a payload into the local Worker (use the same local
`SYNC_TOKEN`):

```bash
SYNC_TOKEN="$SYNC_TOKEN" cargo run --release -- sync \
  --url http://127.0.0.1:8787 \
  --edition none \
  --token-env SYNC_TOKEN
```

`POST /editorial/generate?edition_type=Morning%20Call&use_market=false` still
works on the Worker for on-demand generation from D1 data.

## Native Axum fallback (Docker + Render)

Because `tokio/full`, `sqlx/sqlite` and `axum` cannot build for
`wasm32-unknown-unknown`, the repository also includes a native fallback for
deployments that need local SQLite file storage instead of D1: the multi-stage
`Dockerfile` and `render.yaml` at the repository root.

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
