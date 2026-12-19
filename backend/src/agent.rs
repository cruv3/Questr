//! One Codex turn for one unit of work: a pipeline step or a source task.
//!
//! The caller says where the turn's events go (a [`Sink`]); this module
//! starts the thread, sends the prompt, waits for the end, and handles
//! stopping and the time limit.

use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, anyhow, bail};
use serde_json::{Value, json};
use tokio::sync::watch;

use crate::codex::{AppServer, Codex, Notification, text_input};
use crate::jobs::LogKind;
use crate::pipeline::{activity_of, log_of};

/// How long a stopped turn may take to wind down.
const INTERRUPT_GRACE: Duration = Duration::from_secs(30);

/// A turn that is running: enough to steer or interrupt it.
#[derive(Clone)]
pub struct LiveTurn {
    pub server: Arc<AppServer>,
    pub thread_id: String,
    pub turn_id: String,
}

impl LiveTurn {
    /// Sends a message into the running turn.
    pub async fn steer(&self, text: &str) -> anyhow::Result<()> {
        self.server
            .request(
                "turn/steer",
                json!({ "threadId": self.thread_id, "expectedTurnId": self.turn_id, "input": text_input(text) }),
            )
            .await?;
        Ok(())
    }
}

/// Where a turn's events go.
pub trait Sink: Send + Sync {
    fn thread_started(&self, thread_id: &str) -> impl Future<Output = anyhow::Result<()>> + Send;
    fn turn_started(&self, live: LiveTurn);
    /// What the agent is doing right now.
    fn activity(&self, text: String) -> impl Future<Output = ()> + Send;
    fn log(&self, kind: LogKind, text: &str, detail: Option<&str>) -> impl Future<Output = ()> + Send;
    fn tokens(&self, input: i64, cached: i64, output: i64) -> impl Future<Output = ()> + Send;
    /// Text the agent is writing right now.
    fn delta(&self, item_id: String, delta: String);
}

#[derive(Clone)]
pub struct Turn {
    pub page_images: Vec<Vec<u8>>,
    pub cwd: PathBuf,
    pub instructions: String,
    pub prompt: String,
    pub mcp_url: String,
    pub timeout: Duration,
    /// For browser steps: Playwright MCP, and how long a Questr tool call
    /// may take (`ask_user` waits for the user).
    pub browser: Option<BrowserTurn>,
}

#[derive(Clone)]
pub struct BrowserTurn {
    /// Chrome's DevTools address.
    pub cdp_endpoint: String,
    pub questr_tool_timeout: Duration,
}

/// The MCP servers of a turn, as Codex config.
fn mcp_servers(turn: &Turn) -> Value {
    let mut servers = json!({ "questr": { "url": turn.mcp_url } });
    if let Some(b) = &turn.browser {
        servers["questr"]["tool_timeout_sec"] = json!(b.questr_tool_timeout.as_secs());
        // Playwright MCP reads upload files only from its workspace root,
        // which is the folder it starts in (the step's folder).
        let cwd = turn.cwd.display().to_string();
        let script = format!(
            "cd {} && exec playwright-mcp --cdp-endpoint {} --ignore-roots --output-dir . --file-paths absolute --image-responses omit",
            shell_quote(&cwd),
            shell_quote(&b.cdp_endpoint),
        );
        servers["playwright"] = json!({
            "command": "sh",
            "args": ["-c", script],
            "startup_timeout_sec": 60,
            "tool_timeout_sec": 120,
        });
    }
    servers
}

/// The Codex config of a thread: its MCP servers. Codex's own apps and
/// plugins are off; mail goes through Questr's tools.
pub fn thread_config(mcp_servers: Value) -> Value {
    json!({
        "mcp_servers": mcp_servers,
        "features": { "apps": false, "plugins": false },
    })
}

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

pub enum TurnEnd {
    Completed,
    Cancelled,
}

/// Runs one turn in a new thread. An error is a failed turn, including one
/// that ran out of time.
pub async fn run_turn(
    codex: &Codex,
    sink: &impl Sink,
    turn: Turn,
    mut stop: watch::Receiver<bool>,
) -> anyhow::Result<TurnEnd> {
    std::fs::create_dir_all(&turn.cwd).with_context(|| format!("cannot create {}", turn.cwd.display()))?;
    let server = codex.server().await?;
    let thread = server
        .request(
            "thread/start",
            json!({
                "cwd": turn.cwd,
                "developerInstructions": turn.instructions,
                "config": thread_config(mcp_servers(&turn)),
            }),
        )
        .await?;
    let thread_id = thread["thread"]["id"]
        .as_str()
        .ok_or_else(|| anyhow!("thread/start returned no thread id"))?
        .to_string();
    sink.thread_started(&thread_id).await?;

    let mut events = server.subscribe(&thread_id);
    let result = async {
        let mut input = text_input(&turn.prompt);
        for png in &turn.page_images {
            use base64::Engine;
            let image = base64::engine::general_purpose::STANDARD.encode(png);
            input
                .as_array_mut()
                .unwrap()
                .push(json!({"type":"image","url":format!("data:image/png;base64,{image}")}));
        }
        let started = server
            .request("turn/start", json!({ "threadId": thread_id, "input": input }))
            .await?;
        let turn_id = started["turn"]["id"]
            .as_str()
            .ok_or_else(|| anyhow!("turn/start returned no turn id"))?
            .to_string();
        sink.turn_started(LiveTurn {
            server: server.clone(),
            thread_id: thread_id.clone(),
            turn_id: turn_id.clone(),
        });

        let timeout = tokio::time::sleep(turn.timeout);
        tokio::pin!(timeout);
        let mut interrupted_at: Option<tokio::time::Instant> = None;
        let mut timed_out = false;
        loop {
            let grace = async {
                match interrupted_at {
                    Some(at) => tokio::time::sleep_until(at + INTERRUPT_GRACE).await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                n = events.recv() => {
                    let Some(n) = n else { bail!("Codex stopped during the turn") };
                    if let Some(turn) = handle(sink, n).await {
                        return Ok((turn, timed_out));
                    }
                }
                Ok(()) = stop.changed(), if interrupted_at.is_none() => {
                    if *stop.borrow() {
                        interrupt(&server, &thread_id, &turn_id).await;
                        interrupted_at = Some(tokio::time::Instant::now());
                    }
                }
                _ = &mut timeout, if interrupted_at.is_none() => {
                    timed_out = true;
                    interrupt(&server, &thread_id, &turn_id).await;
                    interrupted_at = Some(tokio::time::Instant::now());
                }
                _ = grace => bail!("Codex did not stop the turn"),
            }
        }
    }
    .await;
    server.unsubscribe(&thread_id);
    // Frees the thread in the app-server; the transcript stays on disk.
    let _ = server
        .request("thread/unsubscribe", json!({ "threadId": thread_id }))
        .await;

    let (turn_end, timed_out) = result?;
    match turn_end["status"].as_str().unwrap_or("") {
        "completed" => Ok(TurnEnd::Completed),
        "interrupted" if timed_out => bail!(
            "The agent took longer than {} minutes",
            turn.timeout.as_secs() / 60
        ),
        "interrupted" => Ok(TurnEnd::Cancelled),
        _ => {
            let message = turn_end["error"]["message"]
                .as_str()
                .unwrap_or("The agent failed");
            bail!("{message}")
        }
    }
}

/// Handles one Codex event. Returns the turn once it has ended.
async fn handle(sink: &impl Sink, n: Notification) -> Option<Value> {
    let p = &n.params;
    match n.method.as_str() {
        "turn/completed" => return Some(p["turn"].clone()),
        "item/started" => {
            if let Some(activity) = activity_of(&p["item"]) {
                sink.activity(activity).await;
            }
        }
        "item/completed" => {
            if let Some((kind, text, detail)) = log_of(&p["item"]) {
                sink.log(kind, &text, detail.as_deref()).await;
            }
        }
        "item/agentMessage/delta" => sink.delta(
            p["itemId"].as_str().unwrap_or("").to_string(),
            p["delta"].as_str().unwrap_or("").to_string(),
        ),
        "thread/tokenUsage/updated" => {
            let total = &p["tokenUsage"]["total"];
            sink.tokens(
                total["inputTokens"].as_i64().unwrap_or(0),
                total["cachedInputTokens"].as_i64().unwrap_or(0),
                total["outputTokens"].as_i64().unwrap_or(0),
            )
            .await;
        }
        "error" => {
            let message = p["error"]["message"].as_str().unwrap_or("error");
            let retry = if p["willRetry"].as_bool() == Some(true) {
                " (retrying)"
            } else {
                ""
            };
            sink.log(LogKind::Error, &format!("{message}{retry}"), None).await;
        }
        _ => {}
    }
    None
}

pub(crate) async fn interrupt(server: &AppServer, thread_id: &str, turn_id: &str) {
    if let Err(err) = server
        .request(
            "turn/interrupt",
            json!({ "threadId": thread_id, "turnId": turn_id }),
        )
        .await
    {
        tracing::warn!("turn/interrupt failed: {err:#}");
    }
}

/// Developer instructions: the shared rules plus one skill.
pub fn instructions(agent_dir: &std::path::Path, skill: &str) -> anyhow::Result<String> {
    let base = std::fs::read_to_string(agent_dir.join("instructions.md"))
        .with_context(|| format!("cannot read {}", agent_dir.join("instructions.md").display()))?;
    let skill_path = agent_dir.join("skills").join(skill).join("SKILL.md");
    let skill = std::fs::read_to_string(&skill_path)
        .with_context(|| format!("cannot read {}", skill_path.display()))?;
    Ok(format!(
        "{}\n\n{}",
        base.trim(),
        strip_front_matter(&skill).trim()
    ))
}

fn strip_front_matter(text: &str) -> &str {
    let Some(rest) = text.strip_prefix("---") else {
        return text;
    };
    match rest.find("\n---") {
        Some(end) => rest[end + 4..].trim_start_matches(['\r', '\n']),
        None => text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_quotes_are_safe() {
        assert_eq!(shell_quote("/data/work/step-1"), "'/data/work/step-1'");
        assert_eq!(shell_quote("a'b"), "'a'\\''b'");
    }

    #[test]
    fn front_matter_is_removed() {
        assert_eq!(strip_front_matter("---\nname: x\n---\nBody"), "Body");
        assert_eq!(strip_front_matter("Body"), "Body");
    }
}
