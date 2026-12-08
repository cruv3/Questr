//! The pipeline: runs queued jobs through their steps with Codex.
//!
//! - The scheduler starts queued runs while fewer than `workers` run.
//! - A run starts every step whose prerequisites are done, at most
//!   `parallel steps` at once (score first, then cover letter and CV
//!   together).
//! - A step is one Codex thread with one turn. Its events go to the step log
//!   and the live UI. The step must save its result through Questr's MCP
//!   server, or it fails.
//!
//! State lives in the database, so a restart puts interrupted runs back in
//! the queue.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, anyhow, bail};
use serde_json::{Value, json};
use sqlx::SqlitePool;
use tokio::sync::{Notify, watch};
use tokio::task::JoinSet;

use crate::codex::{AppServer, Codex, Notification, text_input};
use crate::config::Config;
use crate::db::now;
use crate::events::{Event, Events};
use crate::jobs::{self, LogKind, RunStatus, StepKind, StepStatus};
use crate::settings;

/// A step that takes longer than this is stopped.
const STEP_TIMEOUT: Duration = Duration::from_secs(20 * 60);
/// How long a stopped turn may take to wind down.
const INTERRUPT_GRACE: Duration = Duration::from_secs(30);
/// Command output and tool results kept in the log, per entry.
const LOG_DETAIL_MAX: usize = 4000;

/// A step whose Codex turn is running.
struct LiveStep {
    server: Arc<AppServer>,
    thread_id: String,
    turn_id: String,
}

pub struct Pipeline {
    db: SqlitePool,
    config: Arc<Config>,
    codex: Arc<Codex>,
    events: Events,
    wake: Notify,
    /// Running runs and the switch that stops them.
    runs: Mutex<HashMap<i64, watch::Sender<bool>>>,
    live: Mutex<HashMap<i64, LiveStep>>,
}

enum Outcome {
    Done,
    Cancelled,
}

impl Pipeline {
    pub fn new(db: SqlitePool, config: Arc<Config>, events: Events, codex: Arc<Codex>) -> Arc<Self> {
        Arc::new(Self {
            db,
            config,
            codex,
            events,
            wake: Notify::new(),
            runs: Mutex::new(HashMap::new()),
            live: Mutex::new(HashMap::new()),
        })
    }

    /// Puts runs that a restart interrupted back in the queue and starts the
    /// scheduler.
    pub async fn start(self: &Arc<Self>) -> anyhow::Result<()> {
        sqlx::query(
            "UPDATE steps SET status = 'pending', token = NULL, activity = 'Interrupted by a restart'
             WHERE status = 'running'",
        )
        .execute(&self.db)
        .await?;
        let requeued = sqlx::query("UPDATE runs SET status = 'queued' WHERE status = 'running'")
            .execute(&self.db)
            .await?;
        if requeued.rows_affected() > 0 {
            tracing::info!("{} interrupted run(s) queued again", requeued.rows_affected());
        }
        let this = self.clone();
        tokio::spawn(async move {
            loop {
                if let Err(err) = this.fill().await {
                    tracing::error!("scheduler: {err:#}");
                }
                this.wake.notified().await;
            }
        });
        self.wake();
        Ok(())
    }

    /// Tells the scheduler to look for work.
    pub fn wake(&self) {
        self.wake.notify_one();
    }

    /// Starts queued runs while there are free workers.
    async fn fill(self: &Arc<Self>) -> anyhow::Result<()> {
        let workers = settings::resources(&self.db).await?.workers as usize;
        let running = self.runs.lock().unwrap().len();
        if running >= workers {
            return Ok(());
        }
        let queued: Vec<(i64, i64)> =
            sqlx::query_as("SELECT id, job_id FROM runs WHERE status = 'queued' ORDER BY id LIMIT ?")
                .bind((workers - running) as i64)
                .fetch_all(&self.db)
                .await?;
        for (run_id, job_id) in queued {
            let started = sqlx::query(
                "UPDATE runs SET status = 'running', started_at = COALESCE(started_at, ?), finished_at = NULL
                 WHERE id = ? AND status = 'queued'",
            )
            .bind(now())
            .bind(run_id)
            .execute(&self.db)
            .await?;
            if started.rows_affected() == 0 {
                continue;
            }
            let (stop_tx, stop_rx) = watch::channel(false);
            self.runs.lock().unwrap().insert(run_id, stop_tx);
            self.events.job_changed(job_id);
            let this = self.clone();
            tokio::spawn(async move {
                let status = match this.execute_run(run_id, job_id, stop_rx).await {
                    Ok(status) => status,
                    Err(err) => {
                        tracing::error!(run_id, "run failed: {err:#}");
                        RunStatus::Failed
                    }
                };
                let _ = sqlx::query("UPDATE runs SET status = ?, finished_at = ? WHERE id = ?")
                    .bind(status.as_str())
                    .bind(now())
                    .bind(run_id)
                    .execute(&this.db)
                    .await;
                this.runs.lock().unwrap().remove(&run_id);
                this.events.job_changed(job_id);
                this.wake();
            });
        }
        Ok(())
    }

    async fn execute_run(
        self: &Arc<Self>,
        run_id: i64,
        job_id: i64,
        mut stop: watch::Receiver<bool>,
    ) -> anyhow::Result<RunStatus> {
        let parallel = settings::resources(&self.db).await?.parallel_steps.max(1) as usize;
        let mut tasks = JoinSet::new();
        let mut active: HashSet<i64> = HashSet::new();
        loop {
            let steps = jobs::steps_of_run(&self.db, run_id).await?;
            let stopped = *stop.borrow();
            let blocked = steps
                .iter()
                .any(|s| matches!(s.status, StepStatus::Failed | StepStatus::Cancelled));
            if !stopped && !blocked {
                let done: HashSet<StepKind> = steps
                    .iter()
                    .filter(|s| s.status == StepStatus::Done)
                    .map(|s| s.kind)
                    .collect();
                for step in &steps {
                    if active.len() >= parallel {
                        break;
                    }
                    let ready = step.status == StepStatus::Pending
                        && !active.contains(&step.id)
                        // A need that is not part of this run was met
                        // by an earlier run.
                        && step
                            .kind
                            .needs()
                            .iter()
                            .all(|k| done.contains(k) || !steps.iter().any(|s| s.kind == *k));
                    if ready {
                        active.insert(step.id);
                        let this = self.clone();
                        let (id, kind, stop) = (step.id, step.kind, stop.clone());
                        tasks.spawn(async move {
                            this.run_step(id, kind, job_id, stop).await;
                            id
                        });
                    }
                }
            }
            if tasks.is_empty() {
                let steps = jobs::steps_of_run(&self.db, run_id).await?;
                if steps.iter().all(|s| s.status == StepStatus::Done) {
                    return Ok(RunStatus::Done);
                }
                if stopped {
                    sqlx::query(
                        "UPDATE steps SET status = 'cancelled' WHERE run_id = ? AND status = 'pending'",
                    )
                    .bind(run_id)
                    .execute(&self.db)
                    .await?;
                    return Ok(RunStatus::Cancelled);
                }
                return Ok(RunStatus::Failed);
            }
            tokio::select! {
                finished = tasks.join_next() => {
                    if let Some(Ok(id)) = finished {
                        active.remove(&id);
                    } else if let Some(Err(err)) = finished {
                        tracing::error!(run_id, "step task panicked: {err}");
                        active.clear();
                    }
                }
                _ = stop.changed() => {}
            }
        }
    }

    async fn run_step(
        self: &Arc<Self>,
        step_id: i64,
        kind: StepKind,
        job_id: i64,
        stop: watch::Receiver<bool>,
    ) {
        let token = uuid::Uuid::new_v4().simple().to_string();
        let started = sqlx::query(
            "UPDATE steps SET status = 'running', token = ?, thread_id = NULL, error = NULL, activity = 'Starting',
                 started_at = ?, finished_at = NULL WHERE id = ?",
        )
        .bind(&token)
        .bind(now())
        .bind(step_id)
        .execute(&self.db)
        .await;
        if let Err(err) = started {
            tracing::error!(step_id, "cannot start step: {err:#}");
            return;
        }
        self.events.job_changed(job_id);
        self.log(
            step_id,
            LogKind::Info,
            &format!("Step started ({})", kind.skill()),
            None,
        )
        .await;

        let result = self.drive_step(step_id, kind, job_id, &token, stop).await;
        self.live.lock().unwrap().remove(&step_id);
        let (status, error) = match result {
            Ok(Outcome::Done) => (StepStatus::Done, None),
            Ok(Outcome::Cancelled) => (StepStatus::Cancelled, None),
            Err(err) => (StepStatus::Failed, Some(format!("{err:#}"))),
        };
        match &error {
            Some(err) => self.log(step_id, LogKind::Error, err, None).await,
            None => {
                let text = if status == StepStatus::Done {
                    "Step done"
                } else {
                    "Step stopped"
                };
                self.log(step_id, LogKind::Info, text, None).await;
            }
        }
        let _ =
            sqlx::query("UPDATE steps SET status = ?, error = ?, token = NULL, finished_at = ? WHERE id = ?")
                .bind(status.as_str())
                .bind(&error)
                .bind(now())
                .bind(step_id)
                .execute(&self.db)
                .await;
        self.events.job_changed(job_id);
    }

    async fn drive_step(
        &self,
        step_id: i64,
        kind: StepKind,
        job_id: i64,
        token: &str,
        mut stop: watch::Receiver<bool>,
    ) -> anyhow::Result<Outcome> {
        let instructions = self.instructions(kind)?;
        let cwd = self.config.data_dir.join("work").join(format!("step-{step_id}"));
        std::fs::create_dir_all(&cwd).with_context(|| format!("cannot create {}", cwd.display()))?;
        let mcp_url = format!("http://127.0.0.1:{}/mcp/{token}", self.config.port);

        let server = self.codex.server().await?;
        let thread = server
            .request(
                "thread/start",
                json!({
                    "cwd": cwd,
                    "developerInstructions": instructions,
                    "config": {
                        "mcp_servers": { "questr": { "url": mcp_url } },
                        // Text-only steps need no apps (Gmail) and no plugins.
                        "features": { "apps": false, "plugins": false },
                    },
                }),
            )
            .await?;
        let thread_id = thread["thread"]["id"]
            .as_str()
            .ok_or_else(|| anyhow!("thread/start returned no thread id"))?
            .to_string();
        sqlx::query("UPDATE steps SET thread_id = ? WHERE id = ?")
            .bind(&thread_id)
            .bind(step_id)
            .execute(&self.db)
            .await?;

        let mut events = server.subscribe(&thread_id);
        let result = async {
            let turn = server
                .request(
                    "turn/start",
                    json!({ "threadId": thread_id, "input": text_input(&prompt(kind, step_id, job_id, &self.db).await?) }),
                )
                .await?;
            let turn_id = turn["turn"]["id"]
                .as_str()
                .ok_or_else(|| anyhow!("turn/start returned no turn id"))?
                .to_string();
            self.live.lock().unwrap().insert(
                step_id,
                LiveStep {
                    server: server.clone(),
                    thread_id: thread_id.clone(),
                    turn_id: turn_id.clone(),
                },
            );

            let timeout = tokio::time::sleep(STEP_TIMEOUT);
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
                        let Some(n) = n else { bail!("Codex stopped during the step") };
                        if let Some(turn) = self.handle(step_id, job_id, n).await {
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

        let (turn, timed_out) = result?;
        let status = turn["status"].as_str().unwrap_or("");
        match status {
            "completed" => {
                verify_result(&self.db, step_id, kind, job_id).await?;
                Ok(Outcome::Done)
            }
            "interrupted" if timed_out => bail!(
                "The step took longer than {} minutes",
                STEP_TIMEOUT.as_secs() / 60
            ),
            "interrupted" => Ok(Outcome::Cancelled),
            _ => {
                let message = turn["error"]["message"].as_str().unwrap_or("The agent failed");
                bail!("{message}")
            }
        }
    }

    /// Handles one Codex event. Returns the turn once it has ended.
    async fn handle(&self, step_id: i64, job_id: i64, n: Notification) -> Option<Value> {
        let p = &n.params;
        match n.method.as_str() {
            "turn/completed" => return Some(p["turn"].clone()),
            "item/started" => {
                if let Some(activity) = activity_of(&p["item"]) {
                    let _ = sqlx::query("UPDATE steps SET activity = ? WHERE id = ?")
                        .bind(&activity)
                        .bind(step_id)
                        .execute(&self.db)
                        .await;
                    self.events.job_changed(job_id);
                }
            }
            "item/completed" => {
                if let Some((kind, text, detail)) = log_of(&p["item"]) {
                    self.log(step_id, kind, &text, detail.as_deref()).await;
                }
            }
            "item/agentMessage/delta" => {
                self.events.send(Event::StepDelta {
                    step_id,
                    item_id: p["itemId"].as_str().unwrap_or("").to_string(),
                    delta: p["delta"].as_str().unwrap_or("").to_string(),
                });
            }
            "thread/tokenUsage/updated" => {
                let total = &p["tokenUsage"]["total"];
                let _ = sqlx::query(
                    "UPDATE steps SET input_tokens = ?, cached_input_tokens = ?, output_tokens = ? WHERE id = ?",
                )
                .bind(total["inputTokens"].as_i64().unwrap_or(0))
                .bind(total["cachedInputTokens"].as_i64().unwrap_or(0))
                .bind(total["outputTokens"].as_i64().unwrap_or(0))
                .bind(step_id)
                .execute(&self.db)
                .await;
            }
            "error" => {
                let message = p["error"]["message"].as_str().unwrap_or("error");
                let retry = if p["willRetry"].as_bool() == Some(true) {
                    " (retrying)"
                } else {
                    ""
                };
                self.log(step_id, LogKind::Error, &format!("{message}{retry}"), None)
                    .await;
            }
            _ => {}
        }
        None
    }

    async fn log(&self, step_id: i64, kind: LogKind, text: &str, detail: Option<&str>) {
        match jobs::append_log(&self.db, step_id, kind, text, detail).await {
            Ok(entry) => self.events.send(Event::StepLog { step_id, entry }),
            Err(err) => tracing::warn!(step_id, "cannot write step log: {err:#}"),
        }
    }

    /// Developer instructions for a step: the shared rules plus its skill.
    fn instructions(&self, kind: StepKind) -> anyhow::Result<String> {
        let dir = &self.config.agent_dir;
        let base = std::fs::read_to_string(dir.join("instructions.md"))
            .with_context(|| format!("cannot read {}", dir.join("instructions.md").display()))?;
        let skill_path = dir.join("skills").join(kind.skill()).join("SKILL.md");
        let skill = std::fs::read_to_string(&skill_path)
            .with_context(|| format!("cannot read {}", skill_path.display()))?;
        Ok(format!(
            "{}\n\n{}",
            base.trim(),
            strip_front_matter(&skill).trim()
        ))
    }

    /// Sends a message into a running step.
    pub async fn steer(&self, step_id: i64, text: &str) -> anyhow::Result<()> {
        let (server, thread_id, turn_id) = {
            let live = self.live.lock().unwrap();
            let step = live.get(&step_id).context("This step is not running.")?;
            (step.server.clone(), step.thread_id.clone(), step.turn_id.clone())
        };
        server
            .request(
                "turn/steer",
                json!({ "threadId": thread_id, "expectedTurnId": turn_id, "input": text_input(text) }),
            )
            .await?;
        self.log(step_id, LogKind::User, text, None).await;
        Ok(())
    }

    /// Stops a running or queued run.
    pub async fn stop(&self, run_id: i64) -> anyhow::Result<bool> {
        if let Some(tx) = self.runs.lock().unwrap().get(&run_id) {
            let _ = tx.send(true);
            return Ok(true);
        }
        let mut tx = self.db.begin().await?;
        let cancelled = sqlx::query(
            "UPDATE runs SET status = 'cancelled', finished_at = ? WHERE id = ? AND status = 'queued'",
        )
        .bind(now())
        .bind(run_id)
        .execute(&mut *tx)
        .await?
        .rows_affected()
            > 0;
        if cancelled {
            sqlx::query("UPDATE steps SET status = 'cancelled' WHERE run_id = ? AND status = 'pending'")
                .bind(run_id)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(cancelled)
    }

    /// Queues a failed or stopped run again. Steps that are done stay done.
    pub async fn retry(&self, run_id: i64) -> anyhow::Result<bool> {
        let mut tx = self.db.begin().await?;
        let requeued = sqlx::query(
            "UPDATE runs SET status = 'queued', finished_at = NULL WHERE id = ? AND status IN ('failed', 'cancelled')",
        )
        .bind(run_id)
        .execute(&mut *tx)
        .await?
        .rows_affected()
            > 0;
        if requeued {
            sqlx::query(
                "UPDATE steps SET status = 'pending', error = NULL WHERE run_id = ? AND status != 'done'",
            )
            .bind(run_id)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        if requeued {
            self.wake();
        }
        Ok(requeued)
    }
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

/// The user message that starts a step.
async fn prompt(kind: StepKind, step_id: i64, job_id: i64, db: &SqlitePool) -> anyhow::Result<String> {
    let (url, note): (String, Option<String>) = sqlx::query_as(
        "SELECT j.url, r.note FROM steps s JOIN runs r ON r.id = s.run_id JOIN jobs j ON j.id = r.job_id
         WHERE s.id = ? AND j.id = ?",
    )
    .bind(step_id)
    .bind(job_id)
    .fetch_one(db)
    .await?;
    let (y, m, d) = crate::db::today();
    let task = match kind {
        StepKind::Score => format!("Read and score this job posting: {url}"),
        StepKind::CoverLetter => format!("Write the cover letter for the job at {url}."),
        StepKind::Cv => format!("Tailor the CV for the job at {url}."),
    };
    let note = match note.as_deref().map(str::trim) {
        Some(note) if !note.is_empty() => format!("\n\nA note from the user for this run: {note}"),
        _ => String::new(),
    };
    Ok(format!("{task}{note}\n\nToday is {y}-{m:02}-{d:02}."))
}

/// A step is done only if it saved what it was for.
async fn verify_result(db: &SqlitePool, step_id: i64, kind: StepKind, job_id: i64) -> anyhow::Result<()> {
    let ok: bool = match kind {
        StepKind::Score => {
            sqlx::query_scalar("SELECT score IS NOT NULL FROM jobs WHERE id = ?")
                .bind(job_id)
                .fetch_one(db)
                .await?
        }
        StepKind::CoverLetter | StepKind::Cv => {
            sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM documents WHERE step_id = ?)")
                .bind(step_id)
                .fetch_one(db)
                .await?
        }
    };
    if !ok {
        let what = match kind {
            StepKind::Score => "a score",
            StepKind::CoverLetter => "a cover letter",
            StepKind::Cv => "a CV",
        };
        bail!("The agent finished without saving {what}. See its last message in the log.");
    }
    Ok(())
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

/// The "Now" line for an item that just started.
pub(crate) fn activity_of(item: &Value) -> Option<String> {
    Some(match item["type"].as_str()? {
        "commandExecution" => format!("Running {}", short(&clean_command(item["command"].as_str()?), 80)),
        "mcpToolCall" => format!("Calling {}", item["tool"].as_str()?.replace('_', " ")),
        "webSearch" => "Searching the web".to_string(),
        "agentMessage" => "Writing".to_string(),
        "reasoning" => "Thinking".to_string(),
        "fileChange" => "Editing files".to_string(),
        _ => return None,
    })
}

/// The log entry for an item that just completed.
pub(crate) fn log_of(item: &Value) -> Option<(LogKind, String, Option<String>)> {
    match item["type"].as_str()? {
        "agentMessage" => {
            let text = item["text"].as_str()?.trim();
            (!text.is_empty()).then(|| (LogKind::Message, text.to_string(), None))
        }
        "reasoning" => {
            let summary: Vec<&str> = item["summary"]
                .as_array()?
                .iter()
                .filter_map(Value::as_str)
                .collect();
            let text = summary.join("\n");
            (!text.trim().is_empty()).then_some((LogKind::Reasoning, text, None))
        }
        "commandExecution" => {
            let command = clean_command(item["command"].as_str()?);
            let mut detail = item["aggregatedOutput"].as_str().unwrap_or("").to_string();
            if let Some(code) = item["exitCode"].as_i64()
                && code != 0
            {
                detail.push_str(&format!("\n[exit code {code}]"));
            }
            Some((
                LogKind::Command,
                command,
                Some(truncate(detail.trim(), LOG_DETAIL_MAX)),
            ))
        }
        "mcpToolCall" => {
            let name = format!("{}.{}", item["server"].as_str()?, item["tool"].as_str()?);
            let result = if let Some(err) = item["error"]["message"].as_str() {
                format!("Error: {err}")
            } else {
                item["result"]["content"]
                    .as_array()
                    .map(|c| {
                        c.iter()
                            .filter_map(|part| part["text"].as_str())
                            .collect::<Vec<_>>()
                            .join("\n")
                    })
                    .unwrap_or_default()
            };
            let args = &item["arguments"];
            let args = if args.is_null() || args.as_object().is_some_and(|o| o.is_empty()) {
                String::new()
            } else {
                format!("{}\n\n", serde_json::to_string_pretty(args).unwrap_or_default())
            };
            Some((
                LogKind::Tool,
                name,
                Some(truncate(&format!("{args}→ {result}"), LOG_DETAIL_MAX)),
            ))
        }
        "webSearch" => {
            let query = item["query"].as_str().unwrap_or("").trim();
            let url = item["action"]["url"].as_str().unwrap_or("");
            let text = if !query.is_empty() { query } else { url };
            (!text.is_empty()).then(|| (LogKind::Search, text.to_string(), None))
        }
        _ => None,
    }
}

/// `/usr/bin/bash -lc "curl ..."` → `curl ...`
fn clean_command(command: &str) -> String {
    for prefix in [
        "/usr/bin/bash -lc ",
        "/bin/bash -lc ",
        "bash -lc ",
        "/bin/sh -c ",
        "sh -c ",
    ] {
        if let Some(rest) = command.strip_prefix(prefix) {
            let rest = rest.trim();
            let unquoted = rest
                .strip_prefix('"')
                .and_then(|r| r.strip_suffix('"'))
                .or_else(|| rest.strip_prefix('\'').and_then(|r| r.strip_suffix('\'')))
                .unwrap_or(rest);
            return unquoted.to_string();
        }
    }
    command.to_string()
}

fn short(text: &str, max: usize) -> String {
    let line = text.lines().next().unwrap_or("");
    if line.chars().count() > max || text.contains('\n') {
        format!("{}…", line.chars().take(max).collect::<String>())
    } else {
        line.to_string()
    }
}

pub(crate) fn truncate(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n… ({} more bytes)", &text[..end], text.len() - end)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn front_matter_is_removed() {
        assert_eq!(strip_front_matter("---\nname: x\n---\nBody"), "Body");
        assert_eq!(strip_front_matter("Body"), "Body");
    }

    #[test]
    fn commands_are_unwrapped() {
        assert_eq!(clean_command("/usr/bin/bash -lc \"curl -sL x\""), "curl -sL x");
        assert_eq!(clean_command("ls"), "ls");
    }

    #[test]
    fn truncate_keeps_char_boundaries() {
        let t = truncate("ääää", 3);
        assert!(t.starts_with('ä'));
    }

    #[test]
    fn tool_calls_become_log_entries() {
        let item = json!({
            "type": "mcpToolCall", "server": "questr", "tool": "save_score",
            "arguments": { "score": 80 },
            "result": { "content": [{ "type": "text", "text": "Saved." }] },
            "error": null
        });
        let (kind, text, detail) = log_of(&item).unwrap();
        assert_eq!(kind, LogKind::Tool);
        assert_eq!(text, "questr.save_score");
        assert!(detail.unwrap().contains("Saved."));
    }
}
