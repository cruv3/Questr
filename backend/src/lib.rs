//! Questr backend: REST API, web UI hosting and (later) the agent runner.

pub mod auth;
pub mod config;
pub mod db;
pub mod error;
pub mod settings;
pub mod system;

use std::sync::Arc;

use axum::Router;
use axum::middleware;
use axum::routing::{get, post};
use sqlx::SqlitePool;
use tower_http::services::{ServeDir, ServeFile};
use tower_http::trace::TraceLayer;

use crate::config::Config;
use crate::error::ApiError;

#[derive(Clone)]
pub struct AppState {
    pub db: SqlitePool,
    pub config: Arc<Config>,
    pub auth: Arc<auth::AuthState>,
}

impl AppState {
    pub async fn new(db: SqlitePool, config: Config) -> anyhow::Result<Self> {
        let auth = auth::AuthState::load(&db).await?;
        Ok(Self {
            db,
            config: Arc::new(config),
            auth: Arc::new(auth),
        })
    }
}

/// The whole HTTP app: `/api/*` plus the built web app for everything else.
pub fn router(state: AppState) -> Router {
    let public = Router::new()
        .route("/health", get(system::health))
        .route("/auth/state", get(auth::state))
        .route("/auth/setup", post(auth::setup))
        .route("/auth/login", post(auth::login))
        .route("/auth/logout", post(auth::logout));

    let protected = Router::new()
        .route("/status", get(system::status))
        .route("/settings", get(settings::get).put(settings::put))
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            auth::require_session,
        ));

    let api = public
        .merge(protected)
        .fallback(|| async { ApiError::not_found("No such API route.") });

    let web_dir = &state.config.web_dir;
    let web = ServeDir::new(web_dir).fallback(ServeFile::new(web_dir.join("index.html")));

    Router::new()
        .nest("/api", api)
        .fallback_service(web)
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}
