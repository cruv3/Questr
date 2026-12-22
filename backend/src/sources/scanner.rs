//! The scheduler of the job search.
//!
//! Every minute, and whenever something changes, it (while Questr is
//! paused: only for searches and checks the user started by hand)
//! - scans sources that are due (recipe sources over HTTP, one after the
//!   other; the web search and browser sources by queueing an agent task),
//! - queues a triage task when new listings wait,
//! - starts queued agent tasks, at most [`MAX_TASKS`] at once.
//!
//! The pipeline's workers are separate: kept listings go into its queue.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Context;
use serde_json::json;
use sqlx::SqlitePool;
use tokio::sync::{Notify, watch};

use super::recipe::{self, Recipe};
use super::tasks::{self, TaskKind, TaskRow};
use super::{
    Recorded, SOURCE_SELECT, SearchPlan, SourceKind, SourceRow, load_plan, matches_terms, record_listing,
};
use crate::agent::{self, BrowserTurn, LiveTurn, Sink, Turn};
use crate::browser::Browser;
use crate::codex::Codex;
use crate::config::Config;
use crate::db::now;
use crate::events::{Event, Events};
use crate::jobs::LogKind;
use crate::settings;

/// Agent tasks that run at once.
const MAX_TASKS: usize = 2;
/// New listings one scan of one source takes, at most.
const MAX_NEW_PER_SCAN: i64 = 150;
/// Pause between two requests to the same site.
pub(super) const REQUEST_GAP: Duration = Duration::from_millis(800);
/// A failed triage is tried again after this long.
const TRIAGE_RETRY: i64 = 30 * 60;

struct RunningTask {
    stop: watch::Sender<bool>,
    live: Option<LiveTurn>,
}

pub struct Scanner {
    db: SqlitePool,
    config: Arc<Config>,
    events: Events,
    codex: Arc<Codex>,
    browser: Arc<Browser>,
    wake: Notify,
    scanning: AtomicBool,
    tasks: Mutex<HashMap<i64, RunningTask>>,
    checks: Mutex<HashMap<i64, u32>>,
}

impl Scanner {
    pub fn new(
        db: SqlitePool,
        config: Arc<Config>,
        events: Events,
        codex: Arc<Codex>,
        browser: Arc<Browser>,
    ) -> Arc<Self> {
        Arc::new(Self {
            db,
            config,
            events,
            codex,
            browser,
            wake: Notify::new(),
            scanning: AtomicBool::new(false),
            tasks: Mutex::new(HashMap::new()),
            checks: Mutex::new(HashMap::new()),
        })
    }

    pub async fn start(self: &Arc<Self>) -> anyhow::Result<()> {
        sqlx::query("UPDATE tasks SET status = 'queued', token = NULL, activity = 'Interrupted by a restart' WHERE status = 'running'")
            .execute(&self.db)
            .await?;
        sqlx::query(
            "UPDATE scans SET status = 'failed', error = 'Interrupted by a restart', finished_at = ?
             WHERE status = 'running' AND task_id IS NULL",
        )
        .bind(now())
        .execute(&self.db)
        .await?;
        let this = self.clone();
        tokio::spawn(async move {
            loop {
                if let Err(err) = this.tick().await {
                    tracing::error!("scanner: {err:#}");
                }
                tokio::select! {
                    _ = this.wake.notified() => {}
                    _ = tokio::time::sleep(Duration::from_secs(60)) => {}
                }
            }
        });
        Ok(())
    }

    pub fn wake(&self) {
        self.wake.notify_one();
    }

    pub fn is_scanning(&self) -> bool {
        self.scanning.load(Ordering::SeqCst)
    }

    /// Counts one recipe check of a learning task; returns its number.
    pub fn count_check(&self, task_id: i64) -> u32 {
        let mut checks = self.checks.lock().unwrap();
        let n = checks.entry(task_id).or_insert(0);
        *n += 1;
        *n
    }

    async fn tick(self: &Arc<Self>) -> anyhow::Result<()> {
        // While Questr is paused, only the searches the user started by
        // hand run; scoring and every scheduled task wait for "Resume".
        let paused = match settings::pause(&self.db).await? {
            settings::Pause::UsageLimit(_) => return Ok(()),
            settings::Pause::Manual => true,
            settings::Pause::Running => false,
        };
        let plan = load_plan(&self.db).await?;
        let settings = settings::load(&self.db).await?;
        if !plan.terms.is_empty() {
            let due = if paused {
                self.requested_sources().await?
            } else {
                self.due_sources(settings.search.interval_hours).await?
            };
            let (agents, http): (Vec<SourceRow>, Vec<SourceRow>) =
                due.into_iter().partition(|s| s.kind().is_agent());
            for source in agents {
                self.queue_agent_search(&source, settings.search.interval_hours, paused)
                    .await?;
            }
            if !http.is_empty() && !self.scanning.swap(true, Ordering::SeqCst) {
                let this = self.clone();
                let interval = settings.search.interval_hours;
                tokio::spawn(async move {
                    this.events.send(Event::SourcesChanged);
                    for source in http {
                        if matches!(
                            settings::pause(&this.db).await,
                            Ok(settings::Pause::UsageLimit(_))
                        ) {
                            break;
                        }
                        if let Err(err) = this.scan(&source, &plan, interval).await {
                            tracing::error!(source = source.id, "scan failed: {err:#}");
                        }
                    }
                    this.scanning.store(false, Ordering::SeqCst);
                    this.events.send(Event::SourcesChanged);
                    this.wake();
                });
            }
        }
        if paused {
            return self.start_tasks(true).await;
        }
        self.queue_triage().await?;
        if crate::ideas::queue_if_due(&self.db).await? {
            self.events.send(Event::IdeasChanged);
        }
        if crate::mail::queue_if_due(&self.db).await? {
            self.events.send(Event::SourcesChanged);
        }
        self.start_tasks(false).await
    }

    /// Sources the user asked to search now ("Search now" sets
    /// `next_scan_at` to 0).
    async fn requested_sources(&self) -> anyhow::Result<Vec<SourceRow>> {
        Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "{SOURCE_SELECT} WHERE enabled = 1 AND status = 'active' AND kind != 'email' AND next_scan_at = 0 ORDER BY id"
        )))
        .fetch_all(&self.db)
        .await?)
    }

    async fn due_sources(&self, interval_hours: u32) -> anyhow::Result<Vec<SourceRow>> {
        Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "{SOURCE_SELECT} WHERE enabled = 1 AND status = 'active' AND kind != 'email'
               AND (next_scan_at <= ? OR (next_scan_at IS NULL AND ? > 0)) ORDER BY id"
        )))
        .bind(now())
        .bind(interval_hours)
        .fetch_all(&self.db)
        .await?)
    }

    /// When the source is scanned next: NULL when scans run only on request.
    async fn schedule_next(&self, source: &SourceRow, interval_hours: u32) -> anyhow::Result<()> {
        let next = (interval_hours > 0).then(|| {
            let hours = source
                .interval_hours
                .unwrap_or(interval_hours as i64)
                .max(interval_hours as i64);
            now() + hours * 3600
        });
        sqlx::query("UPDATE sources SET next_scan_at = ? WHERE id = ?")
            .bind(next)
            .bind(source.id)
            .execute(&self.db)
            .await?;
        Ok(())
    }

    /// Queues the agent task that searches a web search or browser source.
    /// `manual`: the user started it while Questr is paused, so it runs
    /// anyway.
    async fn queue_agent_search(
        &self,
        source: &SourceRow,
        interval_hours: u32,
        manual: bool,
    ) -> anyhow::Result<()> {
        self.schedule_next(source, interval_hours).await?;
        if tasks::active_for_source(&self.db, source.id).await? {
            if manual {
                // A search that waits for "Resume" runs now.
                sqlx::query(
                    "UPDATE tasks SET input = json_set(COALESCE(input, '{}'), '$.manual', json('true'))
                     WHERE source_id = ? AND status = 'queued'",
                )
                .bind(source.id)
                .execute(&self.db)
                .await?;
            }
            return Ok(());
        }
        let scan_id: i64 = sqlx::query_scalar(
            "INSERT INTO scans (source_id, status, started_at) VALUES (?, 'running', ?) RETURNING id",
        )
        .bind(source.id)
        .bind(now())
        .fetch_one(&self.db)
        .await?;
        let kind = if source.kind() == SourceKind::Browser {
            TaskKind::BrowserSearch
        } else {
            TaskKind::Search
        };
        let task_id = tasks::create(
            &self.db,
            kind,
            Some(source.id),
            Some(json!({ "scanId": scan_id, "manual": manual })),
        )
        .await?;
        sqlx::query("UPDATE scans SET task_id = ? WHERE id = ?")
            .bind(task_id)
            .bind(scan_id)
            .execute(&self.db)
            .await?;
        self.events.send(Event::SourcesChanged);
        Ok(())
    }

    /// Reads every search of the plan from one source.
    async fn scan(&self, source: &SourceRow, plan: &SearchPlan, interval_hours: u32) -> anyhow::Result<()> {
        self.schedule_next(source, interval_hours).await?;
        let Some(recipe) = source.recipe() else {
            return Ok(());
        };
        let scan_id: i64 = sqlx::query_scalar(
            "INSERT INTO scans (source_id, status, started_at) VALUES (?, 'running', ?) RETURNING id",
        )
        .bind(source.id)
        .bind(now())
        .fetch_one(&self.db)
        .await?;
        self.events.send(Event::SourcesChanged);

        let result = self.read_source(source.id, &recipe, plan).await;
        // A check only a person can pass: the source shows it on Needs you
        // until a search gets through again.
        let check_url = match &result {
            Ok((_, _, check)) => check.clone(),
            Err(_) => None,
        };
        sqlx::query("UPDATE sources SET check_url = ? WHERE id = ?")
            .bind(&check_url)
            .bind(source.id)
            .execute(&self.db)
            .await?;
        let result = result.map(|(counts, errors, _)| (counts, errors));
        let (status, error, counts) = match result {
            Ok((counts, errors)) if errors.is_empty() => ("done", None, counts),
            Ok((counts, errors)) => {
                // Some searches failed: done if others worked.
                let status = if counts.searches > 0 { "done" } else { "failed" };
                (status, Some(errors.join("\n")), counts)
            }
            Err(err) => ("failed", Some(format!("{err:#}")), Counts::default()),
        };
        sqlx::query(
            "UPDATE scans SET status = ?, error = ?, searches = ?, found = ?, new = ?, finished_at = ? WHERE id = ?",
        )
        .bind(status)
        .bind(&error)
        .bind(counts.searches)
        .bind(counts.found)
        .bind(counts.new)
        .bind(now())
        .bind(scan_id)
        .execute(&self.db)
        .await?;
        if counts.new > 0 {
            self.wake();
        }
        Ok(())
    }

    async fn read_source(
        &self,
        source_id: i64,
        recipe: &Recipe,
        plan: &SearchPlan,
    ) -> anyhow::Result<(Counts, Vec<String>, Option<String>)> {
        let client = recipe::Fetcher::new(Some(self.browser.clone()));
        let searches = if recipe.is_feed() {
            feed_searches(plan, recipe)
        } else {
            plan.searches()
        };
        let mut counts = Counts::default();
        let mut errors = Vec::new();
        // Searches whose first page looked empty (a 404, no listing link):
        // most likely nothing matched that term. They count as failures
        // only when no search of the scan found anything at all.
        let mut empty = Vec::new();
        let mut any_listings = false;
        let mut check = None;
        'searches: for (i, search) in searches.iter().enumerate() {
            let mut worked = false;
            for page in 0..recipe.pages() {
                let address = recipe.address(search, page);
                if page > 0 || i > 0 {
                    tokio::time::sleep(REQUEST_GAP).await;
                }
                let listings = match recipe::fetch_page(&client, recipe, &address).await {
                    Ok(listings) => listings,
                    // A later page past the last result.
                    Err(e) if e.maybe_empty && page > 0 => break,
                    Err(e) if e.maybe_empty => {
                        empty.push(e.message);
                        break;
                    }
                    // Every other search would meet the same check.
                    Err(e) if e.needs_person.is_some() => {
                        errors.push(e.message);
                        check = e.needs_person;
                        break 'searches;
                    }
                    Err(e) => {
                        errors.push(e.message);
                        break;
                    }
                };
                worked = true;
                any_listings |= !listings.is_empty();
                if listings.is_empty() {
                    break;
                }
                let mut new_here = 0;
                for listing in &listings {
                    if recipe.is_feed() && !matches_terms(plan, listing) {
                        continue;
                    }
                    // A remote search keeps only listings that say remote
                    // work is possible, if the site says it at all; a
                    // remote address may not filter by itself.
                    if search.remote && recipe.fields.remote.is_some() && listing.remote != Some(true) {
                        continue;
                    }
                    counts.found += 1;
                    if let Recorded::New(_) = record_listing(&self.db, source_id, listing, plan).await? {
                        new_here += 1;
                        counts.new += 1;
                        if counts.new >= MAX_NEW_PER_SCAN {
                            counts.searches += 1;
                            break 'searches;
                        }
                    }
                }
                // Later pages of a search whose page held nothing new are
                // most likely known as well.
                if new_here == 0 {
                    break;
                }
            }
            if worked {
                counts.searches += 1;
            }
        }
        if any_listings {
            counts.searches += empty.len() as i64;
        } else {
            errors.extend(empty);
        }
        Ok((counts, errors, check))
    }

    /// Queues a triage task when new listings wait and none runs.
    async fn queue_triage(&self) -> anyhow::Result<()> {
        let busy: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM tasks WHERE kind = 'triage' AND status IN ('queued', 'running'))",
        )
        .fetch_one(&self.db)
        .await?;
        if busy || self.is_scanning() {
            return Ok(());
        }
        let failed_recently: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM tasks WHERE kind = 'triage' AND status = 'failed' AND finished_at > ?
               AND id = (SELECT MAX(id) FROM tasks WHERE kind = 'triage'))",
        )
        .bind(now() - TRIAGE_RETRY)
        .fetch_one(&self.db)
        .await?;
        if failed_recently {
            return Ok(());
        }
        let ids: Vec<i64> =
            sqlx::query_scalar("SELECT id FROM jobs WHERE status = 'new' ORDER BY id LIMIT ?")
                .bind(tasks::TRIAGE_BATCH)
                .fetch_all(&self.db)
                .await?;
        if ids.is_empty() {
            return Ok(());
        }
        let mut tx = self.db.begin().await?;
        for id in &ids {
            sqlx::query("UPDATE jobs SET status = 'triaging' WHERE id = ?")
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        tasks::create(&self.db, TaskKind::Triage, None, Some(json!({ "jobIds": ids }))).await?;
        self.events.send(Event::SourcesChanged);
        Ok(())
    }

    /// Starts queued tasks; with `only_manual` (while paused) only those
    /// the user started by hand.
    async fn start_tasks(self: &Arc<Self>, only_manual: bool) -> anyhow::Result<()> {
        let free = MAX_TASKS.saturating_sub(self.tasks.lock().unwrap().len());
        if free == 0 {
            return Ok(());
        }
        let queued: Vec<TaskRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "{} WHERE status = 'queued' AND (? = 0 OR json_extract(input, '$.manual') = 1)
             ORDER BY CASE kind WHEN 'learn' THEN 0 WHEN 'triage' THEN 1 ELSE 2 END, id LIMIT ?",
            tasks::TASK_SELECT
        )))
        .bind(only_manual)
        .bind(free as i64)
        .fetch_all(&self.db)
        .await?;
        for row in queued {
            let token = uuid::Uuid::new_v4().simple().to_string();
            let started = sqlx::query(
                "UPDATE tasks SET status = 'running', token = ?, activity = 'Starting', error = NULL,
                     started_at = ?, finished_at = NULL WHERE id = ? AND status = 'queued'
                     AND NOT EXISTS (SELECT 1 FROM settings WHERE key = 'paused' AND value LIKE 'limit:%')",
            )
            .bind(&token)
            .bind(now())
            .bind(row.id)
            .execute(&self.db)
            .await?;
            if started.rows_affected() == 0 {
                continue;
            }
            let (stop_tx, stop_rx) = watch::channel(false);
            self.tasks.lock().unwrap().insert(
                row.id,
                RunningTask {
                    stop: stop_tx,
                    live: None,
                },
            );
            self.events.send(Event::SourcesChanged);
            let this = self.clone();
            tokio::spawn(async move {
                this.run_task(row, token, stop_rx).await;
            });
        }
        Ok(())
    }

    async fn run_task(self: &Arc<Self>, row: TaskRow, token: String, stop: watch::Receiver<bool>) {
        let task_id = row.id;
        let sink = TaskSink {
            scanner: self,
            task_id,
        };
        if let Some(kind) = TaskKind::parse(&row.kind) {
            sink.log(LogKind::Skill, kind.skill(), None).await;
        }
        sink.log(LogKind::Info, "Task started", None).await;
        let outcome = async {
            let kind = TaskKind::parse(&row.kind).context("unknown task kind")?;
            let mut turn = Turn {
                model: agent::TurnModel::for_task(kind),
                page_images: Vec::new(),
                cwd: self.config.data_dir.join("work").join(format!("task-{task_id}")),
                instructions: agent::instructions(&self.config.agent_dir, kind.skill())?,
                prompt: tasks::prompt(&self.db, &row).await?,
                mcp_url: format!("http://127.0.0.1:{}/mcp/{token}", self.config.port),
                timeout: kind.timeout(),
                browser: None,
            };
            if !kind.uses_browser() {
                return agent::run_turn(&self.codex, &sink, turn, stop).await;
            }
            // Same rule as for applications: one agent in the browser at a
            // time, and the tabs it opened closed afterwards.
            let mut stop = stop;
            sink.activity("Waiting for the browser".to_string()).await;
            let _permit = tokio::select! {
                permit = self.browser.form_slot.acquire() => permit?,
                _ = stop.wait_for(|s| *s) => return Ok(agent::TurnEnd::Cancelled),
            };
            let _lease = self.browser.lease();
            self.browser.ensure().await.context("Chrome did not start")?;
            let before = self.browser.begin_turn(&token);
            turn.browser = Some(BrowserTurn {
                cdp_endpoint: self.browser.cdp_endpoint(),
                questr_tool_timeout: Duration::from_secs(120),
                form_vision: false,
            });
            let result = agent::run_turn(&self.codex, &sink, turn, stop).await;
            let left: Vec<String> = self
                .browser
                .tabs()
                .into_iter()
                .map(|t| t.target_id)
                .filter(|id| !before.contains(id))
                .collect();
            self.browser.close_tabs(&left).await;
            result
        }
        .await;
        // Preserve the task's input and any in-progress scan or triage.
        // Finalizing a failed task here would also mark its source as broken.
        let (status, error) = if let Err(err) = &outcome
            && err.is::<crate::codex::UsageLimit>()
        {
            sink.log(LogKind::Info, &err.to_string(), None).await;
            ("queued", None)
        } else {
            match tasks::finish(&self.db, &row, outcome).await {
                Ok(end) => end,
                Err(err) => ("failed", Some(format!("{err:#}"))),
            }
        };
        match &error {
            Some(e) => {
                tracing::warn!(task_id, kind = %row.kind, source = ?row.source_id, "task {status}: {e}");
                sink.log(LogKind::Error, e, None).await
            }
            None if status == "queued" => {}
            None => sink.log(LogKind::Info, "Task done", None).await,
        }
        // A manual task can run during Stop everything. Once it hits a
        // limit, it too must wait for Resume, even under that manual pause.
        let _ = sqlx::query(
            "UPDATE tasks SET status = ?1, error = ?2, token = NULL, finished_at = ?3,
                    activity = CASE WHEN ?1 = 'queued' THEN NULL ELSE activity END,
                    input = CASE WHEN ?1 = 'queued' THEN json_remove(input, '$.manual') ELSE input END
             WHERE id = ?4",
        )
        .bind(status)
        .bind(&error)
        .bind((status != "queued").then(now))
        .bind(task_id)
        .execute(&self.db)
        .await;
        self.tasks.lock().unwrap().remove(&task_id);
        self.checks.lock().unwrap().remove(&task_id);
        self.events.send(Event::SourcesChanged);
        self.wake();
    }

    /// Stops a running task, or cancels a queued one.
    pub async fn stop_task(&self, task_id: i64) -> anyhow::Result<bool> {
        if let Some(t) = self.tasks.lock().unwrap().get(&task_id) {
            let _ = t.stop.send(true);
            return Ok(true);
        }
        let Some(row) = tasks::task(&self.db, task_id).await? else {
            return Ok(false);
        };
        if row.status != "queued" {
            return Ok(false);
        }
        let (status, error) = tasks::finish(&self.db, &row, Ok(agent::TurnEnd::Cancelled)).await?;
        sqlx::query(
            "UPDATE tasks SET status = ?, error = ?, finished_at = ? WHERE id = ? AND status = 'queued'",
        )
        .bind(status)
        .bind(error)
        .bind(now())
        .bind(task_id)
        .execute(&self.db)
        .await?;
        self.events.send(Event::SourcesChanged);
        Ok(true)
    }

    /// Stops every queued and running task: triage, learning, web search.
    pub async fn stop_all(&self) -> anyhow::Result<()> {
        let ids: Vec<i64> = sqlx::query_scalar("SELECT id FROM tasks WHERE status IN ('queued', 'running')")
            .fetch_all(&self.db)
            .await?;
        for id in ids {
            self.stop_task(id).await?;
        }
        Ok(())
    }

    /// Stops every task of a source, for example before it is deleted.
    pub async fn stop_source_tasks(&self, source_id: i64) -> anyhow::Result<()> {
        let ids: Vec<i64> = sqlx::query_scalar(
            "SELECT id FROM tasks WHERE source_id = ? AND status IN ('queued', 'running')",
        )
        .bind(source_id)
        .fetch_all(&self.db)
        .await?;
        for id in ids {
            self.stop_task(id).await?;
        }
        Ok(())
    }

    pub async fn steer(&self, task_id: i64, text: &str) -> anyhow::Result<()> {
        let live = self
            .tasks
            .lock()
            .unwrap()
            .get(&task_id)
            .and_then(|t| t.live.clone())
            .context("This task is not running.")?;
        live.steer(text).await?;
        TaskSink {
            scanner: self,
            task_id,
        }
        .log(LogKind::User, text, None)
        .await;
        Ok(())
    }
}

/// A feed has no search term: it is read once per place, and only once in
/// all when its address has no place either.
pub(super) fn feed_searches(plan: &SearchPlan, recipe: &Recipe) -> Vec<recipe::Search> {
    let mut searches: Vec<recipe::Search> = Vec::new();
    for mut search in plan.searches() {
        search.query.clear();
        let address = recipe.address(&search, 0);
        if !searches.iter().any(|s| recipe.address(s, 0) == address) {
            searches.push(search);
        }
    }
    if searches.is_empty() {
        searches.push(recipe::Search::default());
    }
    searches
}

#[derive(Default)]
struct Counts {
    searches: i64,
    found: i64,
    new: i64,
}

struct TaskSink<'a> {
    scanner: &'a Scanner,
    task_id: i64,
}

impl Sink for TaskSink<'_> {
    async fn thread_started(&self, thread_id: &str) -> anyhow::Result<()> {
        sqlx::query("UPDATE tasks SET thread_id = ? WHERE id = ?")
            .bind(thread_id)
            .bind(self.task_id)
            .execute(&self.scanner.db)
            .await?;
        Ok(())
    }

    fn turn_started(&self, live: LiveTurn) {
        if let Some(t) = self.scanner.tasks.lock().unwrap().get_mut(&self.task_id) {
            t.live = Some(live);
        }
    }

    async fn activity(&self, text: String) {
        let _ = sqlx::query("UPDATE tasks SET activity = ? WHERE id = ?")
            .bind(&text)
            .bind(self.task_id)
            .execute(&self.scanner.db)
            .await;
        self.scanner.events.send(Event::SourcesChanged);
    }

    async fn log(&self, kind: LogKind, text: &str, detail: Option<&str>) {
        match tasks::append_log(&self.scanner.db, self.task_id, kind, text, detail).await {
            Ok(entry) => self.scanner.events.send(Event::TaskLog {
                task_id: self.task_id,
                entry,
            }),
            Err(err) => tracing::warn!(task_id = self.task_id, "cannot write task log: {err:#}"),
        }
    }

    async fn tokens(&self, input: i64, cached: i64, output: i64) {
        let _ = sqlx::query(
            "UPDATE tasks SET input_tokens = ?, cached_input_tokens = ?, output_tokens = ? WHERE id = ?",
        )
        .bind(input)
        .bind(cached)
        .bind(output)
        .bind(self.task_id)
        .execute(&self.scanner.db)
        .await;
    }

    fn delta(&self, item_id: String, delta: String) {
        self.scanner.events.send(Event::TaskDelta {
            task_id: self.task_id,
            item_id,
            delta,
        });
    }
}
