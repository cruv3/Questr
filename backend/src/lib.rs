//! Questr backend: REST API, web UI hosting and (later) the agent runner.

pub mod agent;
pub mod apply;
pub mod assessment;
pub mod assistant;
pub mod automation;
pub mod browser;
pub mod codex;
pub mod codex_login;
pub mod config;
pub mod db;
pub mod documents;
pub mod error;
pub mod events;
pub mod extras;
pub mod format;
pub mod ideas;
pub mod jobs;
pub mod logs;
pub mod mail;
pub mod mcp;
pub mod pipeline;
pub mod profile;
pub mod review;
mod secrets;
pub mod settings;
mod site_logins;
pub mod setup;
pub mod signature;
pub mod sources;
pub mod system;

use std::sync::Arc;

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::routing::{get, post};
use sqlx::SqlitePool;
use tower_http::services::{ServeDir, ServeFile};
use tower_http::trace::TraceLayer;

use crate::apply::Requests;
use crate::assistant::Assistant;
use crate::browser::Browser;
use crate::codex::{Codex, CodexConfig};
use crate::config::Config;
use crate::error::ApiError;
use crate::events::Events;
use crate::pipeline::Pipeline;
use crate::sources::scanner::Scanner;

#[derive(Clone)]
pub struct AppState {
    pub db: SqlitePool,
    pub config: Arc<Config>,
    pub events: Events,
    pub pipeline: Arc<Pipeline>,
    pub assistant: Arc<Assistant>,
    pub scanner: Arc<Scanner>,
    pub browser: Arc<Browser>,
    pub requests: Arc<Requests>,
    pub codex_login: Arc<codex_login::CodexLogin>,
}

impl AppState {
    /// The pipeline is created but not started; see [`AppState::start`].
    pub async fn new(db: SqlitePool, config: Config) -> anyhow::Result<Self> {
        // Without the key, saved credentials are unavailable.
        if let Err(err) = secrets::init_secret(&config.data_dir) {
            tracing::warn!("no secret key: {err:#}");
        }
        let config = Arc::new(config);
        let events = Events::default();
        // One Codex app-server for the pipeline and the Assistant.
        let codex = Arc::new(Codex::new(
            CodexConfig {
                bin: config.codex_bin.clone(),
                home: config.codex_home(),
            },
            db.clone(),
            events.clone(),
        ));
        let browser = Browser::new(&config);
        let requests = Arc::new(Requests::default());
        let pipeline = Pipeline::new(
            db.clone(),
            config.clone(),
            events.clone(),
            codex.clone(),
            browser.clone(),
            requests.clone(),
        );
        let assistant = Assistant::new(db.clone(), config.clone(), events.clone(), codex.clone());
        let scanner = Scanner::new(
            db.clone(),
            config.clone(),
            events.clone(),
            codex.clone(),
            browser.clone(),
        );
        let codex_login = codex_login::CodexLogin::new(codex, config.clone());
        Ok(Self {
            db,
            config,
            events,
            pipeline,
            assistant,
            scanner,
            browser,
            requests,
            codex_login,
        })
    }

    /// Starts background work: the pipeline and the job search.
    pub async fn start(&self) -> anyhow::Result<()> {
        Requests::expire_all(&self.db).await?;
        self.browser.start_idle_watch();
        self.pipeline.start().await?;
        self.scanner.start().await
    }
}

/// The whole HTTP app: `/api/*` plus the built web app for everything else.
pub fn router(state: AppState) -> Router {
    let api = Router::new()
        .route("/health", get(system::health))
        .route("/status", get(system::status))
        .route("/logs", get(logs::list).delete(logs::clear))
        .route("/logs/download", get(logs::download))
        .route("/logs/client", post(logs::report))
        .route(
            "/codex/login",
            get(codex_login::get)
                .post(codex_login::start)
                .delete(codex_login::cancel),
        )
        .route("/codex/api-key", post(codex_login::api_key))
        .route("/codex/usage", get(codex_login::usage))
        .route("/settings", get(settings::get).put(settings::put))
        .route("/profile", get(profile::get).put(profile::put))
        .route("/profile/cvs", get(profile::cvs))
        .route("/profile/cvs/{id}/pdf", get(profile::cv_pdf))
        .route(
            "/profile/extras",
            get(extras::list)
                .post(extras::upload)
                .layer(DefaultBodyLimit::max(extras::UPLOAD_MAX_BYTES + 64 * 1024)),
        )
        .route("/profile/extras/{id}", axum::routing::delete(extras::delete))
        .route("/profile/extras/{id}/pdf", get(extras::pdf))
        .route(
            "/profile/extras/{id}/small",
            axum::routing::post(extras::make_small).delete(extras::discard_small),
        )
        .route(
            "/profile/extras/{id}/small/approve",
            axum::routing::post(extras::approve_small),
        )
        .route("/profile/extras/{id}/small.pdf", get(extras::small_pdf))
        .route(
            "/profile/signature",
            get(signature::get)
                .put(signature::put)
                .delete(signature::delete)
                .layer(DefaultBodyLimit::max(signature::MAX_BYTES + 64 * 1024)),
        )
        .route("/profile/signature/png", get(signature::png))
        .route("/events", get(events::stream))
        .route("/activity", get(jobs::activity))
        .route("/activity/stop", post(jobs::stop_all))
        .route("/activity/resume", post(jobs::resume))
        .route("/activity/run-now", post(automation::run_now))
        .route("/jobs/score", post(automation::score_all))
        .route("/jobs/archive-below", post(automation::archive_below))
        .route("/jobs/apply-matches", post(automation::apply_matches))
        .route("/jobs", get(jobs::list).post(jobs::add))
        .route("/jobs/{id}", get(jobs::get).delete(jobs::delete))
        .route("/jobs/{id}/runs", post(jobs::rerun))
        .route("/jobs/{id}/mark", post(jobs::mark))
        .route("/jobs/{id}/prepare", post(jobs::prepare))
        .route("/jobs/{id}/apply", post(apply::start))
        .route("/approvals", get(automation::list))
        .route("/jobs/{id}/decline", post(automation::decline))
        .route("/requests", get(apply::list_requests))
        .route("/requests/{id}/answer", post(apply::answer))
        .route("/answers", get(apply::list_answers))
        .route(
            "/answers/{id}",
            axum::routing::put(apply::update_answer).delete(apply::delete_answer),
        )
        .route("/site-logins", get(site_logins::list).put(site_logins::save))
        .route(
            "/site-logins/{id}",
            axum::routing::patch(site_logins::toggle).delete(site_logins::forget),
        )
        .route("/site-logins/sign-in", post(site_logins::manual))
        .route("/browser", get(browser::get))
        .route("/browser/tabs", post(browser::open))
        .route("/browser/live", get(browser::live::upgrade))
        .route("/runs/failed", get(jobs::failed))
        .route("/runs/retry-limited", post(jobs::retry_limited))
        .route("/runs/{id}", get(jobs::get_run))
        .route("/runs/{id}/hide", post(jobs::hide_run))
        .route("/runs/{id}/stop", post(jobs::stop_run))
        .route("/runs/{id}/retry", post(jobs::retry_run))
        .route("/steps/{id}/log", get(jobs::step_log))
        .route("/steps/{id}/steer", post(jobs::steer))
        .route("/documents/{id}/pdf", get(jobs::document_pdf))
        .route("/documents/{id}/pages/{page}", get(jobs::document_page))
        .route("/sources", get(sources::get).post(sources::add))
        .route("/sources/plan", axum::routing::put(sources::put_plan))
        .route("/sources/scan", post(sources::scan_now))
        .route(
            "/sources/{id}",
            axum::routing::patch(sources::update).delete(sources::delete),
        )
        .route("/sources/{id}/learn", post(sources::learn))
        .route("/sources/discover", post(sources::discover::start))
        .route("/sources/suggestions/{id}/add", post(sources::discover::add))
        .route(
            "/sources/suggestions/{id}/dismiss",
            post(sources::discover::dismiss),
        )
        .route("/tasks/{id}/log", get(sources::task_log))
        .route("/tasks/{id}/stop", post(sources::stop_task))
        .route("/tasks/{id}/steer", post(sources::steer_task))
        .route("/assistant", get(assistant::get))
        .route(
            "/assistant/chats",
            get(assistant::list_chats).post(assistant::new_chat),
        )
        .route(
            "/assistant/chats/{id}",
            get(assistant::get_chat).delete(assistant::delete_chat),
        )
        .route(
            "/assistant/chats/{id}/messages",
            post(assistant::send).layer(DefaultBodyLimit::max(assistant::UPLOAD_MAX_BYTES)),
        )
        .route("/assistant/chats/{id}/stop", post(assistant::stop))
        .route("/assistant/changes/{id}/undo", post(assistant::undo))
        .route("/mail", get(mail::get).patch(mail::patch))
        .route("/mail/check", post(mail::check))
        .route("/mail/discover", post(mail::discover))
        .route(
            "/mail/account",
            axum::routing::put(mail::connect).delete(mail::disconnect),
        )
        .route("/mail/{id}/message", get(mail::message))
        .route("/mail/open", get(mail::list_open))
        .route("/mail/{id}/done", post(mail::done))
        .route(
            "/mail/{id}/reply",
            post(mail::reply::start).delete(mail::reply::discard),
        )
        .route("/mail/{id}/reply/send", post(mail::reply::send))
        .route("/ideas", get(ideas::get))
        .route("/ideas/review", post(ideas::review))
        .route("/ideas/{id}/apply", post(ideas::apply))
        .route("/ideas/{id}/undo", post(ideas::undo))
        .route("/ideas/{id}/dismiss", post(ideas::dismiss))
        .route("/ideas/{id}/discuss", post(ideas::discuss))
        .route("/setup", get(setup::get).patch(setup::patch))
        .route("/setup/ratings", post(setup::rate))
        .route("/setup/ratings/{job_id}", axum::routing::delete(setup::unrate))
        .route("/setup/rules", axum::routing::put(setup::put_rules))
        .route("/setup/learn", post(setup::learn))
        .route("/setup/search", post(setup::build_search))
        .route("/setup/feedback", post(setup::feedback))
        .fallback(|| async { ApiError::not_found("No such API route.") });

    let web_dir = &state.config.web_dir;
    let web = ServeDir::new(web_dir).fallback(ServeFile::new(web_dir.join("index.html")));

    Router::new()
        .nest("/api", api)
        // The agent's MCP server. Same port, but only Codex calls it.
        .route("/mcp/{token}", post(mcp::post).get(mcp::get))
        .fallback_service(web)
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}
