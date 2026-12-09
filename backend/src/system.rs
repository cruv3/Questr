//! Health and system status: memory, Codex login, browser.

use axum::Json;
use axum::extract::State;
use serde::Serialize;
use ts_rs::TS;

use crate::AppState;
use crate::error::ApiResult;

#[derive(Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Health {
    pub ok: bool,
    pub version: String,
}

#[derive(Serialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum BrowserState {
    Off,
    Idle,
    Busy,
}

#[derive(Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SystemStatus {
    pub version: String,
    pub codex_logged_in: bool,
    pub browser: BrowserState,
    pub open_tabs: u32,
    #[ts(type = "number | null")]
    pub memory_used_bytes: Option<u64>,
    #[ts(type = "number")]
    pub memory_limit_bytes: u64,
    /// When the newest warning or error was logged (ms since the epoch).
    pub last_problem_at: Option<i64>,
    /// "Stop everything" was pressed: nothing starts until resumed.
    pub paused: bool,
    /// Job runs and agent tasks queued or running.
    pub working: u32,
    /// When the next search of a source is due (seconds since the epoch).
    pub next_search_at: Option<i64>,
}

pub async fn health() -> Json<Health> {
    Json(Health {
        ok: true,
        version: env!("CARGO_PKG_VERSION").to_string(),
    })
}

pub async fn status(State(app): State<AppState>) -> ApiResult<Json<SystemStatus>> {
    // Codex writes auth.json on login. A real check (`codex login status`)
    // comes with the agent runner.
    let codex_logged_in = tokio::fs::try_exists(app.config.codex_home().join("auth.json"))
        .await
        .unwrap_or(false);
    Ok(Json(SystemStatus {
        version: env!("CARGO_PKG_VERSION").to_string(),
        codex_logged_in,
        browser: app.browser.state(),
        open_tabs: app.browser.tabs().len() as u32,
        memory_used_bytes: memory_used_bytes().await,
        memory_limit_bytes: memory_limit_bytes().await,
        last_problem_at: crate::logs::last_problem_at(),
        paused: crate::settings::paused(&app.db).await?,
        working: sqlx::query_scalar(
            "SELECT (SELECT COUNT(*) FROM runs WHERE status IN ('queued', 'running'))
                  + (SELECT COUNT(*) FROM tasks WHERE status IN ('queued', 'running'))",
        )
        .fetch_one(&app.db)
        .await?,
        next_search_at: sqlx::query_scalar("SELECT MIN(next_scan_at) FROM sources WHERE enabled = 1")
            .fetch_one(&app.db)
            .await?,
    }))
}

/// Memory available to us: the container's cgroup limit if there is one,
/// never more than the machine's total memory.
pub async fn memory_limit_bytes() -> u64 {
    let total = mem_total().await.unwrap_or(u64::MAX);
    let cgroup = read_u64("/sys/fs/cgroup/memory.max") // cgroup v2; "max" = no limit
        .await
        .or(read_u64("/sys/fs/cgroup/memory/memory.limit_in_bytes").await); // v1
    match cgroup {
        Some(limit) => limit.min(total),
        None => total,
    }
}

/// Memory used by the container, if the cgroup reports it.
pub async fn memory_used_bytes() -> Option<u64> {
    match read_u64("/sys/fs/cgroup/memory.current").await {
        Some(v) => Some(v),
        None => read_u64("/sys/fs/cgroup/memory/memory.usage_in_bytes").await,
    }
}

async fn read_u64(path: &str) -> Option<u64> {
    tokio::fs::read_to_string(path).await.ok()?.trim().parse().ok()
}

async fn mem_total() -> Option<u64> {
    let meminfo = tokio::fs::read_to_string("/proc/meminfo").await.ok()?;
    let line = meminfo.lines().find(|l| l.starts_with("MemTotal:"))?;
    let kib: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kib * 1024)
}
