//! Agent tasks that belong to no job:
//!
//! - **learn**: find out how to read a job site and save a recipe. Questr
//!   runs the recipe at once and accepts it only when it finds listings.
//! - **search**: search the web for postings (the web search source).
//! - **browser_search**: search one site in Questr's Chrome with the user's
//!   login (LinkedIn, Xing, sites that need a browser).
//! - **triage**: sort new listings: worth a closer look (into the pipeline)
//!   or not (skipped). Cheap, because the agent sees only titles and short
//!   texts, and it saves the full scoring for the jobs that matter.
//! - **ideas**: review the profile and the search and suggest improvements
//!   (see `crate::ideas`).
//! - **discover**: look for new job sites and suggest them (`discover.rs`).
//! - **mail**: check the inbox for answers to applications (see
//!   `crate::mail`), and for the jobs in job alert mails when that source
//!   is on (`alerts.rs`).
//!
//! The scanner (`scanner.rs`) runs them; their tools are served by `mcp.rs`.

use std::time::Duration;

use anyhow::bail;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{FromRow, SqlitePool};
use ts_rs::TS;

use super::recipe::{self, Listing, Recipe};
use super::{Recorded, SourceStatus, load_plan, record_listing, source};
use crate::AppState;
use crate::agent::TurnEnd;
use crate::db::now;
use crate::events::Event;
use crate::jobs::{self, LogEntry, LogKind};
use crate::mcp::{empty_schema, parse_args, schema_of, tool_text};

/// Listings one triage task sorts.
pub const TRIAGE_BATCH: i64 = 40;
/// Recipe checks one learning task may run.
pub const MAX_CHECKS: u32 = 8;
/// Listings one web search may report.
const MAX_REPORTED: i64 = 40;

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum TaskKind {
    Learn,
    Search,
    BrowserSearch,
    Triage,
    Ideas,
    Mail,
    /// Look for new job sites that fit the user (`discover.rs`).
    Discover,
    /// Write and send the reply the user asked for (`mail/reply.rs`).
    Reply,
}

impl TaskKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Learn => "learn",
            Self::Search => "search",
            Self::BrowserSearch => "browser_search",
            Self::Triage => "triage",
            Self::Ideas => "ideas",
            Self::Mail => "mail",
            Self::Discover => "discover",
            Self::Reply => "reply",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "learn" => Self::Learn,
            "search" => Self::Search,
            "browser_search" => Self::BrowserSearch,
            "triage" => Self::Triage,
            "ideas" => Self::Ideas,
            "mail" => Self::Mail,
            "discover" => Self::Discover,
            "reply" => Self::Reply,
            _ => return None,
        })
    }
    pub fn skill(self) -> &'static str {
        match self {
            Self::Learn => "learn-source",
            Self::Search => "search-web",
            Self::BrowserSearch => "search-browser",
            Self::Triage => "triage-jobs",
            Self::Ideas => "review-profile",
            Self::Mail => "check-mail",
            Self::Discover => "find-sources",
            Self::Reply => "reply-mail",
        }
    }
    /// Tasks that need Questr's Chrome.
    pub fn uses_browser(self) -> bool {
        self == Self::BrowserSearch
    }
    pub fn timeout(self) -> Duration {
        Duration::from_secs(match self {
            Self::Learn => 20 * 60,
            Self::Search => 15 * 60,
            Self::BrowserSearch => 30 * 60,
            Self::Triage => 10 * 60,
            Self::Ideas => 15 * 60,
            Self::Mail => 15 * 60,
            Self::Discover => 20 * 60,
            Self::Reply => 10 * 60,
        })
    }
}

#[derive(Serialize, TS, Clone, Debug)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct TaskView {
    pub id: i64,
    pub kind: TaskKind,
    pub source_id: Option<i64>,
    /// queued, running, done, failed or cancelled.
    pub status: String,
    pub activity: Option<String>,
    pub error: Option<String>,
    pub result: Option<String>,
    pub input_tokens: i64,
    pub cached_input_tokens: i64,
    pub output_tokens: i64,
    pub created_at: i64,
    pub started_at: Option<i64>,
    pub finished_at: Option<i64>,
}

#[derive(FromRow, Clone)]
pub struct TaskRow {
    pub id: i64,
    pub kind: String,
    pub source_id: Option<i64>,
    pub input: Option<String>,
    pub status: String,
    pub activity: Option<String>,
    pub error: Option<String>,
    pub result: Option<String>,
    pub input_tokens: i64,
    pub cached_input_tokens: i64,
    pub output_tokens: i64,
    pub created_at: i64,
    pub started_at: Option<i64>,
    pub finished_at: Option<i64>,
}

impl TaskRow {
    pub fn view(self) -> Option<TaskView> {
        Some(TaskView {
            id: self.id,
            kind: TaskKind::parse(&self.kind)?,
            source_id: self.source_id,
            status: self.status,
            activity: self.activity,
            error: self.error,
            result: self.result,
            input_tokens: self.input_tokens,
            cached_input_tokens: self.cached_input_tokens,
            output_tokens: self.output_tokens,
            created_at: self.created_at,
            started_at: self.started_at,
            finished_at: self.finished_at,
        })
    }
    pub fn input(&self) -> Value {
        self.input
            .as_deref()
            .and_then(|i| serde_json::from_str(i).ok())
            .unwrap_or(Value::Null)
    }
    fn job_ids(&self) -> Vec<i64> {
        serde_json::from_value(self.input()["jobIds"].clone()).unwrap_or_default()
    }
}

pub const TASK_SELECT: &str =
    "SELECT id, kind, source_id, input, status, activity, error, result, input_tokens,
    cached_input_tokens, output_tokens, created_at, started_at, finished_at FROM tasks";

pub async fn task(db: &SqlitePool, id: i64) -> anyhow::Result<Option<TaskRow>> {
    Ok(
        sqlx::query_as(sqlx::AssertSqlSafe(format!("{TASK_SELECT} WHERE id = ?")))
            .bind(id)
            .fetch_optional(db)
            .await?,
    )
}

pub async fn create(
    db: &SqlitePool,
    kind: TaskKind,
    source_id: Option<i64>,
    input: Option<Value>,
) -> anyhow::Result<i64> {
    Ok(sqlx::query_scalar(
        "INSERT INTO tasks (kind, source_id, input, status, created_at) VALUES (?, ?, ?, 'queued', ?) RETURNING id",
    )
    .bind(kind.as_str())
    .bind(source_id)
    .bind(input.map(|i| i.to_string()))
    .bind(now())
    .fetch_one(db)
    .await?)
}

pub async fn latest_for_source(db: &SqlitePool, source_id: i64) -> anyhow::Result<Option<TaskView>> {
    let row: Option<TaskRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{TASK_SELECT} WHERE source_id = ? ORDER BY id DESC LIMIT 1"
    )))
    .bind(source_id)
    .fetch_optional(db)
    .await?;
    Ok(row.and_then(TaskRow::view))
}

pub async fn active_for_source(db: &SqlitePool, source_id: i64) -> anyhow::Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM tasks WHERE source_id = ? AND status IN ('queued', 'running'))",
    )
    .bind(source_id)
    .fetch_one(db)
    .await?)
}

/// Triage tasks that wait or run, then the last few finished ones.
pub async fn triage_views(db: &SqlitePool) -> anyhow::Result<Vec<TaskView>> {
    let rows: Vec<TaskRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{TASK_SELECT} WHERE kind = 'triage' AND (status IN ('queued', 'running') OR finished_at > ?)
         ORDER BY id DESC LIMIT 6"
    )))
    .bind(now() - 24 * 3600)
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().filter_map(TaskRow::view).collect())
}

/// An agent task as the Activity page shows it.
#[derive(Serialize, TS, Clone, Debug)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct TaskCard {
    pub task: TaskView,
    /// The source's name, for tasks that belong to one.
    pub source: Option<String>,
}

/// Agent tasks for the Activity page: those that wait or run, then the ones
/// that ended in the last day, newest first.
pub async fn activity_cards(db: &SqlitePool) -> anyhow::Result<Vec<TaskCard>> {
    let rows: Vec<TaskRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{TASK_SELECT} WHERE status IN ('queued', 'running') OR finished_at > ?
         ORDER BY CASE status WHEN 'running' THEN 0 WHEN 'queued' THEN 1 ELSE 2 END,
                  COALESCE(finished_at, id) DESC
         LIMIT 60"
    )))
    .bind(now() - 24 * 3600)
    .fetch_all(db)
    .await?;
    let mut out = Vec::new();
    for row in rows {
        let source = match row.source_id {
            Some(id) => {
                sqlx::query_scalar("SELECT name FROM sources WHERE id = ?")
                    .bind(id)
                    .fetch_optional(db)
                    .await?
            }
            None => None,
        };
        if let Some(task) = row.view() {
            out.push(TaskCard { task, source });
        }
    }
    Ok(out)
}

pub async fn log_entries(db: &SqlitePool, task_id: i64) -> anyhow::Result<Vec<LogEntry>> {
    let rows: Vec<(i64, i64, String, String, Option<String>)> =
        sqlx::query_as("SELECT id, at, kind, text, detail FROM task_log WHERE task_id = ? ORDER BY id")
            .bind(task_id)
            .fetch_all(db)
            .await?;
    Ok(rows
        .into_iter()
        .map(|(id, at, kind, text, detail)| LogEntry {
            id,
            at,
            kind: LogKind::parse(&kind),
            text,
            detail,
        })
        .collect())
}

pub async fn append_log(
    db: &SqlitePool,
    task_id: i64,
    kind: LogKind,
    text: &str,
    detail: Option<&str>,
) -> anyhow::Result<LogEntry> {
    let at = now();
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO task_log (task_id, at, kind, text, detail) VALUES (?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(task_id)
    .bind(at)
    .bind(kind.as_str())
    .bind(text)
    .bind(detail)
    .fetch_one(db)
    .await?;
    Ok(LogEntry {
        id,
        at,
        kind,
        text: text.to_string(),
        detail: detail.map(str::to_string),
    })
}

// ---------------------------------------------------------------- prompts

/// The user message that starts a task.
pub async fn prompt(db: &SqlitePool, row: &TaskRow) -> anyhow::Result<String> {
    let plan = load_plan(db).await?;
    let plan_text = serde_json::to_string_pretty(&plan)?;
    let (y, m, d) = crate::db::today();
    let today = format!("Today is {y}-{m:02}-{d:02}.");
    let kind = TaskKind::parse(&row.kind).ok_or_else(|| anyhow::anyhow!("unknown task kind"))?;
    Ok(match kind {
        TaskKind::Learn => {
            let Some(src) = source(db, row.source_id.unwrap_or(0)).await? else {
                bail!("The source no longer exists.");
            };
            let before = match (src.recipe(), &src.status_detail) {
                (Some(r), detail) => format!(
                    "\n\nThe recipe saved before (it may no longer work):\n{}{}",
                    serde_json::to_string_pretty(&r)?,
                    match detail.as_deref() {
                        Some(d) if d.contains("places changed") =>
                            "\n\nThe user changed the places in the search plan since. Make the recipe fit the new places: put the new values (coordinates, ids) in the address, or better, use {location} if the site takes a city name.",
                        _ => "",
                    }
                ),
                (None, Some(detail)) => format!("\n\nThe last attempt ended with: {detail}"),
                _ => String::new(),
            };
            format!(
                "Learn how to read this job site: {}\n\nThe user's search plan (use it for test searches):\n{plan_text}{before}\n\n{today}",
                src.url
            )
        }
        TaskKind::Search => {
            let boards: Vec<String> = sqlx::query_scalar(
                "SELECT url FROM sources WHERE kind = 'recipe' AND status = 'active' AND enabled = 1",
            )
            .fetch_all(db)
            .await?;
            format!(
                "Search the web for current job postings that fit this search plan:\n{plan_text}\n\nThese job boards are searched separately; skip their postings: {}\n\n{today}",
                if boards.is_empty() {
                    "none".to_string()
                } else {
                    boards.join(", ")
                }
            )
        }
        TaskKind::BrowserSearch => {
            let Some(src) = source(db, row.source_id.unwrap_or(0)).await? else {
                bail!("The source no longer exists.");
            };
            format!(
                "Search {} ({}) in the browser for current job postings that fit this search plan:\n{plan_text}\n\n{today}",
                src.name, src.url
            )
        }
        TaskKind::Triage => format!(
            "Sort the {} new listings: call get_listings, then save_triage for every one.\n\n{today}",
            row.job_ids().len()
        ),
        TaskKind::Ideas => crate::ideas::prompt(),
        TaskKind::Mail => crate::mail::prompt(db, row).await?,
        TaskKind::Discover => super::discover::prompt(db).await?,
        TaskKind::Reply => crate::mail::reply::prompt(row),
    })
}

// ---------------------------------------------------------------- tools

pub struct TaskContext {
    pub task_id: i64,
    pub kind: TaskKind,
    pub source_id: Option<i64>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct SaveRecipeArgs {
    /// The site's name as people know it ("StepStone").
    name: String,
    recipe: Recipe,
    /// A search term for the check; the plan's first term when left out.
    #[serde(default)]
    test_query: Option<String>,
    /// A place for the check; the plan's first city when left out.
    #[serde(default)]
    test_location: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct BlockedArgs {
    /// Why the site cannot be read, in one or two short sentences in
    /// English for the user.
    reason: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ReportedJob {
    /// The link to the posting itself, not to a list of jobs.
    url: String,
    title: String,
    #[serde(default)]
    company: Option<String>,
    #[serde(default)]
    location: Option<String>,
    /// The full posting text, when you read it (browser searches: always,
    /// because the page may need a login to read again).
    #[serde(default)]
    description: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ReportArgs {
    /// Postings found; an empty list when there were none.
    jobs: Vec<ReportedJob>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Decision {
    job_id: i64,
    /// true: worth scoring; false: skip it.
    keep: bool,
    /// A few words, in English ("intern position", "Java, not Rust").
    reason: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct TriageArgs {
    decisions: Vec<Decision>,
}

pub fn tools(kind: TaskKind) -> Vec<Value> {
    let plan = json!({
        "name": "get_search_plan",
        "description": "What the user searches for: terms, places and words that exclude a listing.",
        "inputSchema": empty_schema(),
    });
    let profile = json!({
        "name": "get_profile",
        "description": "The user's profile: master CV and job preferences.",
        "inputSchema": empty_schema(),
    });
    match kind {
        TaskKind::Learn => vec![
            plan,
            json!({
                "name": "save_source_recipe",
                "description": "Save how Questr reads this site. Questr runs a test search with it right away and answers with the listings it found, or with what went wrong. It is saved only when it finds listings. At most 8 checks.",
                "inputSchema": schema_of::<SaveRecipeArgs>(),
            }),
            json!({
                "name": "report_blocked",
                "description": "Say that this site cannot be read without a browser or a login, or not at all. Then end.",
                "inputSchema": schema_of::<BlockedArgs>(),
            }),
        ],
        TaskKind::Search => vec![
            plan,
            profile,
            json!({
                "name": "report_jobs",
                "description": "Report postings you found. Questr drops ones it knows already and answers how many were new. Call it once or a few times; at most 40 postings in all.",
                "inputSchema": schema_of::<ReportArgs>(),
            }),
        ],
        TaskKind::BrowserSearch => vec![
            plan,
            profile,
            json!({
                "name": "report_jobs",
                "description": "Report postings you found, each with its full text. Questr drops ones it knows already and answers how many were new. Call it once or a few times; at most 40 postings in all.",
                "inputSchema": schema_of::<ReportArgs>(),
            }),
            json!({
                "name": "report_login_needed",
                "description": "Say that the site needs the user to log in (or solve a check) before it shows jobs. Then end. The user logs in on Questr's Browser page and searches again.",
                "inputSchema": schema_of::<BlockedArgs>(),
            }),
        ],
        TaskKind::Triage => vec![
            profile,
            json!({
                "name": "get_listings",
                "description": "The new listings of this task: id, title, company, place, date and the start of the text where known.",
                "inputSchema": empty_schema(),
            }),
            json!({
                "name": "save_triage",
                "description": "Decide listings: keep (Questr reads and scores it) or skip. Call it once with all decisions, or in parts.",
                "inputSchema": schema_of::<TriageArgs>(),
            }),
        ],
        TaskKind::Ideas => crate::ideas::tools(),
        TaskKind::Mail => crate::mail::tools(),
        TaskKind::Discover => super::discover::tools(),
        TaskKind::Reply => crate::mail::reply::tools(),
    }
}

pub async fn call(app: &AppState, ctx: &TaskContext, name: &str, args: Value) -> anyhow::Result<Value> {
    let offered = tools(ctx.kind)
        .iter()
        .any(|t| t.get("name").and_then(Value::as_str) == Some(name));
    if !offered {
        return Ok(tool_text(format!("Unknown tool: {name}"), true));
    }
    if ctx.kind == TaskKind::Ideas {
        return crate::ideas::call(app, ctx.task_id, name, args).await;
    }
    if ctx.kind == TaskKind::Mail {
        return crate::mail::call(app, ctx.task_id, name, args).await;
    }
    if ctx.kind == TaskKind::Reply {
        let Some(row) = task(&app.db, ctx.task_id).await? else {
            return Ok(tool_text("The task no longer exists.", true));
        };
        return crate::mail::reply::call(app, &row, name, args).await;
    }
    if ctx.kind == TaskKind::Discover {
        return super::discover::call(app, ctx.task_id, name, args).await;
    }
    match name {
        "get_search_plan" => {
            let plan = load_plan(&app.db).await?;
            if plan.terms.is_empty() {
                return Ok(tool_text(
                    "The search plan has no terms yet. Use a typical title from the user's profile for tests.",
                    false,
                ));
            }
            Ok(tool_text(serde_json::to_string_pretty(&plan)?, false))
        }
        "get_profile" => {
            let profile = crate::profile::load(&app.db).await?;
            Ok(tool_text(
                serde_json::to_string_pretty(&json!({
                    "masterCv": profile.master_cv,
                    "preferences": profile.preferences,
                }))?,
                false,
            ))
        }
        "save_source_recipe" => save_recipe(app, ctx, args).await,
        "report_blocked" => {
            let a: BlockedArgs = match parse_args(args) {
                Ok(a) => a,
                Err(e) => return Ok(e),
            };
            set_result(&app.db, ctx.task_id, &format!("blocked: {}", a.reason.trim())).await?;
            Ok(tool_text("Noted. End now with a one-line summary.", false))
        }
        "report_login_needed" => {
            let a: BlockedArgs = match parse_args(args) {
                Ok(a) => a,
                Err(e) => return Ok(e),
            };
            set_result(&app.db, ctx.task_id, &format!("login: {}", a.reason.trim())).await?;
            Ok(tool_text("Noted. End now with a one-line summary.", false))
        }
        "report_jobs" => report_jobs(app, ctx, args).await,
        "get_listings" => get_listings(app, ctx).await,
        "save_triage" => save_triage(app, ctx, args).await,
        _ => Ok(tool_text(format!("Unknown tool: {name}"), true)),
    }
}

async fn set_result(db: &SqlitePool, task_id: i64, result: &str) -> anyhow::Result<()> {
    sqlx::query("UPDATE tasks SET result = ? WHERE id = ?")
        .bind(result)
        .bind(task_id)
        .execute(db)
        .await?;
    Ok(())
}

async fn save_recipe(app: &AppState, ctx: &TaskContext, args: Value) -> anyhow::Result<Value> {
    let a: SaveRecipeArgs = match parse_args(args) {
        Ok(a) => a,
        Err(e) => return Ok(e),
    };
    if let Err(message) = a.recipe.validate() {
        return Ok(tool_text(message, true));
    }
    let checks = app.scanner.count_check(ctx.task_id);
    if checks > MAX_CHECKS {
        return Ok(tool_text(
            "No checks left in this task. Call report_blocked with what you found, then end.",
            true,
        ));
    }
    let plan = load_plan(&app.db).await?;
    let query = a
        .test_query
        .or_else(|| plan.terms.first().cloned())
        .unwrap_or_else(|| "Software".into());
    let location = a.test_location.unwrap_or_else(|| {
        plan.places
            .iter()
            .find(|p| !p.remote)
            .map(|p| p.location.clone())
            .unwrap_or_default()
    });
    let mut searches = vec![recipe::Search {
        query,
        location,
        radius_km: 30,
        remote: false,
    }];
    if a.recipe.remote_url.is_some() {
        searches.push(recipe::Search {
            remote: true,
            location: String::new(),
            ..searches[0].clone()
        });
    }
    let client = recipe::Fetcher::new(Some(app.browser.clone()));
    let mut found: Vec<Listing> = Vec::new();
    let mut report = String::new();
    for search in &searches {
        let address = a.recipe.address(search, 0);
        let label = if search.remote { "remote search" } else { "search" };
        match recipe::fetch_page(&client, &a.recipe, &address).await {
            Err(e) if e.needs_person.is_some() => {
                sqlx::query("UPDATE sources SET check_url = ? WHERE id = ?")
                    .bind(&e.needs_person)
                    .bind(ctx.source_id)
                    .execute(&app.db)
                    .await?;
                app.events.send(Event::SourcesChanged);
                return Ok(tool_text(
                    format!(
                        "Check {checks} of {MAX_CHECKS} failed ({label}): {e}\nNothing was saved. Questr asks the user to pass the check in its browser. Call report_blocked saying the site shows a check the user has to pass once, then end; the user learns the site again afterwards."
                    ),
                    true,
                ));
            }
            Err(e) => {
                return Ok(tool_text(
                    format!("Check {checks} of {MAX_CHECKS} failed ({label}): {e}\nNothing was saved."),
                    true,
                ));
            }
            Ok(listings) if listings.is_empty() => {
                return Ok(tool_text(
                    format!(
                        "Check {checks} of {MAX_CHECKS} failed ({label}): {address} gave no listings for \"{}\". Try a broader term with testQuery, or check the address. Nothing was saved.",
                        search.query
                    ),
                    true,
                ));
            }
            Ok(listings) => {
                report.push_str(&format!("\n{label}: {address} → {} listings\n", listings.len()));
                for l in listings.iter().take(6) {
                    report.push_str(&format!(
                        "- {} | {} | {} | remote: {} | {}\n",
                        l.title,
                        l.company.as_deref().unwrap_or("?"),
                        l.location.as_deref().unwrap_or("?"),
                        l.remote.map_or("?".into(), |r| r.to_string()),
                        l.url
                    ));
                }
                found.extend(listings);
            }
        }
    }
    let missing: Vec<&str> = [
        ("company", found.iter().all(|l| l.company.is_none())),
        ("location", found.iter().all(|l| l.location.is_none())),
    ]
    .into_iter()
    .filter(|(_, none)| *none)
    .map(|(name, _)| name)
    .collect();
    sqlx::query("UPDATE sources SET recipe = ?, name = ?, learned_places = ?, check_url = NULL, updated_at = ? WHERE id = ?")
        .bind(serde_json::to_string(&a.recipe)?)
        .bind(a.name.trim())
        .bind(serde_json::to_string(&plan.places)?)
        .bind(now())
        .bind(ctx.source_id)
        .execute(&app.db)
        .await?;
    set_result(&app.db, ctx.task_id, "verified").await?;
    app.events.send(Event::SourcesChanged);
    let hint = if missing.is_empty() || a.recipe.format == recipe::Format::Html {
        String::new()
    } else {
        format!(
            "\nNo listing has a {}; add it to fields if the answer has it.",
            missing.join(" or ")
        )
    };
    let open_one = if client.used_browser() {
        "The site refuses plain requests, so Questr read it in its browser and will do so on every search; curl may not see the listings."
    } else {
        "Open one listing link with curl to make sure it shows the posting."
    };
    Ok(tool_text(
        format!(
            "Saved. Check {checks} of {MAX_CHECKS} passed.{report}{hint}\n{open_one} If the listings fit the search, end with a one-line summary. If not, fix the recipe and save again."
        ),
        false,
    ))
}

async fn report_jobs(app: &AppState, ctx: &TaskContext, args: Value) -> anyhow::Result<Value> {
    let a: ReportArgs = match parse_args(args) {
        Ok(a) => a,
        Err(e) => return Ok(e),
    };
    let row = task(&app.db, ctx.task_id).await?;
    let scan_id = row
        .as_ref()
        .and_then(|r| r.input()["scanId"].as_i64())
        .unwrap_or(0);
    let reported: i64 = sqlx::query_scalar("SELECT COALESCE(SUM(found), 0) FROM scans WHERE id = ?")
        .bind(scan_id)
        .fetch_one(&app.db)
        .await?;
    if reported + a.jobs.len() as i64 > MAX_REPORTED {
        return Ok(tool_text(
            format!(
                "Too many: {reported} reported already, at most {MAX_REPORTED} in all. Report only the best."
            ),
            true,
        ));
    }
    let plan = load_plan(&app.db).await?;
    let (mut new, mut known, mut bad) = (0, 0, 0);
    for job in &a.jobs {
        let url = job.url.trim();
        if !url.starts_with("http") || job.title.trim().is_empty() {
            bad += 1;
            continue;
        }
        let listing = Listing {
            url: url.to_string(),
            title: job.title.trim().to_string(),
            company: job.company.clone().filter(|c| !c.trim().is_empty()),
            location: job.location.clone().filter(|c| !c.trim().is_empty()),
            description: job
                .description
                .as_deref()
                .map(str::trim)
                .filter(|d| d.len() >= 200)
                .map(str::to_string),
            ..Default::default()
        };
        match record_listing(&app.db, ctx.source_id.unwrap_or(0), &listing, &plan).await? {
            Recorded::New(_) => new += 1,
            _ => known += 1,
        }
    }
    sqlx::query("UPDATE scans SET searches = searches + 1, found = found + ?, new = new + ? WHERE id = ?")
        .bind(a.jobs.len() as i64)
        .bind(new)
        .bind(scan_id)
        .execute(&app.db)
        .await?;
    app.events.send(Event::SourcesChanged);
    let bad = if bad > 0 {
        format!(" {bad} had no link or title and were ignored.")
    } else {
        String::new()
    };
    Ok(tool_text(
        format!("{new} new, {known} known already or excluded.{bad}"),
        false,
    ))
}

#[derive(FromRow)]
struct TriageRow {
    url: String,
    title: Option<String>,
    company: Option<String>,
    location: Option<String>,
    posted_at: Option<String>,
    description: Option<String>,
    status: String,
    source: Option<String>,
}

async fn get_listings(app: &AppState, ctx: &TaskContext) -> anyhow::Result<Value> {
    let Some(row) = task(&app.db, ctx.task_id).await? else {
        return Ok(tool_text("The task no longer exists.", true));
    };
    let mut out = Vec::new();
    for id in row.job_ids() {
        let job: Option<TriageRow> = sqlx::query_as(
            "SELECT j.url, j.title, j.company, j.location, j.posted_at, j.description, j.status, s.name AS source
             FROM jobs j LEFT JOIN sources s ON s.id = j.source_id WHERE j.id = ?",
        )
        .bind(id)
        .fetch_optional(&app.db)
        .await?;
        let Some(job) = job.filter(|j| j.status == "triaging") else {
            continue;
        };
        out.push(json!({
            "jobId": id,
            "title": job.title,
            "company": job.company,
            "location": job.location,
            "posted": job.posted_at,
            "source": job.source,
            "url": job.url,
            "text": job.description.map(|d| recipe::snippet(&d, 1200)),
        }));
    }
    if out.is_empty() {
        return Ok(tool_text("No listings are left to decide. End now.", false));
    }
    Ok(tool_text(serde_json::to_string_pretty(&out)?, false))
}

async fn save_triage(app: &AppState, ctx: &TaskContext, args: Value) -> anyhow::Result<Value> {
    let a: TriageArgs = match parse_args(args) {
        Ok(a) => a,
        Err(e) => return Ok(e),
    };
    let Some(row) = task(&app.db, ctx.task_id).await? else {
        return Ok(tool_text("The task no longer exists.", true));
    };
    let ids = row.job_ids();
    let (mut kept, mut skipped, mut unknown) = (0, 0, Vec::new());
    for d in &a.decisions {
        if !ids.contains(&d.job_id) {
            unknown.push(d.job_id);
            continue;
        }
        let reason = d.reason.trim();
        if d.keep {
            let changed = sqlx::query(
                "UPDATE jobs SET status = 'found', updated_at = ? WHERE id = ? AND status = 'triaging'",
            )
            .bind(now())
            .bind(d.job_id)
            .execute(&app.db)
            .await?
            .rows_affected();
            if changed > 0 {
                jobs::create_run(&app.db, d.job_id).await?;
                kept += 1;
            }
        } else {
            let changed = sqlx::query(
                "UPDATE jobs SET status = 'skipped', score_summary = ?, updated_at = ? WHERE id = ? AND status = 'triaging'",
            )
            .bind(format!("Skipped in triage: {reason}"))
            .bind(now())
            .bind(d.job_id)
            .execute(&app.db)
            .await?
            .rows_affected();
            skipped += changed;
        }
        app.events.job_changed(d.job_id);
    }
    if kept > 0 {
        app.pipeline.wake();
    }
    let open = open_jobs(&app.db, &ids).await?;
    let mut text = format!("Saved: {kept} kept, {skipped} skipped.");
    if !unknown.is_empty() {
        text.push_str(&format!(" Not part of this task: {unknown:?}."));
    }
    if open.is_empty() {
        text.push_str(" All listings are decided. End with a one-line summary.");
    } else {
        text.push_str(&format!(" Still open: {open:?}."));
    }
    Ok(tool_text(text, false))
}

async fn open_jobs(db: &SqlitePool, ids: &[i64]) -> anyhow::Result<Vec<i64>> {
    let mut open = Vec::new();
    for id in ids {
        let triaging: bool =
            sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM jobs WHERE id = ? AND status = 'triaging')")
                .bind(id)
                .fetch_one(db)
                .await?;
        if triaging {
            open.push(*id);
        }
    }
    Ok(open)
}

// ---------------------------------------------------------------- the end

/// What a finished (or cancelled) task leaves behind. Returns the task's
/// final status and error.
pub async fn finish(
    db: &SqlitePool,
    row: &TaskRow,
    outcome: anyhow::Result<TurnEnd>,
) -> anyhow::Result<(&'static str, Option<String>)> {
    let kind = TaskKind::parse(&row.kind);
    // The result as it is now: tools may have set it during the turn.
    let current = task(db, row.id).await?;
    let result = current
        .as_ref()
        .and_then(|t| t.result.clone())
        .unwrap_or_default();
    let (mut status, mut error) = match &outcome {
        Ok(TurnEnd::Completed) => ("done", None),
        Ok(TurnEnd::Cancelled) => ("cancelled", None),
        Err(e) => ("failed", Some(format!("{e:#}"))),
    };
    match kind {
        Some(TaskKind::Learn) => {
            let Some(source_id) = row.source_id else {
                return Ok((status, error));
            };
            let verified = result == "verified";
            if verified && status == "done" {
                sqlx::query(
                    "UPDATE sources SET status = 'active', status_detail = NULL, next_scan_at = ?, updated_at = ? WHERE id = ?",
                )
                .bind(now())
                .bind(now())
                .bind(source_id)
                .execute(db)
                .await?;
            } else {
                let detail = if let Some(reason) = result.strip_prefix("blocked: ") {
                    reason.to_string()
                } else if status == "cancelled" {
                    "Learning was stopped.".to_string()
                } else if let Some(e) = &error {
                    e.clone()
                } else {
                    "The agent found no way to read this site. Its log says what it tried.".to_string()
                };
                if status == "done" && !verified {
                    status = "failed";
                    error = Some(detail.clone());
                }
                // A source that worked before keeps its old recipe and stays active.
                let had_recipe = source(db, source_id).await?.and_then(|s| s.recipe).is_some();
                let (new_status, detail) = if had_recipe {
                    (
                        SourceStatus::Active,
                        format!("Learning again did not work: {detail}"),
                    )
                } else {
                    (SourceStatus::Failed, detail)
                };
                sqlx::query("UPDATE sources SET status = ?, status_detail = ?, updated_at = ? WHERE id = ?")
                    .bind(new_status.as_str())
                    .bind(&detail)
                    .bind(now())
                    .bind(source_id)
                    .execute(db)
                    .await?;
            }
        }
        Some(kind @ (TaskKind::Search | TaskKind::BrowserSearch)) => {
            let scan_id = row.input()["scanId"].as_i64().unwrap_or(0);
            if kind == TaskKind::BrowserSearch
                && let Some(source_id) = row.source_id
            {
                // The source says what it needs; a good search clears it.
                let detail = result.strip_prefix("login: ").map(|reason| {
                    format!("Needs your login: {reason} Log in on the Browser page, then search again.")
                });
                if let Some(d) = &detail {
                    status = "failed";
                    error = Some(d.clone());
                }
                sqlx::query("UPDATE sources SET status_detail = ?, updated_at = ? WHERE id = ?")
                    .bind(&detail)
                    .bind(now())
                    .bind(source_id)
                    .execute(db)
                    .await?;
            }
            let reported: i64 =
                sqlx::query_scalar("SELECT COALESCE(SUM(searches), 0) FROM scans WHERE id = ?")
                    .bind(scan_id)
                    .fetch_one(db)
                    .await?;
            if status == "done" && reported == 0 {
                status = "failed";
                error = Some("The agent ended without reporting any postings.".into());
            }
            let (new,): (i64,) = sqlx::query_as("SELECT COALESCE(SUM(new), 0) FROM scans WHERE id = ?")
                .bind(scan_id)
                .fetch_one(db)
                .await?;
            sqlx::query("UPDATE scans SET status = ?, error = ?, finished_at = ? WHERE id = ?")
                .bind(if status == "done" { "done" } else { "failed" })
                .bind(&error)
                .bind(now())
                .bind(scan_id)
                .execute(db)
                .await?;
            sqlx::query("UPDATE tasks SET result = ? WHERE id = ?")
                .bind(format!("{new} new"))
                .bind(row.id)
                .execute(db)
                .await?;
        }
        Some(TaskKind::Triage) => {
            let ids = row.job_ids();
            let open = open_jobs(db, &ids).await?;
            // Undecided listings wait for the next triage.
            for id in &open {
                sqlx::query("UPDATE jobs SET status = 'new' WHERE id = ? AND status = 'triaging'")
                    .bind(id)
                    .execute(db)
                    .await?;
            }
            if status == "done" && !open.is_empty() {
                status = "failed";
                error = Some(format!(
                    "{} listings were not decided; they wait for the next triage.",
                    open.len()
                ));
            }
            let counts: (i64, i64) = sqlx::query_as(
                "SELECT COALESCE(SUM(status NOT IN ('new', 'skipped')), 0), COALESCE(SUM(status = 'skipped'), 0)
                 FROM jobs WHERE id IN (SELECT value FROM json_each(?))",
            )
            .bind(serde_json::to_string(&ids)?)
            .fetch_one(db)
            .await?;
            sqlx::query("UPDATE tasks SET result = ? WHERE id = ?")
                .bind(format!("{} kept, {} skipped", counts.0, counts.1))
                .bind(row.id)
                .execute(db)
                .await?;
        }
        Some(TaskKind::Mail) => crate::mail::finish(db, row, &mut status, &mut error).await?,
        Some(TaskKind::Discover) => super::discover::finish(db, row, &mut status, &mut error).await?,
        Some(TaskKind::Reply) => crate::mail::reply::finish(db, row, &mut status, &mut error).await?,
        Some(TaskKind::Ideas) if status == "done" && result.is_empty() => {
            status = "failed";
            error = Some("The agent ended without saving a review.".into());
        }
        Some(TaskKind::Ideas) | None => {}
    }
    Ok((status, error))
}
