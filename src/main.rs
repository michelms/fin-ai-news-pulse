use anyhow::{Context, Result};
use chrono::Utc;
use clap::{Parser, Subcommand};
use fin_ai_news_pulse::{
    ai::{
        editorial::{EditionType, generate_and_save_editorial},
        llm::LlmClient,
    },
    config::{Settings, SourcesConfig},
    db::{init_pool, repo},
    ingestion::refresh_feeds,
    market::market_board,
    web::{AppState, router},
};
use sqlx::SqlitePool;
use std::{fs, path::PathBuf, str::FromStr};
use tokio::net::TcpListener;

#[derive(Debug, Parser)]
#[command(name = "fin-ai-news-pulse", version, about)]
struct Cli {
    /// Validate a specific sources YAML file instead of the configured default.
    #[arg(long, value_name = "PATH", global = true)]
    sources: Option<PathBuf>,

    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Run the Axum API and the static editorial dashboard.
    Serve {
        /// Interface to bind.
        #[arg(long, default_value = "127.0.0.1")]
        host: String,
        /// TCP port to bind.
        #[arg(long, default_value_t = 8000)]
        port: u16,
    },
    /// Run one RSS ingestion, enrichment and SQLite persistence cycle.
    Ingest,
    /// Generate and persist a Morning Call or Closing Bell edition.
    Editorial {
        #[arg(long, default_value = "Morning Call", value_parser = ["Morning Call", "Closing Bell"])]
        edition: String,
    },
    /// Run native ingestion, enrichment and optional editorial generation, then
    /// POST the compact payload to a Cloudflare Worker.
    Sync {
        /// Cloudflare Worker base URL (for example from FIN_AI_WORKER_URL).
        #[arg(long, value_name = "WORKER_URL")]
        url: String,
        /// Editorial edition: morning-call, closing-bell, auto, or none.
        #[arg(long, default_value = "auto", value_parser = ["auto", "morning-call", "closing-bell", "none"])]
        edition: String,
        /// Environment variable holding the Worker SYNC_TOKEN bearer secret.
        #[arg(long, default_value = "SYNC_TOKEN")]
        token_env: String,
        /// Print payload counts without POSTing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Validate settings, source configuration and SQLite migrations without
    /// starting the server.
    Check,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::INFO)
        .init();

    let cli = Cli::parse();
    let settings = Settings::from_env().context("failed to load settings")?;
    let sources_path = cli
        .sources
        .clone()
        .unwrap_or_else(|| settings.sources_path.clone());
    let sources = SourcesConfig::load(&sources_path)
        .with_context(|| format!("failed to load {}", sources_path.display()))?;

    match cli.command.unwrap_or(Command::Check) {
        Command::Serve { host, port } => serve(settings, sources, &host, port).await,
        Command::Ingest => ingest(&settings, &sources).await,
        Command::Editorial { edition } => editorial(&settings, &edition).await,
        Command::Sync {
            url,
            edition,
            token_env,
            dry_run,
        } => sync_command(&settings, &sources, &url, &edition, &token_env, dry_run).await,
        Command::Check => check(&settings, &sources, &sources_path).await,
    }
}

async fn serve(settings: Settings, sources: SourcesConfig, host: &str, port: u16) -> Result<()> {
    let pool = open_pool(&settings).await?;
    let state = AppState::new(pool, settings, sources);

    match state.auto_ingest_if_stale().await {
        Ok(true) => tracing::info!("stale cache refreshed at startup"),
        Ok(false) => tracing::info!("startup ingestion skipped (cache is fresh)"),
        Err(error) => tracing::warn!(%error, "startup ingestion failed; API stays available"),
    }

    let address = format!("{host}:{port}");
    let listener = TcpListener::bind(&address)
        .await
        .with_context(|| format!("failed to bind {address}"))?;
    tracing::info!(%address, "Fin-AI News Pulse API listening");

    axum::serve(listener, router(state))
        .with_graceful_shutdown(shutdown_signal())
        .await
        .context("HTTP server failed")?;
    Ok(())
}

async fn ingest(settings: &Settings, sources: &SourcesConfig) -> Result<()> {
    let pool = open_pool(settings).await?;
    let outcome = refresh_feeds(&pool, sources, settings)
        .await
        .context("ingestion failed")?;
    let healthy = outcome.health.iter().filter(|feed| feed.ok).count();
    let total = outcome.health.len();
    let on_topic = outcome
        .articles
        .iter()
        .filter(|article| article.on_topic)
        .count();

    println!(
        "fetched {} · {} new · {} on-topic enriched · {}/{} feeds healthy",
        outcome.articles.len(),
        outcome.newly_inserted,
        on_topic,
        healthy,
        total
    );
    for feed in outcome.health.iter().filter(|feed| !feed.ok) {
        println!("  ✗ {} — {}", feed.source, feed.error);
    }
    Ok(())
}

async fn editorial(settings: &Settings, edition: &str) -> Result<()> {
    let edition = EditionType::from_str(edition)
        .map_err(anyhow::Error::msg)
        .context("invalid edition")?;
    let pool = open_pool(settings).await?;
    let now = Utc::now();

    let articles = repo::query_feed(
        &pool,
        &repo::FeedFilters {
            limit: 60,
            ..repo::FeedFilters::default()
        },
        now,
    )
    .await
    .context("failed to query the feed")?;
    let feedback = repo::list_editorial_feedback(&pool, 25)
        .await
        .context("failed to load feedback")?
        .into_iter()
        .rev()
        .map(|record| record.feedback_note)
        .collect::<Vec<_>>();
    let quotes = market_board(&pool, settings, false)
        .await
        .context("failed to resolve the market board")?
        .quotes;

    let client = LlmClient::new(settings);
    let generated =
        generate_and_save_editorial(&pool, &client, edition, &articles, &feedback, &quotes, now)
            .await
            .context("editorial generation failed")?;

    println!("{}", generated.post.headline);
    println!("provider: {}", generated.post.provider);
    println!("version: {}", generated.post.version.max(1));
    Ok(())
}

async fn sync_command(
    settings: &Settings,
    sources: &SourcesConfig,
    url: &str,
    edition: &str,
    token_env: &str,
    dry_run: bool,
) -> Result<()> {
    let edition =
        fin_ai_news_pulse::sync::SyncEdition::parse(edition).context("invalid --edition value")?;
    fin_ai_news_pulse::sync::run_sync(settings, sources, url, edition, token_env, dry_run).await
}

async fn check(
    settings: &Settings,
    sources: &SourcesConfig,
    sources_path: &std::path::Path,
) -> Result<()> {
    let pool = open_pool(settings).await?;
    let tables: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
    )
    .fetch_one(&pool)
    .await
    .context("failed to inspect the SQLite schema")?;

    println!(
        "settings ok: provider={} db={}",
        settings.llm_provider.as_str(),
        settings.db_path.display()
    );
    println!(
        "sources ok: {} feeds, {} regions ({})",
        sources.feeds.len(),
        sources.regions.len(),
        sources_path.display()
    );
    println!(
        "database ok: {tables} tables migrated at {}",
        settings.db_path.display()
    );
    Ok(())
}

async fn open_pool(settings: &Settings) -> Result<SqlitePool> {
    if let Some(parent) = settings.db_path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create {}", parent.display()))?;
    }
    let url = format!("sqlite://{}", settings.db_path.display());
    init_pool(&url)
        .await
        .with_context(|| format!("failed to initialize {}", settings.db_path.display()))
}

async fn shutdown_signal() {
    let ctrl_c = async {
        if let Err(error) = tokio::signal::ctrl_c().await {
            tracing::error!(%error, "failed to listen for Ctrl+C");
        }
    };

    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(error) => {
                tracing::error!(%error, "failed to listen for SIGTERM");
                std::future::pending::<()>().await;
            }
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = ctrl_c => {},
        () = terminate => {},
    }
    tracing::info!("shutdown signal received");
}
