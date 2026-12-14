use crate::{
    ai::llm::LlmClient,
    config::{Settings, SourcesConfig},
    db::{DbError, repo},
    error::AppError,
    ingestion::{IngestionOutcome, refresh_feeds},
};
use chrono::{Duration, Utc};
use sqlx::SqlitePool;
use std::sync::Arc;
use tokio::sync::Mutex;

/// Shared handlers state.
///
/// The ingestion lock serialises every network ingestion triggered through the
/// API (manual refresh, startup staleness check). A second caller waits for the
/// run in progress instead of starting an overlapping one.
#[derive(Clone)]
pub struct AppState {
    pub pool: SqlitePool,
    pub settings: Arc<Settings>,
    pub sources: Arc<SourcesConfig>,
    pub llm: LlmClient,
    pub ingestion_lock: Arc<Mutex<()>>,
}

impl AppState {
    #[must_use]
    pub fn new(pool: SqlitePool, settings: Settings, sources: SourcesConfig) -> Self {
        let llm = LlmClient::new(&settings);
        Self {
            pool,
            settings: Arc::new(settings),
            sources: Arc::new(sources),
            llm,
            ingestion_lock: Arc::new(Mutex::new(())),
        }
    }

    /// Run one full fetch/enrich/persist cycle while holding the single-flight
    /// guard, so concurrent triggers run one after the other.
    pub async fn refresh(&self) -> Result<IngestionOutcome, AppError> {
        let _guard = self.ingestion_lock.lock().await;
        refresh_feeds(&self.pool, &self.sources, &self.settings)
            .await
            .map_err(AppError::from)
    }

    /// `true` when the cache is empty or the last completed run is stale.
    pub async fn should_refresh(&self) -> Result<bool, DbError> {
        let filters = repo::FeedFilters {
            limit: 1,
            window_days: 0,
            ..repo::FeedFilters::default()
        };
        let cached = repo::query_feed(&self.pool, &filters, Utc::now()).await?;
        if cached.is_empty() {
            return Ok(true);
        }
        let Some(last) = repo::latest_ingestion_at(&self.pool).await? else {
            return Ok(true);
        };
        let stale_after = Duration::minutes(
            i64::try_from(self.settings.auto_ingest_stale_minutes).unwrap_or(i64::MAX),
        );
        Ok(Utc::now().signed_duration_since(last) > stale_after)
    }

    /// Startup refresh. Returns `true` when a cycle actually ran.
    ///
    /// Feed failures never make the API unusable: they are already represented
    /// as per-source health entries by the ingestion pipeline.
    pub async fn auto_ingest_if_stale(&self) -> Result<bool, AppError> {
        if !self.settings.auto_ingest || !self.should_refresh().await? {
            return Ok(false);
        }
        self.refresh().await?;
        Ok(true)
    }
}
