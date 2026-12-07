//! Questr spike server: starts headless Chrome, serves a live browser view
//! over CDP and a small MCP server for Codex. Throwaway code for Phase 0.

mod cdp;
mod live;
mod mcp;

use std::process::Stdio;
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, bail};
use axum::Router;
use axum::response::{Html, IntoResponse};
use axum::routing::get;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::watch;

use crate::cdp::Cdp;

#[derive(Clone)]
pub struct AppState {
    pub cdp: Arc<Cdp>,
    /// Open pages (tabs), in the order they were created.
    pub tabs: Arc<watch::Sender<Vec<Value>>>,
    pub notes: Arc<Mutex<Vec<String>>>,
}

fn env(name: &str, default: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| default.to_string())
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();

    let (_chrome, ws_url) = start_chrome().await?;
    tracing::info!(%ws_url, "Chrome is up");
    let cdp = Cdp::connect(&ws_url).await?;

    let (tabs_tx, _) = watch::channel(Vec::new());
    let tabs = Arc::new(tabs_tx);
    track_tabs(cdp.clone(), tabs.clone()).await?;

    let state = AppState { cdp, tabs, notes: Arc::new(Mutex::new(Vec::new())) };
    let app = Router::new()
        .route("/", get(|| async { Html(include_str!("../static/index.html")) }))
        .route("/ws", get(live::upgrade))
        .route("/mcp", get(mcp::get).post(mcp::post))
        .route("/notes", get(notes))
        .with_state(state);

    let addr = format!("0.0.0.0:{}", env("PORT", "8080"));
    let listener = tokio::net::TcpListener::bind(&addr).await?;
    tracing::info!(%addr, "listening");
    axum::serve(listener, app).await?;
    Ok(())
}

async fn notes(axum::extract::State(app): axum::extract::State<AppState>) -> impl IntoResponse {
    axum::Json(json!(*app.notes.lock().unwrap()))
}

/// Starts headless Chrome and returns its browser WebSocket URL, read from
/// the "DevTools listening on ..." line Chrome prints at start.
async fn start_chrome() -> Result<(Child, String)> {
    let bin = env("CHROME_BIN", "chromium");
    let profile = env("PROFILE_DIR", "/data/browser-profile");
    let port = env("CHROME_PORT", "9222");
    let mut child = Command::new(&bin)
        .args([
            "--headless=new",
            "--no-sandbox",
            "--disable-gpu",
            "--disable-dev-shm-usage",
            "--disable-extensions",
            "--renderer-process-limit=2",
            "--no-first-run",
            "--no-default-browser-check",
            "--window-size=1280,800",
            "--remote-debugging-address=127.0.0.1",
            &format!("--remote-debugging-port={port}"),
            &format!("--user-data-dir={profile}"),
            "about:blank",
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .with_context(|| format!("start {bin}"))?;

    let mut lines = BufReader::new(child.stderr.take().unwrap()).lines();
    let ws_url = loop {
        let Some(line) = lines.next_line().await? else {
            bail!("Chrome exited before it was ready");
        };
        if let Some(url) = line.strip_prefix("DevTools listening on ") {
            break url.trim().to_string();
        }
        tracing::debug!(target: "chrome", "{line}");
    };
    // Keep draining stderr so Chrome never blocks on a full pipe.
    tokio::spawn(async move {
        while let Ok(Some(line)) = lines.next_line().await {
            tracing::debug!(target: "chrome", "{line}");
        }
    });
    Ok((child, ws_url))
}

/// Keeps `tabs` in sync with Chrome's open pages.
async fn track_tabs(cdp: Arc<Cdp>, tabs: Arc<watch::Sender<Vec<Value>>>) -> Result<()> {
    let mut events = cdp.subscribe();
    let existing = cdp.call("Target.getTargets", json!({}), None).await?;
    let pages: Vec<Value> = existing["targetInfos"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|t| t["type"] == "page")
        .map(tab_info)
        .collect();
    tabs.send_replace(pages);
    cdp.call("Target.setDiscoverTargets", json!({ "discover": true }), None).await?;

    tokio::spawn(async move {
        while let Ok(event) = events.recv().await {
            let params = &event["params"];
            match event["method"].as_str() {
                Some("Target.targetCreated" | "Target.targetInfoChanged") => {
                    let info = &params["targetInfo"];
                    if info["type"] != "page" {
                        continue;
                    }
                    let tab = tab_info(info);
                    tabs.send_modify(|list| {
                        match list.iter_mut().find(|t| t["targetId"] == tab["targetId"]) {
                            Some(existing) => *existing = tab,
                            None => list.push(tab),
                        }
                    });
                }
                Some("Target.targetDestroyed") => {
                    let id = params["targetId"].clone();
                    tabs.send_modify(|list| list.retain(|t| t["targetId"] != id));
                }
                _ => {}
            }
        }
    });
    Ok(())
}

fn tab_info(info: &Value) -> Value {
    json!({ "targetId": info["targetId"], "title": info["title"], "url": info["url"] })
}
