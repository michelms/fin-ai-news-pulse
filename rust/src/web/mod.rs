//! Axum HTTP surface and static dashboard serving.
//!
//! Route paths, query parameters and JSON field names mirror the Python
//! FastAPI application so the existing `src/web/static/` client keeps working
//! unchanged.

pub mod dto;
mod handlers;
pub mod state;

pub use state::AppState;

use crate::error::AppError;
use axum::{
    Router,
    routing::{delete, get, post, put},
};
use std::path::PathBuf;
use tower_http::{
    cors::CorsLayer,
    services::{ServeDir, ServeFile},
    trace::TraceLayer,
};

/// Resolve the shared, unmodified frontend directory from the repository root.
#[must_use]
pub fn static_dir(root_dir: &std::path::Path) -> PathBuf {
    root_dir.join("src").join("web").join("static")
}

/// Build the complete API + static router.
///
/// `/` serves the dashboard HTML directly, and `/pulse` keeps the Python
/// dashboard path. Static assets are mounted at `/pulse/static`, exactly as in
/// the FastAPI application.
pub fn router(state: AppState) -> Router {
    let assets = static_dir(&state.settings.root_dir);
    let index = assets.join("index.html");

    Router::new()
        .route_service("/", ServeFile::new(index.clone()))
        .route_service("/pulse", ServeFile::new(index))
        .nest_service("/pulse/static", ServeDir::new(assets))
        .route("/health", get(handlers::health))
        .route("/news/refresh", post(handlers::refresh))
        .route("/news/feed", get(handlers::feed))
        .route("/news/clusters", get(handlers::clusters))
        .route("/news/themes", get(handlers::themes))
        .route("/news/briefing", get(handlers::briefing))
        .route("/market/board", get(handlers::market))
        .route("/editorial/generate", post(handlers::generate_editorial))
        .route("/editorial/latest", get(handlers::latest_editorial))
        .route("/editorial/list", get(handlers::list_editorial))
        .route(
            "/editorial/versions/{post_id}",
            get(handlers::editorial_versions),
        )
        .route("/editorial/edit", put(handlers::edit_editorial))
        .route("/editorial/feedback", post(handlers::submit_feedback))
        .route(
            "/editorial/rules",
            get(handlers::list_rules).post(handlers::create_rule),
        )
        .route("/editorial/rules/{rule_id}", delete(handlers::delete_rule))
        .route("/export/editorial.md", get(handlers::export_editorial))
        .fallback(not_found)
        .layer(TraceLayer::new_for_http())
        .layer(CorsLayer::permissive())
        .with_state(state)
}

async fn not_found() -> AppError {
    AppError::NotFound("Not Found.".to_owned())
}
