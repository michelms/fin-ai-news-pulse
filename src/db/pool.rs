use super::{DbError, migrate};
use sqlx::{
    SqlitePool,
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions},
};
use std::{str::FromStr, time::Duration};

/// Create a SQLite pool with the same process-safety defaults for file and
/// in-memory databases. In-memory pools are pinned to one connection so every
/// query sees the same database.
pub async fn create_pool(database_url: &str) -> Result<SqlitePool, sqlx::Error> {
    let in_memory = matches!(database_url, "sqlite::memory:" | "sqlite://:memory:");
    let options = SqliteConnectOptions::from_str(database_url)?
        .create_if_missing(true)
        .busy_timeout(Duration::from_millis(5000))
        .foreign_keys(true)
        .journal_mode(if in_memory {
            SqliteJournalMode::Memory
        } else {
            SqliteJournalMode::Wal
        });

    let pool_options = SqlitePoolOptions::new();
    if in_memory {
        pool_options
            .min_connections(1)
            .max_connections(1)
            .idle_timeout(None)
            .max_lifetime(None)
            .connect_with(options)
            .await
    } else {
        pool_options.connect_with(options).await
    }
}

/// Connect and synchronously apply all additive compatibility migrations.
pub async fn init_pool(database_url: &str) -> Result<SqlitePool, DbError> {
    let pool = create_pool(database_url).await?;
    migrate(&pool).await?;
    Ok(pool)
}
