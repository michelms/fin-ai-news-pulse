use super::pipeline::{IngestionBatch, assemble_ingestion};
use crate::{
    config::{Settings, SourcesConfig},
    domain::models::Article,
};
use backon::{ExponentialBuilder, Retryable};
use chrono::{DateTime, Utc};
use reqwest::{StatusCode, header};
use std::{sync::Arc, time::Duration};
use thiserror::Error;
use tokio::sync::Semaphore;

pub const DEFAULT_MAX_CONCURRENT_FEEDS: usize = 6;

#[derive(Debug, Error)]
enum FetchError {
    #[error("HttpError: {0}")]
    Transport(#[from] reqwest::Error),
    #[error("HttpStatusError: {0}")]
    Status(StatusCode),
}

impl FetchError {
    fn is_transient(&self) -> bool {
        match self {
            Self::Transport(error) => {
                error.is_timeout() || error.is_connect() || error.is_request() || error.is_body()
            }
            Self::Status(status) => {
                *status == StatusCode::TOO_MANY_REQUESTS || status.is_server_error()
            }
        }
    }
}

/// Fetch every configured feed concurrently and return deduplicated raw articles.
pub async fn ingest_all_feeds(
    config: &SourcesConfig,
    settings: &Settings,
    now: DateTime<Utc>,
) -> Vec<Article> {
    ingest_all_feeds_detailed(config, settings, now)
        .await
        .articles
}

/// Fetch every configured feed with bounded concurrency and isolated retries.
/// HTTP, timeout, and parse failures never fail the whole batch.
pub async fn ingest_all_feeds_detailed(
    config: &SourcesConfig,
    settings: &Settings,
    now: DateTime<Utc>,
) -> IngestionBatch {
    ingest_with_concurrency(config, settings, now, DEFAULT_MAX_CONCURRENT_FEEDS).await
}

async fn ingest_with_concurrency(
    config: &SourcesConfig,
    settings: &Settings,
    now: DateTime<Utc>,
    max_concurrency: usize,
) -> IngestionBatch {
    let client = match reqwest::Client::builder()
        .user_agent(&settings.user_agent)
        .timeout(settings.request_timeout)
        .redirect(reqwest::redirect::Policy::limited(5))
        .build()
    {
        Ok(client) => client,
        Err(error) => {
            let outcomes = config
                .feeds
                .iter()
                .map(|_| Err(format!("HttpClientError: {error}")))
                .collect();
            return assemble_ingestion(config, settings, now, outcomes);
        }
    };
    let semaphore = Arc::new(Semaphore::new(max_concurrency.max(1)));
    let mut tasks = Vec::with_capacity(config.feeds.len());
    for source in &config.feeds {
        let client = client.clone();
        let semaphore = Arc::clone(&semaphore);
        let url = source.url.clone();
        let timeout = settings.request_timeout;
        tasks.push(tokio::spawn(async move {
            fetch_document(client, semaphore, url, timeout).await
        }));
    }

    let mut outcomes = Vec::with_capacity(tasks.len());
    for task in tasks {
        outcomes.push(match task.await {
            Ok(result) => result,
            Err(error) => Err(format!("FeedTaskError: {error}")),
        });
    }
    assemble_ingestion(config, settings, now, outcomes)
}

async fn fetch_document(
    client: reqwest::Client,
    semaphore: Arc<Semaphore>,
    url: String,
    timeout: Duration,
) -> Result<String, String> {
    let _permit = semaphore
        .acquire()
        .await
        .map_err(|error| format!("FeedConcurrencyError: {error}"))?;
    let operation = || fetch_once(&client, &url, timeout);
    operation
        .retry(
            ExponentialBuilder::default()
                .with_min_delay(Duration::from_millis(200))
                .with_max_delay(Duration::from_secs(3))
                .with_max_times(2)
                .with_jitter(),
        )
        .when(FetchError::is_transient)
        .await
        .map_err(|error| error.to_string().chars().take(200).collect())
}

async fn fetch_once(
    client: &reqwest::Client,
    url: &str,
    timeout: Duration,
) -> Result<String, FetchError> {
    let response = client
        .get(url)
        .timeout(timeout)
        .header(
            header::ACCEPT,
            "application/rss+xml, application/atom+xml, application/xml, text/xml;q=0.9, */*;q=0.1",
        )
        .send()
        .await?;
    let status = response.status();
    if !status.is_success() {
        return Err(FetchError::Status(status));
    }
    let bytes = response.bytes().await?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}
