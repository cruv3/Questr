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
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{mpsc, oneshot};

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
    server: tokio::sync::Mutex<Option<Arc<AppServer>>>,
}

impl Codex {
    pub fn new(config: CodexConfig) -> Self {
        Self {
            config,
            server: tokio::sync::Mutex::new(None),
        }
    }

    /// The running app-server, started if it is not running.
    pub async fn server(&self) -> anyhow::Result<Arc<AppServer>> {
        let mut guard = self.server.lock().await;
        if let Some(server) = guard.as_ref()
            && server.is_alive()
        {
            return Ok(server.clone());
        }
        let server = AppServer::start(&self.config).await?;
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

type Pending = Mutex<HashMap<i64, oneshot::Sender<Result<Value, String>>>>;
type Subscribers = Mutex<HashMap<String, mpsc::UnboundedSender<Notification>>>;

pub struct AppServer {
    stdin: tokio::sync::Mutex<ChildStdin>,
    next_id: AtomicI64,
    pending: Arc<Pending>,
    threads: Arc<Subscribers>,
    alive: Arc<std::sync::atomic::AtomicBool>,
    _child: Mutex<Child>,
}

impl AppServer {
    async fn start(config: &CodexConfig) -> anyhow::Result<Arc<Self>> {
        tracing::info!("starting codex app-server");
        std::fs::create_dir_all(&config.home).ok();
        let mut child = Command::new(&config.bin)
            .arg("app-server")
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
                            Some(err) => Err(err
                                .get("message")
                                .and_then(Value::as_str)
                                .unwrap_or("unknown error")
                                .to_string()),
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
                let _ = tx.send(Err("Codex stopped".to_string()));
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

    /// Sends a request and waits for its result.
    pub async fn request(&self, method: &str, params: Value) -> anyhow::Result<Value> {
        if !self.is_alive() {
            bail!("Codex is not running");
        }
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(id, tx);
        self.write(&json!({ "id": id, "method": method, "params": params }))
            .await?;
        rx.await
            .map_err(|_| anyhow!("Codex stopped"))?
            .map_err(|e| anyhow!("{method}: {e}"))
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
