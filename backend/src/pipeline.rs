//! The pipeline: runs queued jobs through their steps with Codex.
//!
//! - The scheduler starts queued runs while fewer than `workers` run.
//! - A run starts every step whose prerequisites are done, at most
//!   `parallel steps` at once. A new job's run only scores it; cover letter
//!   and CV come in a later run, when the user wants to apply.
//! - While Questr is paused, no queued run starts.
//! - A document step uses fresh writer and reviewer threads. Events go to the step log
//!   and the live UI. The step must save its result through Questr's MCP
//!   server, or it fails.
//!
//! State lives in the database, so a restart puts interrupted runs back in
//! the queue.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, bail};
use serde_json::Value;
use sqlx::SqlitePool;
use tokio::sync::{Notify, watch};
use tokio::task::JoinSet;

use crate::agent::{self, BrowserTurn, LiveTurn, Sink, Turn, TurnEnd};
use crate::apply::{self, Requests};
use crate::browser::Browser;
use crate::codex::{Codex, UsageLimit};
use crate::config::Config;
use crate::db::now;
use crate::events::{Event, Events};
use crate::format::ApplicationFormat;
use crate::jobs::{self, LogKind, RunStatus, StepKind, StepStatus};
use crate::review;
use crate::settings;

/// A step that takes longer than this is stopped.
const STEP_TIMEOUT: Duration = Duration::from_secs(20 * 60);
/// A browser step's own work may take this long; time spent waiting for
/// the user comes on top.
const BROWSER_STEP_TIMEOUT: Duration = Duration::from_secs(40 * 60);
/// Command output and tool results kept in the log, per entry.
const LOG_DETAIL_MAX: usize = 4000;

pub struct Pipeline {
    db: SqlitePool,
    config: Arc<Config>,
    codex: Arc<Codex>,
    events: Events,
    browser: Arc<Browser>,
    requests: Arc<Requests>,
    wake: Notify,
    /// Running runs and the switch that stops them.
    runs: Mutex<HashMap<i64, watch::Sender<bool>>>,
    live: Mutex<HashMap<i64, LiveTurn>>,
}

enum Outcome {
    Done,
    Cancelled,
}

impl Pipeline {
    pub fn new(
        db: SqlitePool,
        config: Arc<Config>,
        events: Events,
        codex: Arc<Codex>,
        browser: Arc<Browser>,
        requests: Arc<Requests>,
    ) -> Arc<Self> {
        Arc::new(Self {
            db,
            config,
            codex,
            events,
            browser,
            requests,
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
        if settings::paused(&self.db).await? {
            return Ok(());
        }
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
                 WHERE id = ? AND status = 'queued'
                   AND NOT EXISTS (SELECT 1 FROM settings WHERE key='paused' AND value != 'false')",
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
                    .bind((status != RunStatus::Queued).then(now))
                    .bind(run_id)
                    .execute(&this.db)
                    .await;
                this.runs.lock().unwrap().remove(&run_id);
                if status == RunStatus::Done
                    && let Err(err) = crate::automation::after_run(&this.db, run_id, job_id).await
                {
                    tracing::error!(run_id, "automation after the run failed: {err:#}");
                }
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
            let paused = settings::paused(&self.db).await?;
            if !stopped && !blocked && !paused {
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
                if steps
                    .iter()
                    .all(|s| matches!(s.status, StepStatus::Done | StepStatus::Skipped))
                {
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
                if paused && !blocked {
                    return Ok(RunStatus::Queued);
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
            "UPDATE steps SET status = 'running', token = ?, result_saved = 0, thread_id = NULL, error = NULL, activity = 'Starting',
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
        if !matches!(kind, StepKind::CoverLetter | StepKind::Cv) {
            self.log(step_id, LogKind::Skill, kind.skill(), None).await;
        }

        let result = self.drive_step(step_id, kind, job_id, &token, stop).await;
        let turn_started = self.live.lock().unwrap().remove(&step_id).is_some();
        self.requests.close_for_step(&self.db, step_id).await;
        let (status, error) = match result {
            Ok(Outcome::Done) => (StepStatus::Done, None),
            Ok(Outcome::Cancelled) => (StepStatus::Cancelled, None),
            Err(err) if err.is::<UsageLimit>() => {
                self.log(step_id, LogKind::Info, &err.to_string(), None).await;
                // A score or application may already have been saved before the
                // final message. Never replay a possibly submitted application.
                if matches!(kind, StepKind::Score | StepKind::Apply)
                    && verify_result(&self.db, step_id, kind).await.is_ok()
                {
                    (StepStatus::Done, None)
                } else if kind == StepKind::Apply && turn_started {
                    let warning = "Codex stopped at its usage limit. Check whether the application was submitted before retrying.";
                    (StepStatus::Failed, Some(warning.into()))
                } else {
                    (StepStatus::Pending, None)
                }
            }
            Err(err) => (StepStatus::Failed, Some(format!("{err:#}"))),
        };
        match &error {
            Some(err) => {
                tracing::warn!(step_id, job_id, step = kind.skill(), "step failed: {err}");
                self.log(step_id, LogKind::Error, err, None).await
            }
            None => {
                let text = match status {
                    StepStatus::Done => "Step done",
                    StepStatus::Pending => "Waiting for Codex usage to reset",
                    _ => "Step stopped",
                };
                self.log(step_id, LogKind::Info, text, None).await;
            }
        }
        let _ = sqlx::query(
            "UPDATE steps SET status = ?, error = ?, token = NULL, finished_at = ?,
                    activity = CASE WHEN ? THEN NULL ELSE activity END WHERE id = ?",
        )
        .bind(status.as_str())
        .bind(&error)
        .bind((status != StepStatus::Pending).then(now))
        .bind(status == StepStatus::Pending)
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
        let cwd = apply::step_dir(&self.config.data_dir, step_id);
        let mut turn = Turn {
            model: agent::TurnModel::for_step(kind),
            page_images: Vec::new(),
            cwd,
            instructions: agent::instructions(&self.config.agent_dir, kind.skill())?,
            prompt: prompt(kind, step_id, job_id, &self.db).await?,
            mcp_url: format!("http://127.0.0.1:{}/mcp/{token}", self.config.port),
            timeout: STEP_TIMEOUT,
            browser: None,
        };
        let sink = StepSink {
            pipeline: self,
            step_id,
            job_id,
            prior_tokens: (0, 0, 0),
        };
        if matches!(kind, StepKind::CoverLetter | StepKind::Cv) {
            return self.write_and_review(sink, kind, turn, stop).await;
        }

        // A posting Questr has no text of is read in Questr's Chrome when
        // plain requests cannot get it: on a site that shows it only to
        // logged-in users (a job from a job alert mail), or behind a bot
        // check (Anubis, Cloudflare) that a normal browser passes.
        let browser_read = if kind == StepKind::Score {
            crate::sources::fill_known_job_details(&self.db, job_id).await?;
            read_in_browser(&self.db, job_id).await?
        } else {
            None
        };
        let login_read = browser_read.is_some();
        match browser_read {
            Some(BrowserRead::Login) => turn.prompt.push_str(
                "\n\nThis site shows the full posting only to logged-in users, and Questr has no text of it yet: read it in Questr's browser (the playwright tools), where the user is logged in.",
            ),
            Some(BrowserRead::BotCheck) => turn.prompt.push_str(
                "\n\nThis site answers plain requests (curl) with a bot check, not the posting: read it in Questr's browser (the playwright tools). The check usually passes by itself after a few seconds; wait for the posting to appear.",
            ),
            None => {}
        }

        // Browser steps: one form at a time, Chrome running, and the tabs
        // the step opened closed afterwards.
        let mut browser_guard = None;
        if kind.uses_browser() || login_read {
            sink.activity("Waiting for the browser".to_string()).await;
            let permit = tokio::select! {
                permit = self.browser.form_slot.acquire() => permit?,
                _ = stop.wait_for(|s| *s) => return Ok(Outcome::Cancelled),
            };
            let lease = self.browser.lease();
            sink.activity("Starting the browser".to_string()).await;
            self.browser.ensure().await.context("Chrome did not start")?;
            let tabs_before = self.browser.begin_turn(token);
            let wait = if kind.uses_browser() {
                settings::load(&self.db).await?.waiting_tab_minutes as u64
            } else {
                0
            };
            if kind.uses_browser() {
                turn.timeout = BROWSER_STEP_TIMEOUT + Duration::from_secs(wait * 60 * 2);
            }
            turn.browser = Some(BrowserTurn {
                cdp_endpoint: self.browser.cdp_endpoint(),
                questr_tool_timeout: Duration::from_secs(wait * 60 + 120),
                form_vision: kind == StepKind::Apply,
            });
            browser_guard = Some((permit, lease, tabs_before));
        }

        let result = agent::run_turn(&self.codex, &sink, turn, stop).await;

        if let Some((_permit, _lease, before)) = browser_guard {
            let left: Vec<String> = self
                .browser
                .tabs()
                .into_iter()
                .map(|t| t.target_id)
                .filter(|id| !before.contains(id))
                .collect();
            if !left.is_empty() {
                self.browser.close_tabs(&left).await;
            }
        }

        match result? {
            TurnEnd::Completed => {
                verify_result(&self.db, step_id, kind).await?;
                Ok(Outcome::Done)
            }
            TurnEnd::Cancelled => Ok(Outcome::Cancelled),
        }
    }

    async fn write_and_review(
        &self,
        mut sink: StepSink<'_>,
        kind: StepKind,
        mut writer: Turn,
        stop: watch::Receiver<bool>,
    ) -> anyhow::Result<Outcome> {
        let id = sink.step_id;
        // Interrupted steps start a new draft. Published documents stay intact.
        sqlx::query("DELETE FROM writing_drafts WHERE step_id=?")
            .bind(id)
            .execute(&self.db)
            .await?;
        let description: Option<String> = sqlx::query_scalar("SELECT description FROM jobs WHERE id=?")
            .bind(sink.job_id)
            .fetch_one(&self.db)
            .await?;
        let description = description.unwrap_or_default();
        let format = crate::format::detect(&description);
        let mut skill = kind.skill();
        if kind == StepKind::CoverLetter {
            match format {
                ApplicationFormat::CvOnly => {
                    sink.log(
                        LogKind::Info,
                        "The employer requests a CV only. No letter needed.",
                        None,
                    )
                    .await;
                    return Ok(Outcome::Done);
                }
                ApplicationFormat::ShortAnswer => {
                    skill = "write-short-answer";
                    writer.instructions = agent::instructions(&self.config.agent_dir, skill)?;
                    writer.prompt = writer.prompt.replacen(
                        "Write the cover letter",
                        "Write only the requested short answer",
                        1,
                    );
                    if let Some((min, max)) = crate::format::sentence_range(&description) {
                        writer
                            .prompt
                            .push_str(&format!(" Use {min} to {max} complete sentences."));
                    }
                }
                ApplicationFormat::Letter => {}
            }
        }
        let original = writer.prompt.clone();
        let target = if skill == "write-short-answer" {
            "short answer"
        } else {
            kind.as_str()
        };
        let deadline = tokio::time::Instant::now() + STEP_TIMEOUT;
        let endpoint = |token: &str| format!("http://127.0.0.1:{}/mcp/{token}", self.config.port);
        let max_revisions = review::max_revisions(kind);
        let mut history = Vec::new();
        for attempt in 0..=max_revisions {
            if *stop.borrow() {
                return Ok(Outcome::Cancelled);
            }
            sink.log(LogKind::Skill, skill, None).await;
            writer.timeout = deadline.saturating_duration_since(tokio::time::Instant::now());
            if writer.timeout.is_zero() {
                bail!("Document preparation timed out");
            }
            sink.capture_usage().await?;
            if matches!(
                agent::run_turn(&self.codex, &sink, writer.clone(), stop.clone()).await?,
                TurnEnd::Cancelled
            ) || *stop.borrow()
            {
                return Ok(Outcome::Cancelled);
            }
            let token = review::next_turn(&self.db, id, true).await?;
            sink.log(LogKind::Skill, "review-document", None).await;
            sink.activity("Reviewing the draft and rendered pages".to_string())
                .await;
            let critic = Turn {
                page_images: review::previews(&self.db, id).await?,
                instructions: agent::instructions(&self.config.agent_dir, "review-document")?,
                prompt: review::prompt(target, &original, &history),
                mcp_url: endpoint(&token),
                timeout: deadline.saturating_duration_since(tokio::time::Instant::now()),
                ..writer.clone()
            };
            sink.capture_usage().await?;
            if *stop.borrow()
                || matches!(
                    agent::run_turn(&self.codex, &sink, critic, stop.clone()).await?,
                    TurnEnd::Cancelled
                )
                || *stop.borrow()
            {
                return Ok(Outcome::Cancelled);
            }
            let verdict = review::finish(&self.db, id, &token).await?;
            if verdict.approved {
                sink.log(LogKind::Info, "Review passed", Some(&verdict.assessment))
                    .await;
                return Ok(Outcome::Done);
            }
            let changes = verdict.changes.join("\n");
            if attempt == max_revisions {
                bail!("Review still requires changes after {max_revisions} revisions: {changes}");
            }
            history.push(verdict.changes);
            sink.log(LogKind::Info, "Revising the draft", Some(&changes))
                .await;
            writer.mcp_url = endpoint(&review::next_turn(&self.db, id, false).await?);
            writer.prompt = format!(
                "{original}\nRevise get_job.previousDraft using this review. Check claims against the profile and posting. Save the complete corrected draft.\n{changes}"
            );
        }
        unreachable!()
    }

    async fn log(&self, step_id: i64, kind: LogKind, text: &str, detail: Option<&str>) {
        match jobs::append_log(&self.db, step_id, kind, text, detail).await {
            Ok(entry) => self.events.send(Event::StepLog { step_id, entry }),
            Err(err) => tracing::warn!(step_id, "cannot write step log: {err:#}"),
        }
    }

    /// Sends a message into a running step.
    pub async fn steer(&self, step_id: i64, text: &str) -> anyhow::Result<()> {
        let live = self
            .live
            .lock()
            .unwrap()
            .get(&step_id)
            .cloned()
            .context("This step is not running.")?;
        live.steer(text).await?;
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

    /// Stops every running and queued run.
    pub async fn stop_all(&self) -> anyhow::Result<()> {
        let ids: Vec<i64> = sqlx::query_scalar("SELECT id FROM runs WHERE status IN ('queued', 'running')")
            .fetch_all(&self.db)
            .await?;
        for id in ids {
            self.stop(id).await?;
        }
        Ok(())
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

/// Sends a step's events to its log, its row and the live UI.
struct StepSink<'a> {
    pipeline: &'a Pipeline,
    step_id: i64,
    job_id: i64,
    prior_tokens: (i64, i64, i64),
}

impl StepSink<'_> {
    async fn capture_usage(&mut self) -> anyhow::Result<()> {
        self.prior_tokens =
            sqlx::query_as("SELECT input_tokens,cached_input_tokens,output_tokens FROM steps WHERE id=?")
                .bind(self.step_id)
                .fetch_one(&self.pipeline.db)
                .await?;
        Ok(())
    }
}

impl Sink for StepSink<'_> {
    async fn thread_started(&self, thread_id: &str) -> anyhow::Result<()> {
        sqlx::query("UPDATE steps SET thread_id = ? WHERE id = ?")
            .bind(thread_id)
            .bind(self.step_id)
            .execute(&self.pipeline.db)
            .await?;
        Ok(())
    }

    fn turn_started(&self, live: LiveTurn) {
        self.pipeline.live.lock().unwrap().insert(self.step_id, live);
    }

    async fn activity(&self, text: String) {
        let _ = sqlx::query("UPDATE steps SET activity = ? WHERE id = ?")
            .bind(&text)
            .bind(self.step_id)
            .execute(&self.pipeline.db)
            .await;
        self.pipeline.events.job_changed(self.job_id);
    }

    async fn log(&self, kind: LogKind, text: &str, detail: Option<&str>) {
        self.pipeline.log(self.step_id, kind, text, detail).await;
    }

    async fn tokens(&self, input: i64, cached: i64, output: i64) {
        let _ = sqlx::query(
            "UPDATE steps SET input_tokens = ?, cached_input_tokens = ?, output_tokens = ? WHERE id = ?",
        )
        .bind(input + self.prior_tokens.0)
        .bind(cached + self.prior_tokens.1)
        .bind(output + self.prior_tokens.2)
        .bind(self.step_id)
        .execute(&self.pipeline.db)
        .await;
    }

    fn delta(&self, item_id: String, delta: String) {
        self.pipeline.events.send(Event::StepDelta {
            step_id: self.step_id,
            item_id,
            delta,
        });
    }
}

/// Sites that show the full posting only to logged-in users.
const LOGIN_SITES: &[&str] = &["linkedin.com", "xing.com"];

/// Whether a job's posting is on a login site and Questr has no text of it.
/// Why a posting has to be read in Questr's browser.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BrowserRead {
    /// The site shows the posting only to logged-in users.
    Login,
    /// The site answers plain requests with a bot check.
    BotCheck,
}

/// Whether the score step has to read the posting in Questr's browser:
/// Questr has no text of it, and plain requests cannot get it.
async fn read_in_browser(db: &SqlitePool, job_id: i64) -> anyhow::Result<Option<BrowserRead>> {
    let (url, description): (String, Option<String>) =
        sqlx::query_as("SELECT url, description FROM jobs WHERE id = ?")
            .bind(job_id)
            .fetch_one(db)
            .await?;
    if description.is_some_and(|d| d.trim().len() >= 200) {
        return Ok(None);
    }
    if is_login_site(&url) {
        return Ok(Some(BrowserRead::Login));
    }
    Ok(shows_bot_check(&url).await.then_some(BrowserRead::BotCheck))
}

/// Whether the page answers a plain request with a bot check or a refusal.
/// A page that cannot be reached at all is left to the agent.
async fn shows_bot_check(url: &str) -> bool {
    let Ok(response) = crate::sources::recipe::client().get(url).send().await else {
        return false;
    };
    let status = response.status();
    let text = response.text().await.unwrap_or_default();
    crate::sources::recipe::refused(status, &text)
}

fn is_login_site(url: &str) -> bool {
    let host = reqwest::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
        .unwrap_or_default();
    LOGIN_SITES
        .iter()
        .any(|site| host == *site || host.ends_with(&format!(".{site}")))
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
        StepKind::Apply => apply::prompt(db, step_id, &url).await?,
    };
    let note = match note.as_deref().map(str::trim) {
        Some(note) if !note.is_empty() => format!("\n\nA note from the user for this run: {note}"),
        _ => String::new(),
    };
    Ok(format!("{task}{note}\n\nToday is {y}-{m:02}-{d:02}."))
}

/// A step is done only if it saved what it was for.
async fn verify_result(db: &SqlitePool, step_id: i64, kind: StepKind) -> anyhow::Result<()> {
    let ok: bool = match kind {
        StepKind::Score | StepKind::CoverLetter | StepKind::Cv => {
            sqlx::query_scalar("SELECT result_saved FROM steps WHERE id = ?")
                .bind(step_id)
                .fetch_one(db)
                .await?
        }
        StepKind::Apply => apply::has_result(db, step_id).await?,
    };
    if !ok {
        let what = match kind {
            StepKind::Score => "a score",
            StepKind::CoverLetter => "a cover letter",
            StepKind::Cv => "a CV",
            StepKind::Apply => "the result of the application",
        };
        bail!("The agent finished without saving {what}. See its last message in the log.");
    }
    Ok(())
}

/// The "Now" line for an item that just started.
pub(crate) fn activity_of(item: &Value) -> Option<String> {
    Some(match item["type"].as_str()? {
        "commandExecution" => {
            let command = clean_command(item["command"].as_str()?);
            if let Some(skill) = skill_name_from_command(&command) {
                format!("Loading skill {skill}")
            } else {
                format!("Running {}", short(&command, 80))
            }
        }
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
            let skill = skill_name_from_command(&command);
            let mut detail = item["aggregatedOutput"].as_str().unwrap_or("").to_string();
            if let Some(code) = item["exitCode"].as_i64()
                && code != 0
            {
                detail.push_str(&format!("\n[exit code {code}]"));
            }
            Some((
                if skill.is_some() {
                    LogKind::Skill
                } else {
                    LogKind::Command
                },
                skill.unwrap_or(command),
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

/// Codex loads a chat skill by reading its `SKILL.md`. App-server does not
/// emit a dedicated invocation item for that read, so recognize the path in
/// the command event and give the UI a named skill entry.
fn skill_name_from_command(command: &str) -> Option<String> {
    for token in command.split_whitespace() {
        let token = token.trim_matches(|c: char| !c.is_ascii_alphanumeric() && !"/._-".contains(c));
        let Some((path, _)) = token.split_once("SKILL.md") else {
            continue;
        };
        let Some(path) = path.strip_suffix('/') else {
            continue;
        };
        let skills = path
            .rsplit_once("/skills/")
            .map(|(_, rest)| rest)
            .or_else(|| path.strip_prefix("skills/"));
        let Some(name) = skills.and_then(|skills| skills.split('/').next()) else {
            continue;
        };
        if !name.is_empty()
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            return Some(name.to_string());
        }
    }
    None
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
    use serde_json::json;

    #[test]
    fn login_sites() {
        assert!(is_login_site("https://www.linkedin.com/jobs/view/4012345678/"));
        assert!(is_login_site("https://www.xing.com/jobs/berlin-rust-123"));
        assert!(!is_login_site(
            "https://www.stepstone.de/stellenangebote--x--1-inline.html"
        ));
        assert!(!is_login_site("https://notlinkedin.com/jobs/1"));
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
