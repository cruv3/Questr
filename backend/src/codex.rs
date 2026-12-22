//! Client for `codex app-server`: JSON-RPC over the child's stdin and stdout.
//!
//! One app-server process serves all steps; each step is its own thread.
//! The process starts on first use and again after it exits. Notifications
//! are routed to the thread they belong to.

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::{Context, anyhow, bail};
use serde_json::{Value, json};
use sqlx::SqlitePool;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{mpsc, oneshot};

use crate::events::{Event, Events};
use crate::settings::{self, Pause};

const READ_LIMITS: &str = "account/rateLimits/read";

/// A worker can defer this turn without treating the job or source as broken.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct UsageLimit(pub String);

/// Older Codex versions and historical step errors only have the message.
/// A site's HTTP 429 or a temporary model rate limit must not pause Questr.
pub fn usage_limit_message(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    [
        "hit your usage limit",
        "reached your usage limit",
        "usage limit reached",
        "usage limit exceeded",
        "usage_limit_reached",
        "usage_limit_exceeded",
        "exceeded your current quota",
        "insufficient_quota",
        "out of credits",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

fn usage_limit(error: &Value) -> Option<UsageLimit> {
    let message = error["message"].as_str().unwrap_or_default();
    let structured = [
        &error["codexErrorInfo"],
        &error["code"],
        &error["data"]["codexErrorInfo"],
    ]
    .iter()
    .any(|code| {
        matches!(
            code.as_str(),
            Some(
                "usageLimitExceeded"
                    | "quotaExceeded"
                    | "usage_limit_reached"
                    | "usage_limit_exceeded"
                    | "insufficient_quota"
            )
        )
    });
    (structured || usage_limit_message(message)).then(|| {
        UsageLimit(
            if message.is_empty() {
                "Codex usage limit reached."
            } else {
                message
            }
            .to_string(),
        )
    })
}

#[derive(Clone)]
struct Limits {
    db: SqlitePool,
    events: Events,
}

impl Limits {
    async fn record(&self, limit: UsageLimit) -> anyhow::Error {
        match settings::pause_for_limit(&self.db, &limit.0).await {
            Ok(true) => {
                self.events.job_changed(0);
                self.events.send(Event::SourcesChanged);
            }
            Ok(false) => {}
            Err(err) => return anyhow!("Could not pause after {limit}: {err}"),
        }
        limit.into()
    }
}

/// A notification for one thread, for example `item/completed`.
#[derive(Debug, Clone)]
pub struct Notification {
    pub method: String,
    pub params: Value,
}

#[derive(Clone)]
pub struct CodexConfig {
    pub bin: String,
    pub home: PathBuf,
}

/// Starts the app-server when needed and hands out connections to it.
pub struct Codex {
    config: CodexConfig,
    limits: Limits,
    server: tokio::sync::Mutex<Option<Arc<AppServer>>>,
}

impl Codex {
    pub fn new(config: CodexConfig, db: SqlitePool, events: Events) -> Self {
        Self {
            config,
            limits: Limits { db, events },
            server: tokio::sync::Mutex::new(None),
        }
    }

    /// The running app-server, started if it is not running.
    pub async fn server(&self) -> anyhow::Result<Arc<AppServer>> {
        if let Pause::UsageLimit(message) = settings::pause(&self.limits.db).await? {
            return Err(UsageLimit(message).into());
        }
        self.connection().await
    }

    /// Account reads remain available during a pause. Never start a turn here.
    pub(crate) async fn rate_limits(&self) -> anyhow::Result<Value> {
        let server = self.connection().await?;
        let result = server.request(READ_LIMITS, json!({})).await?;
        // A successful sign-in replaces the server and invalidates the old account.
        if !self
            .server
            .lock()
            .await
            .as_ref()
            .is_some_and(|s| Arc::ptr_eq(s, &server))
        {
            bail!("Codex account changed");
        }
        Ok(result)
    }

    async fn connection(&self) -> anyhow::Result<Arc<AppServer>> {
        let mut guard = self.server.lock().await;
        if let Some(server) = guard.as_ref()
            && server.is_alive()
        {
            return Ok(server.clone());
        }
        let server = AppServer::start(&self.config, self.limits.clone()).await?;
        *guard = Some(server.clone());
        Ok(server)
    }

    /// Forgets the running app-server, so the next use starts a new one that
    /// reads the login again. Turns still running keep the old one until
    /// they end.
    pub async fn restart(&self) {
        self.server.lock().await.take();
    }
}

type Pending = Mutex<HashMap<i64, oneshot::Sender<Result<Value, Value>>>>;
type Subscribers = Mutex<HashMap<String, mpsc::UnboundedSender<Notification>>>;

pub struct AppServer {
    limits: Limits,
    stdin: tokio::sync::Mutex<ChildStdin>,
    next_id: AtomicI64,
    pending: Arc<Pending>,
    threads: Arc<Subscribers>,
    alive: Arc<std::sync::atomic::AtomicBool>,
    _child: Mutex<Child>,
}

impl AppServer {
    async fn start(config: &CodexConfig, limits: Limits) -> anyhow::Result<Arc<Self>> {
        tracing::info!("starting codex app-server");
        std::fs::create_dir_all(&config.home).ok();
        let mut child = Command::new(&config.bin)
            .arg("app-server")
            .env_remove("QUESTR_SECRET_KEY")
            .env("CODEX_HOME", &config.home)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .with_context(|| format!("cannot start `{} app-server`", config.bin))?;
        let stdin = child.stdin.take().context("no stdin")?;
        let stdout = child.stdout.take().context("no stdout")?;
        let stderr = child.stderr.take().context("no stderr")?;

        let server = Arc::new(Self {
            limits,
            stdin: tokio::sync::Mutex::new(stdin),
            next_id: AtomicI64::new(1),
            pending: Arc::new(Mutex::new(HashMap::new())),
            threads: Arc::new(Mutex::new(HashMap::new())),
            alive: Arc::new(std::sync::atomic::AtomicBool::new(true)),
            _child: Mutex::new(child),
        });

        tokio::spawn(async move {
            let mut lines = BufReader::new(stderr).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                tracing::debug!(target: "codex", "{line}");
            }
        });

        let reader = Arc::downgrade(&server);
        let pending = server.pending.clone();
        let threads = server.threads.clone();
        let alive = server.alive.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let Ok(msg) = serde_json::from_str::<Value>(&line) else {
                    tracing::warn!("codex sent a line that is not JSON: {line}");
                    continue;
                };
                match (msg.get("id"), msg.get("method")) {
                    // A request from the server to us.
                    (Some(id), Some(method)) => {
                        // Answered from its own task: the reader must keep
                        // reading while we wait to write.
                        if let Some(server) = reader.upgrade() {
                            let (id, method) = (id.clone(), method.as_str().unwrap_or("").to_string());
                            tokio::spawn(async move { server.answer_server_request(id, &method).await });
                        }
                    }
                    // A response to one of our requests.
                    (Some(id), None) => {
                        let Some(id) = id.as_i64() else { continue };
                        let result = match msg.get("error") {
                            Some(err) => Err(err.clone()),
                            None => Ok(msg.get("result").cloned().unwrap_or(Value::Null)),
                        };
                        if let Some(tx) = pending.lock().unwrap().remove(&id) {
                            let _ = tx.send(result);
                        }
                    }
                    // A notification.
                    (None, Some(method)) => {
                        let params = msg.get("params").cloned().unwrap_or(Value::Null);
                        let Some(thread_id) = params.get("threadId").and_then(Value::as_str) else {
                            continue;
                        };
                        let tx = threads.lock().unwrap().get(thread_id).cloned();
                        if let Some(tx) = tx {
                            let _ = tx.send(Notification {
                                method: method.as_str().unwrap_or("").to_string(),
                                params,
                            });
                        }
                    }
                    _ => {}
                }
            }
            tracing::warn!("codex app-server stopped");
            alive.store(false, Ordering::SeqCst);
            // Fail every open request and end every thread's stream.
            for (_, tx) in pending.lock().unwrap().drain() {
                let _ = tx.send(Err(json!({"message":"Codex stopped"})));
            }
            threads.lock().unwrap().clear();
        });

        server
            .request(
                "initialize",
                json!({
                    "clientInfo": { "name": "questr", "title": "Questr", "version": env!("CARGO_PKG_VERSION") },
                    "capabilities": { "experimentalApi": true, "requestAttestation": false },
                }),
            )
            .await
            .context("codex app-server initialize")?;
        server.notify("initialized", json!({})).await?;
        Ok(server)
    }

    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }

    /// Handle terminal errors from both chat and background turns, before
    /// cleanup or scheduler wakeups. Ignore errors Codex is retrying itself.
    pub async fn check_limit(&self, n: &Notification) -> anyhow::Result<()> {
        let error = match n.method.as_str() {
            "error" if n.params["willRetry"] == false => &n.params["error"],
            "turn/completed" if n.params["turn"]["status"] == "failed" => &n.params["turn"]["error"],
            _ => return Ok(()),
        };
        if let Some(limit) = usage_limit(error) {
            return Err(self.limits.record(limit).await);
        }
        Ok(())
    }

    /// Sends a request and waits for its result.
    pub async fn request(&self, method: &str, params: Value) -> anyhow::Result<Value> {
        if !self.is_alive() {
            bail!("Codex is not running");
        }
        // A worker might have waited for a browser slot or a document
        // review while another worker exhausted the allowance.
        if matches!(method, "turn/start" | "turn/steer")
            && let Pause::UsageLimit(message) = settings::pause(&self.limits.db).await?
        {
            return Err(UsageLimit(message).into());
        }
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = oneshot::channel();
        {
            let mut pending = self.pending.lock().unwrap();
            // Drop waiters left by cancelled or timed-out readers.
            pending.retain(|_, waiter| !waiter.is_closed());
            pending.insert(id, tx);
        }
        self.write(&json!({ "id": id, "method": method, "params": params }))
            .await?;
        match rx.await.map_err(|_| anyhow!("Codex stopped"))? {
            Ok(value) => Ok(value),
            Err(error) => {
                if !matches!(method, READ_LIMITS | "initialize")
                    && let Some(limit) = usage_limit(&error)
                {
                    return Err(self.limits.record(limit).await);
                }
                let message = error["message"].as_str().unwrap_or("unknown error");
                bail!("{method}: {message}")
            }
        }
    }

    async fn notify(&self, method: &str, params: Value) -> anyhow::Result<()> {
        self.write(&json!({ "method": method, "params": params })).await
    }

    async fn write(&self, msg: &Value) -> anyhow::Result<()> {
        let mut line = serde_json::to_vec(msg)?;
        line.push(b'\n');
        let mut stdin = self.stdin.lock().await;
        stdin.write_all(&line).await?;
        stdin.flush().await?;
        Ok(())
    }

    /// Questr's own approvals decide what the agent may do, and Codex runs
    /// with `approval_policy = "never"`. Anything Codex still asks is declined.
    async fn answer_server_request(&self, id: Value, method: &str) {
        tracing::warn!(method, "declining a request from codex");
        let msg = json!({ "id": id, "error": { "code": -32601, "message": "Questr does not handle this request" } });
        if let Err(err) = self.write(&msg).await {
            tracing::warn!("cannot answer codex: {err:#}");
        }
    }

    /// Receives the notifications of one thread. The stream ends when the
    /// app-server stops or [`AppServer::unsubscribe`] is called.
    pub fn subscribe(&self, thread_id: &str) -> mpsc::UnboundedReceiver<Notification> {
        let (tx, rx) = mpsc::unbounded_channel();
        self.threads.lock().unwrap().insert(thread_id.to_string(), tx);
        rx
    }

    pub fn unsubscribe(&self, thread_id: &str) {
        self.threads.lock().unwrap().remove(thread_id);
    }
}

/// Text input for `turn/start` and `turn/steer`.
pub fn text_input(text: &str) -> Value {
    json!([{ "type": "text", "text": text, "text_elements": [] }])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_account_limits_pause_the_queue() {
        assert!(usage_limit(&json!({"codexErrorInfo":"usageLimitExceeded"})).is_some());
        assert!(usage_limit_message(
            "You’ve hit your usage limit. Try again at 3:15 PM."
        ));
        assert!(usage_limit(&json!({"message":"HTTP 429: rate limit exceeded"})).is_none());
        assert!(usage_limit(&json!({"codexErrorInfo":"contextWindowExceeded"})).is_none());
    }
}
