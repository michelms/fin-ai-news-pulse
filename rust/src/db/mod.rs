pub mod migrations;
pub mod pool;
pub mod repo;
mod timestamp;

pub use migrations::migrate;
pub use pool::{create_pool, init_pool};

use thiserror::Error;

#[derive(Debug, Error)]
pub enum DbError {
    #[error(transparent)]
    Sqlx(#[from] sqlx::Error),
    #[error("invalid UTC timestamp {value:?}; expected ISO-8601 with a timezone or naive UTC")]
    InvalidTimestamp { value: String },
    #[error("invalid value in {field}: {value:?}")]
    InvalidValue { field: &'static str, value: String },
    #[error("invalid JSON in {field}: {source}")]
    InvalidJson {
        field: &'static str,
        #[source]
        source: serde_json::Error,
    },
}
