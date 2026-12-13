use anyhow::{Context, Result};
use clap::Parser;
use fin_ai_news_pulse::config::{Settings, SourcesConfig};
use std::path::PathBuf;

#[derive(Debug, Parser)]
#[command(name = "fin-ai-news-pulse", version, about)]
struct Cli {
    /// Validate a specific sources YAML file instead of the configured default.
    #[arg(long, value_name = "PATH")]
    sources: Option<PathBuf>,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::INFO)
        .init();

    let cli = Cli::parse();
    let settings = Settings::from_env().context("failed to load settings")?;
    let sources_path = cli.sources.unwrap_or(settings.sources_path);
    let sources = SourcesConfig::load(&sources_path)
        .with_context(|| format!("failed to load {}", sources_path.display()))?;

    tracing::info!(
        path = %sources_path.display(),
        feeds = sources.feeds.len(),
        regions = sources.regions.len(),
        "source configuration loaded"
    );
    Ok(())
}
