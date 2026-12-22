//! The shared headless Chrome: started when a browser step or the live view
//! needs it, stopped when nobody has needed it for a while.
//!
//! - One Chrome with a persistent profile in `<data>/browser-profile`, so a
//!   login the user makes in the live view also works for the agent.
//! - Its DevTools port listens on 127.0.0.1 inside the container only.
//! - The backend holds one CDP connection: it keeps the list of tabs and
//!   serves the live view (`live.rs`). The agent's Playwright MCP connects to
//!   the same Chrome over the DevTools port.

pub mod cdp;
mod form;
pub mod live;
pub(crate) mod sign_in;

use std::collections::HashSet;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use axum::Json;
use axum::extract::State;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::{Semaphore, watch};
use ts_rs::TS;

use crate::AppState;
use crate::config::Config;
use crate::error::{ApiError, ApiResult};
use crate::system::BrowserState;

use self::cdp::Cdp;

/// Chrome stops when nobody has used it for this long.
const IDLE_STOP: Duration = Duration::from_secs(5 * 60);

#[derive(Serialize, TS, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Tab {
    pub target_id: String,
    pub title: String,
    pub url: String,
}

#[derive(Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct BrowserView {
    pub state: BrowserState,
    pub tabs: Vec<Tab>,
}

struct Running {
    child: Child,
    cdp: Arc<Cdp>,
}

pub struct Browser {
    profile_dir: PathBuf,
    bin: String,
    port: u16,
    running: tokio::sync::Mutex<Option<Running>>,
    tabs: watch::Sender<Vec<Tab>>,
    /// Open live views.
    viewers: AtomicUsize,
    /// Steps that use Chrome right now.
    leases: AtomicUsize,
    last_used: Mutex<Instant>,
    /// One form at a time: all steps share the profile and its logins, and
    /// two agents in one account at once confuse sites (and each other).
    pub form_slot: Semaphore,
    login_turn: Mutex<Option<sign_in::BrowserTurn>>,
}

impl Browser {
    pub fn new(config: &Config) -> Arc<Self> {
        let (tabs, _) = watch::channel(Vec::new());
        let port = std::env::var("QUESTR_CHROME_PORT")
            .ok()
            .and_then(|p| p.parse().ok())
            .unwrap_or(9222);
        Arc::new(Self {
            profile_dir: config.data_dir.join("browser-profile"),
            bin: std::env::var("CHROME_BIN").unwrap_or_else(|_| "chromium".to_string()),
            port,
            running: tokio::sync::Mutex::new(None),
            tabs,
            viewers: AtomicUsize::new(0),
            leases: AtomicUsize::new(0),
            last_used: Mutex::new(Instant::now()),
            form_slot: Semaphore::new(1),
            login_turn: Mutex::new(None),
        })
    }

    /// The DevTools address for Playwright MCP (`--cdp-endpoint`).
    pub fn cdp_endpoint(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    /// Stops Chrome when it has been idle for a while.
    pub fn start_idle_watch(self: &Arc<Self>) {
        let this = self.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(30)).await;
                let idle = this.viewers.load(Ordering::SeqCst) == 0
                    && this.leases.load(Ordering::SeqCst) == 0
                    && this.last_used.lock().unwrap().elapsed() > IDLE_STOP;
                if idle {
                    let mut running = this.running.lock().await;
                    // Checked again: someone may have come while we waited.
                    if running.is_some()
                        && this.viewers.load(Ordering::SeqCst) == 0
                        && this.leases.load(Ordering::SeqCst) == 0
                    {
                        tracing::info!("stopping idle Chrome");
                        if let Some(mut r) = running.take() {
                            let _ = r.child.kill().await;
                        }
                        this.tabs.send_replace(Vec::new());
                    }
                }
            }
        });
    }

    fn touch(&self) {
        *self.last_used.lock().unwrap() = Instant::now();
    }

    /// The CDP connection, after starting Chrome if it is not running.
    pub async fn ensure(self: &Arc<Self>) -> anyhow::Result<Arc<Cdp>> {
        self.touch();
        let mut running = self.running.lock().await;
        if let Some(r) = running.as_mut() {
            let exited = r.child.try_wait().ok().flatten().is_some();
            if !exited && r.cdp.is_alive() {
                return Ok(r.cdp.clone());
            }
            tracing::warn!("Chrome is gone; starting it again");
            let _ = r.child.kill().await;
            *running = None;
            self.tabs.send_replace(Vec::new());
        }
        let (child, ws_url) = self.start_chrome().await?;
        let cdp = Cdp::connect(&ws_url).await?;
        track_tabs(cdp.clone(), self.tabs.clone()).await?;
        *running = Some(Running {
            child,
            cdp: cdp.clone(),
        });
        tracing::info!("Chrome is up");
        Ok(cdp)
    }

    pub fn state(&self) -> BrowserState {
        let up = self.running.try_lock().map(|r| r.is_some()).unwrap_or(true);
        if !up {
            BrowserState::Off
        } else if self.leases.load(Ordering::SeqCst) > 0 {
            BrowserState::Busy
        } else {
            BrowserState::Idle
        }
    }

    pub fn tabs(&self) -> Vec<Tab> {
        self.tabs.borrow().clone()
    }

    pub fn subscribe_tabs(&self) -> watch::Receiver<Vec<Tab>> {
        self.tabs.subscribe()
    }

    /// Keeps Chrome running while the lease lives (a browser step).
    pub fn lease(self: &Arc<Self>) -> Lease {
        self.leases.fetch_add(1, Ordering::SeqCst);
        self.touch();
        Lease(self.clone())
    }

    pub(crate) fn viewer(self: &Arc<Self>) -> Viewer {
        self.viewers.fetch_add(1, Ordering::SeqCst);
        self.touch();
        Viewer(self.clone())
    }

    /// Closes tabs, for example the ones a finished step left open.
    pub async fn close_tabs(self: &Arc<Self>, ids: &[String]) {
        let cdp = {
            let running = self.running.lock().await;
            match running.as_ref() {
                Some(r) if r.cdp.is_alive() => r.cdp.clone(),
                _ => return,
            }
        };
        for id in ids {
            if let Err(err) = cdp
                .call("Target.closeTarget", json!({ "targetId": id }), None)
                .await
            {
                tracing::debug!("cannot close tab {id}: {err:#}");
            }
        }
    }

    /// Opens a tab and returns its id.
    pub async fn open_tab(self: &Arc<Self>, url: &str) -> anyhow::Result<String> {
        let cdp = self.ensure().await?;
        let res = cdp
            .call("Target.createTarget", json!({ "url": url }), None)
            .await?;
        let id = res["targetId"].as_str().context("missing tab id")?;
        self.exclude_tab(id);
        Ok(id.to_string())
    }

    /// Loads a page in a background tab, the way a person's browser would,
    /// and returns its final address and HTML. Waits up to `wait` for a
    /// check in front of the page (one a normal browser passes by itself,
    /// such as Anubis or Cloudflare's "Just a moment") to go away.
    pub async fn load_html(self: &Arc<Self>, url: &str, wait: Duration) -> anyhow::Result<(String, String)> {
        let _lease = self.lease();
        let cdp = self.ensure().await?;
        let created = cdp
            .call(
                "Target.createTarget",
                json!({ "url": "about:blank", "background": true }),
                None,
            )
            .await?;
        let target = created["targetId"].as_str().unwrap_or("").to_string();
        self.exclude_tab(&target);
        let result = read_page(&cdp, &target, url, wait).await;
        if let Err(err) = cdp
            .call("Target.closeTarget", json!({ "targetId": target }), None)
            .await
        {
            tracing::debug!("cannot close tab {target}: {err:#}");
        }
        result
    }

    async fn start_chrome(&self) -> anyhow::Result<(Child, String)> {
        std::fs::create_dir_all(&self.profile_dir)
            .with_context(|| format!("cannot create {}", self.profile_dir.display()))?;
        // A new container has a new host name, and Chrome then thinks the
        // profile is used on "another computer". Only Questr starts it.
        for lock in ["SingletonLock", "SingletonSocket", "SingletonCookie"] {
            let _ = std::fs::remove_file(self.profile_dir.join(lock));
        }
        let user_agent = user_agent(&self.bin).await;
        let mut args = vec![
            "--headless=new".to_string(),
            // The container is the sandbox; Chrome's own needs privileges
            // that a normal container does not have.
            "--no-sandbox".to_string(),
            "--disable-gpu".to_string(),
            "--disable-dev-shm-usage".to_string(),
            "--disable-extensions".to_string(),
            "--renderer-process-limit=2".to_string(),
            "--no-first-run".to_string(),
            "--no-default-browser-check".to_string(),
            "--disable-blink-features=AutomationControlled".to_string(),
            "--lang=de-DE,de,en-US,en".to_string(),
            "--window-size=1280,900".to_string(),
            "--remote-debugging-address=127.0.0.1".to_string(),
            format!("--remote-debugging-port={}", self.port),
            format!("--user-data-dir={}", self.profile_dir.display()),
        ];
        if let Some(ua) = user_agent {
            // Headless Chrome says "HeadlessChrome" in its user agent, and
            // some sites block it for that alone.
            args.push(format!("--user-agent={ua}"));
        }
        args.push("about:blank".to_string());
        let mut child = Command::new(&self.bin)
            .env_remove("QUESTR_SECRET_KEY")
            .args(&args)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .with_context(|| format!("cannot start {}", self.bin))?;

        let mut lines = BufReader::new(child.stderr.take().context("no stderr")?).lines();
        let ws_url = tokio::time::timeout(Duration::from_secs(30), async {
            loop {
                let Some(line) = lines.next_line().await? else {
                    bail!("Chrome exited before it was ready");
                };
                if let Some(url) = line.strip_prefix("DevTools listening on ") {
                    return Ok(url.trim().to_string());
                }
                tracing::debug!(target: "chrome", "{line}");
            }
        })
        .await
        .context("Chrome did not start within 30 seconds")??;
        // Keep reading stderr so Chrome never blocks on a full pipe.
        tokio::spawn(async move {
            while let Ok(Some(line)) = lines.next_line().await {
                tracing::trace!(target: "chrome", "{line}");
            }
        });
        Ok((child, ws_url))
    }
}

async fn read_page(cdp: &Cdp, target: &str, url: &str, wait: Duration) -> anyhow::Result<(String, String)> {
    let attached = cdp
        .call(
            "Target.attachToTarget",
            json!({ "targetId": target, "flatten": true }),
            None,
        )
        .await?;
    let session = attached["sessionId"]
        .as_str()
        .context("no session for the tab")?
        .to_string();
    cdp.call("Page.navigate", json!({ "url": url }), Some(&session))
        .await?;
    let deadline = Instant::now() + wait;
    let mut settled = false;
    loop {
        tokio::time::sleep(Duration::from_secs(1)).await;
        // Fails while the page navigates (a check passing reloads it).
        let state = cdp
            .call(
                "Runtime.evaluate",
                json!({
                    "expression": "JSON.stringify([document.readyState, location.href, document.documentElement.outerHTML])",
                    "returnByValue": true,
                }),
                Some(&session),
            )
            .await
            .ok()
            .and_then(|r| r["result"]["value"].as_str().map(str::to_string))
            .and_then(|s| serde_json::from_str::<(String, String, String)>(&s).ok());
        let timed_out = Instant::now() > deadline;
        match state {
            Some((ready, href, html)) if ready == "complete" && !looks_like_check(&html) => {
                // One more second for scripts that fill in the list.
                if settled || timed_out {
                    return Ok((href, html));
                }
                settled = true;
            }
            Some((_, href, html)) if timed_out => {
                if looks_like_check(&html) {
                    return Err(CheckRemains { url: url.to_string() }.into());
                }
                return Ok((href, html));
            }
            _ if timed_out => bail!("{url}: the page did not load in Questr's browser"),
            _ => settled = false,
        }
    }
}

/// A check in front of a page that did not go away in Questr's browser: a
/// person has to pass it (usually a captcha).
#[derive(Debug)]
pub struct CheckRemains {
    pub url: String,
}

impl std::fmt::Display for CheckRemains {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}: the site shows a check (a captcha or \"are you human\") that a person has to pass in Questr's browser",
            self.url
        )
    }
}

impl std::error::Error for CheckRemains {}

/// The page is a bot check in front of the real one, not the page itself.
pub fn looks_like_check(html: &str) -> bool {
    let head: String = html.chars().take(20_000).collect::<String>().to_lowercase();
    [
        // Anubis
        "anubis_challenge",
        "making sure you&#39;re not a bot",
        "making sure you're not a bot",
        // Cloudflare
        "<title>just a moment...</title>",
        "<title>attention required! | cloudflare</title>",
        "_cf_chl_opt",
        // DataDome, PerimeterX
        "captcha-delivery.com",
        "px-captcha",
    ]
    .iter()
    .any(|marker| head.contains(marker))
}

/// A desktop user agent for the installed Chrome version.
async fn user_agent(bin: &str) -> Option<String> {
    let out = Command::new(bin).arg("--version").output().await.ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    // "Chromium 143.0.7499.40 built on Debian ..."
    let major = text
        .split_whitespace()
        .find(|w| w.chars().next().is_some_and(|c| c.is_ascii_digit()))?
        .split('.')
        .next()?
        .to_string();
    Some(format!(
        "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/{major}.0.0.0 Safari/537.36"
    ))
}

pub struct Lease(Arc<Browser>);

impl Drop for Lease {
    fn drop(&mut self) {
        self.0.leases.fetch_sub(1, Ordering::SeqCst);
        self.0.touch();
    }
}

pub(crate) struct Viewer(Arc<Browser>);

impl Drop for Viewer {
    fn drop(&mut self) {
        self.0.viewers.fetch_sub(1, Ordering::SeqCst);
        self.0.touch();
    }
}

/// Keeps `tabs` in step with Chrome's open pages.
async fn track_tabs(cdp: Arc<Cdp>, tabs: watch::Sender<Vec<Tab>>) -> anyhow::Result<()> {
    let mut events = cdp.subscribe();
    let existing = cdp.call("Target.getTargets", json!({}), None).await?;
    let pages: Vec<Tab> = existing["targetInfos"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|t| t["type"] == "page")
        .map(tab_of)
        .collect();
    tabs.send_replace(pages);
    cdp.call("Target.setDiscoverTargets", json!({ "discover": true }), None)
        .await?;

    tokio::spawn(async move {
        while let Ok(event) = events.recv().await {
            let params = &event["params"];
            match event["method"].as_str() {
                Some("Target.targetCreated" | "Target.targetInfoChanged") => {
                    let info = &params["targetInfo"];
                    if info["type"] != "page" {
                        continue;
                    }
                    let tab = tab_of(info);
                    tabs.send_if_modified(|list| {
                        match list.iter_mut().find(|t| t.target_id == tab.target_id) {
                            Some(existing) if *existing == tab => false,
                            Some(existing) => {
                                *existing = tab;
                                true
                            }
                            None => {
                                list.push(tab);
                                true
                            }
                        }
                    });
                }
                Some("Target.targetDestroyed") => {
                    let id = params["targetId"].as_str().unwrap_or("");
                    tabs.send_if_modified(|list| {
                        let before = list.len();
                        list.retain(|t| t.target_id != id);
                        list.len() != before
                    });
                }
                _ => {}
            }
        }
    });
    Ok(())
}

fn tab_of(info: &Value) -> Tab {
    Tab {
        target_id: info["targetId"].as_str().unwrap_or("").to_string(),
        title: info["title"].as_str().unwrap_or("").to_string(),
        url: info["url"].as_str().unwrap_or("").to_string(),
    }
}

/// The ids of the open tabs.
pub fn tab_ids(tabs: &[Tab]) -> HashSet<String> {
    tabs.iter().map(|t| t.target_id.clone()).collect()
}

// ---------------------------------------------------------------- API

pub async fn get(State(app): State<AppState>) -> Json<BrowserView> {
    Json(BrowserView {
        state: app.browser.state(),
        tabs: app.browser.tabs(),
    })
}

#[derive(Deserialize, TS)]
#[ts(export)]
pub struct OpenTabRequest {
    pub url: String,
}

/// Opens a tab, for example a job site's login page.
pub async fn open(State(app): State<AppState>, Json(req): Json<OpenTabRequest>) -> ApiResult<Json<Value>> {
    let url = req.url.trim();
    let url = if url.contains("://") || url == "about:blank" {
        url.to_string()
    } else {
        format!("https://{url}")
    };
    if !(url.starts_with("http://") || url.starts_with("https://") || url == "about:blank") {
        return Err(ApiError::bad_request("Only web addresses can be opened."));
    }
    let id = app.browser.open_tab(&url).await?;
    Ok(Json(json!({ "targetId": id })))
}
