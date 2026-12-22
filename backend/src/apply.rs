//! Applying: the agent fills in the application form in the shared Chrome.
//!
//! - The user starts it on a job ("Apply with Questr"). That click approves
//!   the whole package: the job, the cover letter, the CV and the facts in
//!   the profile. "Fill in only" leaves the submit button to the user.
//! - The apply step gets Playwright MCP (attached to the shared Chrome) and
//!   the tools here: the package with files to upload, saved answers, notes
//!   per site, checkpoints, questions to the user and the result.
//! - `ask_user` waits until the user answers in the web UI (a login in the
//!   live view, a captcha, a missing fact), up to the "waiting tab" time.
//! - A job is never sent twice: a job marked applied cannot be started
//!   again, and a step reports its result once.

use std::collections::HashMap;
use std::path::{Path as FsPath, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use axum::Json;
use axum::extract::{Path, State};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::SqlitePool;
use tokio::sync::oneshot;
use ts_rs::TS;

use crate::AppState;
use crate::db::now;
use crate::documents::DocumentKind;
use crate::error::{ApiError, ApiResult};
use crate::events::Event;
use crate::format::{self, ApplicationFormat};
use crate::jobs::{self, RunView, StepKind};
use crate::mcp::{empty_schema, parse_args, schema_of, tool_text};
use crate::profile;
use crate::settings::{self, ApprovalMode};

/// A checkpoint is fresh for this long; `ask_user` for a login or captcha
/// needs a fresh one (or nothing filled in yet).
const CHECKPOINT_FRESH_SECS: i64 = 10 * 60;

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum ApplyMode {
    /// Fill in the form and submit it.
    Submit,
    /// Fill in the form; the user checks and submits it in the live view.
    FillOnly,
}

impl ApplyMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Submit => "submit",
            Self::FillOnly => "fill_only",
        }
    }

    pub fn parse(s: &str) -> Self {
        if s == "submit" {
            Self::Submit
        } else {
            Self::FillOnly
        }
    }
}

#[derive(Serialize, Deserialize, TS, JsonSchema, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum Outcome {
    /// The site confirmed the application.
    Submitted,
    /// Submit was clicked, but there was no clear confirmation.
    MaybeSubmitted,
    /// The form is filled in and left for the user to submit.
    Filled,
    /// Applying here does not work (posting gone, email only without a
    /// mailbox, the user cancelled, ...). Nothing was sent.
    NotPossible,
}

impl Outcome {
    fn as_str(self) -> &'static str {
        match self {
            Self::Submitted => "submitted",
            Self::MaybeSubmitted => "maybe_submitted",
            Self::Filled => "filled",
            Self::NotPossible => "not_possible",
        }
    }

    fn parse(s: &str) -> Self {
        match s {
            "submitted" => Self::Submitted,
            "maybe_submitted" => Self::MaybeSubmitted,
            "filled" => Self::Filled,
            _ => Self::NotPossible,
        }
    }

    fn sent(self) -> bool {
        matches!(self, Self::Submitted | Self::MaybeSubmitted)
    }
}

#[derive(Serialize, TS, Clone, Debug)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ApplicationInfo {
    pub id: i64,
    pub outcome: Outcome,
    pub details: String,
    pub url: Option<String>,
    pub created_at: i64,
}

pub async fn applications_of(db: &SqlitePool, job_id: i64) -> anyhow::Result<Vec<ApplicationInfo>> {
    let rows: Vec<(i64, String, String, Option<String>, i64)> = sqlx::query_as(
        "SELECT id, outcome, details, url, created_at FROM applications WHERE job_id = ? ORDER BY id DESC",
    )
    .bind(job_id)
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, outcome, details, url, created_at)| ApplicationInfo {
            id,
            outcome: Outcome::parse(&outcome),
            details,
            url,
            created_at,
        })
        .collect())
}

// ---------------------------------------------------------------- starting

#[derive(Deserialize, TS)]
#[ts(export)]
pub struct ApplyRequest {
    pub mode: ApplyMode,
}

/// Starts applying to a job. Writes cover letter and CV first if the job
/// has none yet.
pub async fn start(
    State(app): State<AppState>,
    Path(job_id): Path<i64>,
    Json(req): Json<ApplyRequest>,
) -> ApiResult<Json<RunView>> {
    let job: Option<(Option<String>, String)> =
        sqlx::query_as("SELECT description, status FROM jobs WHERE id = ?")
            .bind(job_id)
            .fetch_optional(&app.db)
            .await?;
    let Some((description, status)) = job else {
        return Err(ApiError::not_found("No such job."));
    };
    if description.is_none() {
        return Err(ApiError::bad_request("Score this job first."));
    }
    if status == "applied" {
        return Err(ApiError::bad_request(
            "This job is marked as applied. Reopen it first if you really want to apply again.",
        ));
    }
    if let Some(dup) = jobs::applied_duplicate(&app.db, job_id).await? {
        return Err(ApiError::bad_request(format!(
            "You already applied to this job under another address (\"{}\"). Reopen that one first if you really want to apply again.",
            dup.title.as_deref().unwrap_or("untitled"),
        )));
    }
    let active: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM runs WHERE job_id = ? AND status IN ('queued', 'running'))",
    )
    .bind(job_id)
    .fetch_one(&app.db)
    .await?;
    if active {
        return Err(ApiError::bad_request("This job already has a pipeline running."));
    }
    let run_id = queue(&app.db, job_id, req.mode).await?;
    sqlx::query("UPDATE jobs SET approval = 'approved' WHERE id = ? AND approval = 'waiting'")
        .bind(job_id)
        .execute(&app.db)
        .await?;
    app.events.job_changed(job_id);
    app.pipeline.wake();
    jobs::run(&app.db, run_id)
        .await?
        .map(Json)
        .ok_or_else(|| ApiError::not_found("No such run."))
}

/// Queues an application, with cover letter and CV first if the job has
/// none yet. Only ever on the user's click: Questr does not apply by itself.
pub async fn queue(db: &SqlitePool, job_id: i64, mode: ApplyMode) -> anyhow::Result<i64> {
    let approvals = settings::load(db).await?.approvals;
    let mode = if approvals.submit_applications == ApprovalMode::Never {
        ApplyMode::FillOnly
    } else {
        mode
    };
    let mut kinds = vec![StepKind::Apply];
    kinds.extend(missing_documents(db, job_id).await?);
    let run_id = jobs::create_run_with(db, job_id, &kinds, None).await?;
    sqlx::query("UPDATE runs SET apply_mode = ? WHERE id = ?")
        .bind(mode.as_str())
        .bind(run_id)
        .execute(db)
        .await?;
    Ok(run_id)
}

/// Check the latest document, including its format. A previous letter must
/// not satisfy a request for a short response, or vice versa.
pub async fn missing_documents(db: &SqlitePool, job_id: i64) -> anyhow::Result<Vec<StepKind>> {
    let (description, response, has_cv): (Option<String>, Option<String>, bool) = sqlx::query_as(
        "SELECT description,
                (SELECT data FROM documents WHERE job_id = j.id AND kind = 'cover_letter' ORDER BY version DESC LIMIT 1),
                EXISTS (SELECT 1 FROM documents WHERE job_id = j.id AND kind = 'cv')
         FROM jobs j WHERE j.id = ?",
    )
    .bind(job_id)
    .fetch_one(db)
    .await?;
    let description = description.as_deref().unwrap_or_default();
    let format = format::detect(description);
    let mut kinds = Vec::new();
    if format != ApplicationFormat::CvOnly
        && response
            .as_deref()
            .and_then(|d| response_text(format, description, d))
            .is_none()
    {
        kinds.push(StepKind::CoverLetter);
    }
    if !has_cv {
        kinds.push(StepKind::Cv);
    }
    Ok(kinds)
}

pub(crate) fn response_text(format: ApplicationFormat, description: &str, data: &str) -> Option<String> {
    match format {
        ApplicationFormat::Letter => cover_letter_text(data),
        ApplicationFormat::ShortAnswer => {
            let v: Value = serde_json::from_str(data).ok()?;
            let text = v["answer"].as_str()?.trim();
            format::validate_answer(description, text).ok()?;
            Some(text.to_owned())
        }
        ApplicationFormat::CvOnly => None,
    }
}

pub async fn mode_of_step(db: &SqlitePool, step_id: i64) -> anyhow::Result<ApplyMode> {
    let mode: Option<String> =
        sqlx::query_scalar("SELECT r.apply_mode FROM steps s JOIN runs r ON r.id = s.run_id WHERE s.id = ?")
            .bind(step_id)
            .fetch_one(db)
            .await?;
    Ok(mode
        .as_deref()
        .map(ApplyMode::parse)
        .unwrap_or(ApplyMode::FillOnly))
}

/// The prompt that starts an apply step.
pub async fn prompt(db: &SqlitePool, step_id: i64, url: &str) -> anyhow::Result<String> {
    let mode = mode_of_step(db, step_id).await?;
    Ok(match mode {
        ApplyMode::Submit => format!(
            "Apply to the job at {url}. The user approved the package: fill in the application form and submit it."
        ),
        ApplyMode::FillOnly => format!(
            "Fill in the application form for the job at {url}, but do not submit it: the user checks and submits it."
        ),
    })
}

/// An apply step is done when it reported its result.
pub async fn has_result(db: &SqlitePool, step_id: i64) -> anyhow::Result<bool> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM applications WHERE step_id = ?)")
            .bind(step_id)
            .fetch_one(db)
            .await?,
    )
}

/// The folder for files of one step (uploads, screenshots). Playwright MCP
/// may only read files from here.
pub fn step_dir(data_dir: &FsPath, step_id: i64) -> PathBuf {
    data_dir.join("work").join(format!("step-{step_id}"))
}

// ---------------------------------------------------------------- requests

/// What the user replied to a request.
pub enum Reply {
    Done(Option<String>),
    Cancel,
}

/// Steps that wait for the user, by request id.
#[derive(Default)]
pub struct Requests {
    waiters: Mutex<HashMap<i64, oneshot::Sender<Reply>>>,
}

impl Requests {
    fn wait(&self, id: i64) -> oneshot::Receiver<Reply> {
        let (tx, rx) = oneshot::channel();
        self.waiters.lock().unwrap().insert(id, tx);
        rx
    }

    fn answer(&self, id: i64, reply: Reply) -> bool {
        match self.waiters.lock().unwrap().remove(&id) {
            Some(tx) => tx.send(reply).is_ok(),
            None => false,
        }
    }

    /// Ends the open requests of a step that finished.
    pub async fn close_for_step(&self, db: &SqlitePool, step_id: i64) {
        let ids: Vec<i64> = sqlx::query_scalar(
            "UPDATE requests SET status = 'cancelled', answered_at = ? WHERE step_id = ? AND status = 'open'
             RETURNING id",
        )
        .bind(now())
        .bind(step_id)
        .fetch_all(db)
        .await
        .unwrap_or_default();
        let mut waiters = self.waiters.lock().unwrap();
        for id in ids {
            waiters.remove(&id);
        }
    }

    /// After a restart nobody waits for old requests.
    pub async fn expire_all(db: &SqlitePool) -> anyhow::Result<()> {
        sqlx::query("UPDATE requests SET status = 'expired', answered_at = ? WHERE status = 'open'")
            .bind(now())
            .execute(db)
            .await?;
        Ok(())
    }
}

#[derive(Serialize, Deserialize, TS, JsonSchema, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum RequestKind {
    /// The site needs the user to log in (or register).
    Login,
    /// A captcha or a "are you human" check.
    Captcha,
    /// A fact that is not in the profile or the saved answers.
    Question,
    /// The user should look at the form, for example to submit it.
    Check,
}

impl RequestKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Login => "login",
            Self::Captcha => "captcha",
            Self::Question => "question",
            Self::Check => "check",
        }
    }

    fn parse(s: &str) -> Self {
        match s {
            "login" => Self::Login,
            "captcha" => Self::Captcha,
            "question" => Self::Question,
            _ => Self::Check,
        }
    }
}

#[derive(Serialize, TS, Clone, Debug)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct UserRequest {
    pub id: i64,
    pub step_id: i64,
    pub job_id: i64,
    pub job_title: Option<String>,
    pub company: Option<String>,
    pub kind: RequestKind,
    pub message: String,
    pub target_id: Option<String>,
    pub url: Option<String>,
    pub created_at: i64,
    /// When the step stops waiting.
    pub expires_at: i64,
    /// For a question: save the answer for later forms (the agent's
    /// suggestion until the user answers).
    pub remember: bool,
}

pub async fn open_requests(db: &SqlitePool) -> anyhow::Result<Vec<UserRequest>> {
    let wait = settings::load(db).await?.waiting_tab_minutes as i64 * 60;
    #[allow(clippy::type_complexity)]
    let rows: Vec<(i64, i64, i64, Option<String>, Option<String>, String, String, Option<String>, Option<String>, i64, bool)> =
        sqlx::query_as(
            "SELECT r.id, r.step_id, r.job_id, j.title, j.company, r.kind, r.message, r.target_id, r.url, r.created_at,
                    r.remember
             FROM requests r JOIN jobs j ON j.id = r.job_id WHERE r.status = 'open' ORDER BY r.id",
        )
        .fetch_all(db)
        .await?;
    Ok(rows
        .into_iter()
        .map(
            |(
                id,
                step_id,
                job_id,
                job_title,
                company,
                kind,
                message,
                target_id,
                url,
                created_at,
                remember,
            )| {
                UserRequest {
                    id,
                    step_id,
                    job_id,
                    job_title,
                    company,
                    kind: RequestKind::parse(&kind),
                    message,
                    target_id,
                    url,
                    created_at,
                    expires_at: created_at + wait,
                    remember,
                }
            },
        )
        .collect())
}

pub async fn list_requests(State(app): State<AppState>) -> ApiResult<Json<Vec<UserRequest>>> {
    Ok(Json(open_requests(&app.db).await?))
}

#[derive(Deserialize, TS)]
#[ts(export)]
pub struct AnswerRequest {
    /// The answer to a question, or a short note ("logged in").
    #[ts(optional)]
    pub text: Option<String>,
    /// Stop the application instead.
    #[serde(default)]
    #[ts(optional)]
    pub cancel: Option<bool>,
    /// For a question: save the answer for later forms.
    #[serde(default)]
    #[ts(optional)]
    pub remember: Option<bool>,
}

pub async fn answer(
    State(app): State<AppState>,
    Path(id): Path<i64>,
    Json(req): Json<AnswerRequest>,
) -> ApiResult<Json<Value>> {
    let row: Option<(String, String, i64)> =
        sqlx::query_as("SELECT kind, status, job_id FROM requests WHERE id = ?")
            .bind(id)
            .fetch_optional(&app.db)
            .await?;
    let Some((kind, status, job_id)) = row else {
        return Err(ApiError::not_found("No such request."));
    };
    if status != "open" {
        return Err(ApiError::bad_request("The agent no longer waits for this."));
    }
    let cancel = req.cancel.unwrap_or(false);
    let text = req.text.map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
    if !cancel && RequestKind::parse(&kind) == RequestKind::Question && text.is_none() {
        return Err(ApiError::bad_request("Type an answer first."));
    }
    sqlx::query(
        "UPDATE requests SET status = ?, answer = ?, answered_at = ?, remember = COALESCE(?, remember) WHERE id = ?",
    )
    .bind(if cancel { "cancelled" } else { "answered" })
    .bind(&text)
    .bind(now())
    .bind(req.remember)
    .bind(id)
        .execute(&app.db)
        .await?;
    let delivered = app
        .requests
        .answer(id, if cancel { Reply::Cancel } else { Reply::Done(text) });
    app.events.send(Event::RequestsChanged);
    app.events.job_changed(job_id);
    Ok(Json(json!({ "ok": delivered })))
}

// ---------------------------------------------------------------- saved answers

#[derive(Serialize, Deserialize, TS, Clone, Debug)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SavedAnswer {
    pub id: i64,
    pub question: String,
    pub answer: String,
    pub updated_at: i64,
}

async fn saved_answers(db: &SqlitePool) -> anyhow::Result<Vec<SavedAnswer>> {
    let rows: Vec<(i64, String, String, i64)> =
        sqlx::query_as("SELECT id, question, answer, updated_at FROM answers ORDER BY question")
            .fetch_all(db)
            .await?;
    Ok(rows
        .into_iter()
        .map(|(id, question, answer, updated_at)| SavedAnswer {
            id,
            question,
            answer,
            updated_at,
        })
        .collect())
}

pub async fn list_answers(State(app): State<AppState>) -> ApiResult<Json<Vec<SavedAnswer>>> {
    Ok(Json(saved_answers(&app.db).await?))
}

#[derive(Deserialize, TS)]
#[ts(export)]
pub struct AnswerUpdate {
    pub answer: String,
}

pub async fn update_answer(
    State(app): State<AppState>,
    Path(id): Path<i64>,
    Json(req): Json<AnswerUpdate>,
) -> ApiResult<Json<Vec<SavedAnswer>>> {
    let answer = req.answer.trim();
    if answer.is_empty() {
        return Err(ApiError::bad_request("The answer is empty. Delete it instead."));
    }
    sqlx::query("UPDATE answers SET answer = ?, updated_at = ? WHERE id = ?")
        .bind(answer)
        .bind(now())
        .bind(id)
        .execute(&app.db)
        .await?;
    Ok(Json(saved_answers(&app.db).await?))
}

pub async fn delete_answer(
    State(app): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Json<Vec<SavedAnswer>>> {
    sqlx::query("DELETE FROM answers WHERE id = ?")
        .bind(id)
        .execute(&app.db)
        .await?;
    Ok(Json(saved_answers(&app.db).await?))
}

async fn save_answer(db: &SqlitePool, question: &str, answer: &str) -> anyhow::Result<()> {
    sqlx::query(
        "INSERT INTO answers (question, answer, created_at, updated_at) VALUES (?1, ?2, ?3, ?3)
         ON CONFLICT (question) DO UPDATE SET answer = excluded.answer, updated_at = excluded.updated_at",
    )
    .bind(question)
    .bind(answer)
    .bind(now())
    .execute(db)
    .await?;
    Ok(())
}

// ---------------------------------------------------------------- MCP tools

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct HostArgs {
    /// The site's host name, for example "jobs.example.com".
    host: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SiteNoteArgs {
    /// The site's host name, for example "jobs.example.com".
    host: String,
    /// One short finding that helps next time, for example "asks for a
    /// login when you click Apply" or "the CV upload accepts PDF only".
    note: String,
}

#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct FilledField {
    /// The field's label as the form shows it.
    label: String,
    /// The value you entered or chose.
    value: String,
}

#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ProgressArgs {
    /// The address of the form page you are on.
    url: String,
    /// Which page or section of the form, for example "2 of 4: Experience".
    #[serde(default)]
    form_page: Option<String>,
    /// Every field filled in so far, on all pages.
    fields: Vec<FilledField>,
    /// Files uploaded so far (file names).
    #[serde(default)]
    uploaded: Vec<String>,
    /// What comes next, for whoever continues.
    #[serde(default)]
    next: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct AskArgs {
    kind: RequestKind,
    /// What the user should do or answer, in one or two short sentences in
    /// English. For a question: the question as the form asks it.
    message: String,
    /// The address of the page the user should look at, if any.
    #[serde(default)]
    url: Option<String>,
    /// For a question: also save the answer for later forms. True for
    /// anything the user would answer the same way for other jobs (salary
    /// expectation, notice period, start date, weekly hours, work permit,
    /// postal code); false only for questions about this one company.
    #[serde(default)]
    save_answer: Option<bool>,
    /// True if you have not filled in anything yet. Otherwise call
    /// save_progress first.
    #[serde(default)]
    nothing_filled_yet: Option<bool>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ResultArgs {
    outcome: Outcome,
    /// What happened, in one to three sentences in English. For a sent
    /// application: what the confirmation said. Otherwise: why not.
    details: String,
    /// The address of the confirmation page, if any.
    #[serde(default)]
    url: Option<String>,
    /// For an application by email: the thread_id of the sent mail or the
    /// draft, so Questr finds the employer's reply.
    #[serde(default)]
    email_thread_id: Option<String>,
}

pub fn tools() -> Vec<Value> {
    vec![
        json!({
            "name": "get_application",
            "description": "Start here. The package for this application: the mode (submit or fill only), the job, the applicationFormat, the files to upload (absolute paths), any shortAnswer or coverLetterText, the user's saved answers to form questions, notes about the job's site, the last checkpoint and earlier attempts.",
            "inputSchema": empty_schema(),
        }),
        json!({
            "name": "get_site_notes",
            "description": "What earlier runs learned about a site. Use it when the application moves to another site (for example the company's applicant tracking system).",
            "inputSchema": schema_of::<HostArgs>(),
        }),
        json!({
            "name": "add_site_note",
            "description": "Save one finding about a site that helps the next application there.",
            "inputSchema": schema_of::<SiteNoteArgs>(),
        }),
        json!({
            "name": "inspect_form",
            "description": "Check visible fields for validation errors and busy indicators in your application tab. Use the exact current HTTPS URL. Main document only. Positions start at 1. No field values. Hints do not establish that a check is required or that submission is safe.",
            "inputSchema": {"type":"object","properties":{"url":{"type":"string"}},"required":["url"],"additionalProperties":false},
        }),
        json!({
            "name": "save_progress",
            "description": "Save a checkpoint: call it after each page of the form and before ask_user. If the step is interrupted, the next one continues from here.",
            "inputSchema": schema_of::<ProgressArgs>(),
        }),
        json!({
            "name": "ask_user",
            "description": "Ask the user and wait for the reply (it can take many minutes): a login, a captcha, a fact that is not in the profile or the saved answers, or a check of the filled-in form. The user sees the browser live. Returns the reply, or tells you to stop.",
            "inputSchema": schema_of::<AskArgs>(),
        }),
        json!({
            "name": "report_result",
            "description": "Report how the application ended. Call it exactly once, last. A submitted application marks the job as applied.",
            "inputSchema": schema_of::<ResultArgs>(),
        }),
    ]
}

pub fn is_tool(name: &str) -> bool {
    tools()
        .iter()
        .any(|t| t.get("name").and_then(Value::as_str) == Some(name))
}

pub async fn call(
    app: &AppState,
    step_id: i64,
    job_id: i64,
    token: &str,
    name: &str,
    args: Value,
) -> anyhow::Result<Value> {
    match name {
        "get_application" => get_application(app, step_id, job_id).await,
        "get_site_notes" => {
            let a: HostArgs = match parse_args(args) {
                Ok(a) => a,
                Err(e) => return Ok(e),
            };
            let notes = site_notes(&app.db, &normalize_host(&a.host)).await?;
            Ok(tool_text(
                if notes.is_empty() {
                    "No notes about this site yet.".to_string()
                } else {
                    notes.join("\n")
                },
                false,
            ))
        }
        "add_site_note" => add_site_note(app, args).await,
        "save_progress" => save_progress(app, step_id, job_id, args).await,
        "inspect_form" => {
            let url = args["url"].as_str().unwrap_or_default();
            Ok(match app.browser.inspect_form(token, url).await {
                Some(status) => tool_text(status.to_string(), false),
                None => tool_text(
                    "No unique matching application page. Check the current tab and visible form with Playwright.",
                    true,
                ),
            })
        }
        "ask_user" => ask_user(app, step_id, job_id, token, args).await,
        "report_result" => report_result(app, step_id, job_id, args).await,
        _ => Ok(tool_text(format!("Unknown tool: {name}"), true)),
    }
}

async fn get_application(app: &AppState, step_id: i64, job_id: i64) -> anyhow::Result<Value> {
    crate::sources::bundesagentur::fill_details(&app.db, job_id).await?;
    let Some(detail) = jobs::job_detail(&app.db, job_id).await? else {
        return Ok(tool_text("The job no longer exists. Stop.", true));
    };
    let job = &detail.job;
    if job.status == "applied" {
        let sent_here: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM applications WHERE step_id = ? AND outcome IN ('submitted', 'maybe_submitted'))",
        )
        .bind(step_id)
        .fetch_one(&app.db)
        .await?;
        if !sent_here {
            return Ok(tool_text(
                "The user already applied to this job. Do not apply again: call report_result with not_possible and stop.",
                true,
            ));
        }
    } else if jobs::applied_duplicate(&app.db, job_id).await?.is_some() {
        return Ok(tool_text(
            "The user already applied to this same job under another address. Do not apply again: call report_result with not_possible and stop.",
            true,
        ));
    }
    let mode = mode_of_step(&app.db, step_id).await?;
    let profile = profile::load(&app.db).await?;
    let dir = step_dir(&app.config.data_dir, step_id);
    std::fs::create_dir_all(&dir)?;
    let german = detail.language.as_deref() == Some("de");
    let name = file_name_part(&profile.name);

    let mut files = serde_json::Map::new();
    let format = detail.application_format;
    let mut letter_text = None;
    let mut short_answer = None;
    for kind in [DocumentKind::Cv, DocumentKind::CoverLetter] {
        if kind == DocumentKind::CoverLetter && format == ApplicationFormat::CvOnly {
            continue;
        }
        let row: Option<(Vec<u8>, String)> = sqlx::query_as(
            "SELECT pdf, data FROM documents WHERE job_id = ? AND kind = ? ORDER BY version DESC LIMIT 1",
        )
        .bind(job_id)
        .bind(kind.as_str())
        .fetch_optional(&app.db)
        .await?;
        let Some((pdf, data)) = row else { continue };
        if kind == DocumentKind::CoverLetter {
            let text = response_text(format, detail.description.as_deref().unwrap_or_default(), &data);
            if format == ApplicationFormat::ShortAnswer {
                // The PDF is a preview only. Never expose it as an attachment.
                short_answer = text;
                continue;
            }
            if text.is_none() {
                continue;
            }
            letter_text = text;
        }
        let base = match (kind, german) {
            (DocumentKind::Cv, true) => "Lebenslauf",
            (DocumentKind::Cv, false) => "CV",
            (DocumentKind::CoverLetter, true) => "Anschreiben",
            (DocumentKind::CoverLetter, false) => "Cover_letter",
        };
        let file = if name.is_empty() {
            format!("{base}.pdf")
        } else {
            format!("{base}_{name}.pdf")
        };
        let path = dir.join(&file);
        std::fs::write(&path, pdf)?;
        files.insert(
            match kind {
                DocumentKind::Cv => "cv".to_string(),
                DocumentKind::CoverLetter => "coverLetter".to_string(),
            },
            json!(path.display().to_string()),
        );
    }
    if (format == ApplicationFormat::ShortAnswer && short_answer.is_none())
        || (format == ApplicationFormat::Letter && letter_text.is_none())
    {
        return Ok(tool_text(
            "Missing or incompatible application response. Do not apply. Report not_possible and ask the user to regenerate the documents.",
            true,
        ));
    }
    if !files.contains_key("cv") {
        return Ok(tool_text(
            "There is no CV for this job yet. Stop; report_result with not_possible and say so.",
            true,
        ));
    }

    // Keep restricted packages small even when a generic form offers
    // optional upload slots.
    let available_extras = if format == ApplicationFormat::Letter {
        crate::extras::load_all(&app.db).await?
    } else {
        Vec::new()
    };
    let mut extras = Vec::new();
    let mut used: Vec<String> = Vec::new();
    for (i, extra) in available_extras.into_iter().enumerate() {
        // Forms reject long names (one refused 55 characters): keep whole
        // words up to 32.
        let mut base = shorten_name(&file_name_part(&extra.label), 32);
        if base.is_empty() {
            base = format!("Document_{}", i + 1);
        }
        if used.contains(&base) {
            base = format!("{base}_{}", i + 1);
        }
        used.push(base.clone());
        let path = dir.join(format!("{base}.pdf"));
        std::fs::write(&path, &extra.pdf)?;
        let mut entry = json!({
            "label": extra.label,
            "path": path.display().to_string(),
            "sizeKb": extra.pdf.len().div_ceil(1024),
        });
        // Many forms take at most 2 MB a file: the smaller copy the user
        // approved, or a note that there is none.
        if let Some(small) = &extra.small {
            let small_path = dir.join(format!("{base}_small.pdf"));
            std::fs::write(&small_path, small)?;
            entry["smallPath"] = json!(small_path.display().to_string());
            entry["smallSizeKb"] = json!(small.len().div_ceil(1024));
        } else if extra.pdf.len() > crate::extras::FORM_LIMIT_BYTES {
            entry["noSmallCopy"] = json!(true);
        }
        extras.push(entry);
    }
    let extras_advice = if format != ApplicationFormat::Letter {
        "Upload only the CV. For short_answer, paste shortAnswer in the requested field or email body. If the form requires additional attachments or cannot accept the requested answer, ask the user before submitting."
    } else if extras.is_empty() {
        "The user has no extra documents (references, certificates, transcripts). If the form requires one, ask_user with kind question: the user can upload it on the Profile page; then call get_application again."
    } else {
        "files.extra are the user's references, certificates and transcripts. Add every one wherever the form takes more files (a field for other documents, certificates or attachments, or a multi-file upload field), and attach them to an application by email. Leave them out only when there is no place for them. One with noSmallCopy is above 2 MB and the user has approved no smaller copy: if a form refuses it as too large, leave it out, finish the application, and name it in the report's details."
    };
    if !extras.is_empty() {
        files.insert("extra".to_string(), json!(extras));
    }

    let host = normalize_host(&job.url);
    let notes = site_notes(&app.db, &host).await?;
    let answers: Vec<Value> = saved_answers(&app.db)
        .await?
        .into_iter()
        .map(|a| json!({ "question": a.question, "answer": a.answer }))
        .collect();
    let progress: Option<String> = sqlx::query_scalar("SELECT data FROM apply_progress WHERE job_id = ?")
        .bind(job_id)
        .fetch_optional(&app.db)
        .await?;
    let attempts: Vec<Value> = applications_of(&app.db, job_id)
        .await?
        .into_iter()
        .map(|a| json!({ "outcome": a.outcome, "details": a.details }))
        .collect();

    let sender = crate::mail::sender(&app.db).await?.advice();
    let email = match crate::mail::access_for_apply(&app.db, step_id).await? {
        crate::mail::MailAccess::Send => format!("If the posting takes applications only by email: send one with mail_send (see your instructions), then report submitted with its thread_id as email_thread_id. {sender}"),
        crate::mail::MailAccess::Drafts => format!("If the posting takes applications only by email: save it as a draft with mail_draft, do not send it, then report filled with its thread_id as email_thread_id. {sender}"),
        _ => "Mail is not available (no mailbox connected). If the posting takes applications only by email, report not_possible and give the address in details.".to_string(),
    };
    let value = json!({
        "mode": mode,
        "byEmail": email,
        "modeMeans": match mode {
            ApplyMode::Submit => "Submit the form once it is complete and correct.",
            ApplyMode::FillOnly => "Do not click the final submit button. When the form is complete, ask_user with kind check so the user can review and submit it.",
        },
        "job": {
            "url": job.url,
            "title": job.title,
            "company": job.company,
            "location": job.location,
            "language": detail.language,
            "applyUrl": detail.apply_url,
            "companySite": detail.company_site,
        },
        "whereToApply": crate::sources::bundesagentur::reference(&job.url).map(|_| {
            "A posting of the Arbeitsagentur: its page shows the contact data only after a captcha. Try in this order: applyUrl (the same posting on another site); a link or email address in the posting text (get_job); the same posting on companySite (its career page, by title or reference number); only then the Arbeitsagentur page, and for its captcha ask_user with kind captcha."
        }),
        "files": files,
        "extraFiles": extras_advice,
        "applicationFormat": format,
        "shortAnswer": short_answer,
        "coverLetterText": letter_text,
        "savedAnswers": answers,
        "site": host,
        "siteNotes": notes,
        "checkpoint": progress.and_then(|p| serde_json::from_str::<Value>(&p).ok()),
        "earlierAttempts": attempts,
    });
    Ok(tool_text(serde_json::to_string_pretty(&value)?, false))
}

/// The cover letter's body as plain text, for a text field.
fn cover_letter_text(data: &str) -> Option<String> {
    let v: Value = serde_json::from_str(data).ok()?;
    if v.get("answer").is_some() {
        return None;
    }
    let mut parts = vec![v["salutation"].as_str()?.to_string()];
    for p in v["paragraphs"].as_array()? {
        parts.push(p.as_str()?.to_string());
    }
    let closing = v["closing"].as_str().unwrap_or("");
    let name = v["senderName"]
        .as_str()
        .or(v["sender_name"].as_str())
        .unwrap_or("");
    parts.push(format!("{closing}\n{name}").trim().to_string());
    Some(parts.join("\n\n"))
}

/// Cuts a file name part to at most `max` characters, at an underscore
/// where possible.
fn shorten_name(name: &str, max: usize) -> String {
    if name.len() <= max {
        return name.to_string();
    }
    let cut = &name[..max];
    match cut.rfind('_') {
        Some(i) if i >= max / 2 => cut[..i].to_string(),
        _ => cut.trim_end_matches(['_', '-']).to_string(),
    }
}

/// "Anna-Lena Müller" → "Anna-Lena_Mueller": safe in file names and
/// readable for recruiters.
pub(crate) fn file_name_part(name: &str) -> String {
    let mut out = String::new();
    for c in name.trim().chars() {
        match c {
            'ä' => out.push_str("ae"),
            'ö' => out.push_str("oe"),
            'ü' => out.push_str("ue"),
            'Ä' => out.push_str("Ae"),
            'Ö' => out.push_str("Oe"),
            'Ü' => out.push_str("Ue"),
            'ß' => out.push_str("ss"),
            c if c.is_ascii_alphanumeric() || c == '-' => out.push(c),
            c if c.is_whitespace() && !out.ends_with('_') => out.push('_'),
            _ => {}
        }
    }
    out.trim_matches('_').to_string()
}

/// "https://www.Example.com/jobs/1" → "example.com"
pub fn normalize_host(url_or_host: &str) -> String {
    let s = url_or_host.trim();
    let s = s.split_once("://").map(|(_, rest)| rest).unwrap_or(s);
    let host = s.split(['/', '?', '#']).next().unwrap_or("");
    let host = host.rsplit_once('@').map(|(_, h)| h).unwrap_or(host);
    let host = host.split(':').next().unwrap_or("");
    host.trim_start_matches("www.").to_lowercase()
}

async fn site_notes(db: &SqlitePool, host: &str) -> anyhow::Result<Vec<String>> {
    Ok(
        sqlx::query_scalar("SELECT note FROM site_notes WHERE host = ? ORDER BY id DESC LIMIT 20")
            .bind(host)
            .fetch_all(db)
            .await?,
    )
}

async fn add_site_note(app: &AppState, args: Value) -> anyhow::Result<Value> {
    let a: SiteNoteArgs = match parse_args(args) {
        Ok(a) => a,
        Err(e) => return Ok(e),
    };
    let host = normalize_host(&a.host);
    let note = a.note.trim();
    if host.is_empty() || note.is_empty() {
        return Ok(tool_text("Give a host and a note.", true));
    }
    if note.chars().count() > 300 {
        return Ok(tool_text("Keep the note under 300 characters.", true));
    }
    let known = site_notes(&app.db, &host).await?;
    if known.iter().any(|n| n.eq_ignore_ascii_case(note)) {
        return Ok(tool_text("This note is already saved.", false));
    }
    sqlx::query("INSERT INTO site_notes (host, note, created_at) VALUES (?, ?, ?)")
        .bind(&host)
        .bind(note)
        .bind(now())
        .execute(&app.db)
        .await?;
    Ok(tool_text(format!("Saved for {host}."), false))
}

async fn save_progress(app: &AppState, step_id: i64, job_id: i64, args: Value) -> anyhow::Result<Value> {
    let a: ProgressArgs = match parse_args(args) {
        Ok(a) => a,
        Err(e) => return Ok(e),
    };
    sqlx::query(
        "INSERT INTO apply_progress (job_id, step_id, data, updated_at) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (job_id) DO UPDATE SET step_id = excluded.step_id, data = excluded.data,
             updated_at = excluded.updated_at",
    )
    .bind(job_id)
    .bind(step_id)
    .bind(serde_json::to_string(&a)?)
    .bind(now())
    .execute(&app.db)
    .await?;
    Ok(tool_text("Checkpoint saved.", false))
}

async fn ask_user(
    app: &AppState,
    step_id: i64,
    job_id: i64,
    token: &str,
    args: Value,
) -> anyhow::Result<Value> {
    let a: AskArgs = match parse_args(args) {
        Ok(a) => a,
        Err(e) => return Ok(e),
    };
    let message = a.message.trim();
    if message.is_empty() {
        return Ok(tool_text("Say what the user should do.", true));
    }
    if matches!(a.kind, RequestKind::Login | RequestKind::Captcha) && a.nothing_filled_yet != Some(true) {
        let fresh: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM apply_progress WHERE job_id = ? AND step_id = ? AND updated_at >= ?)",
        )
        .bind(job_id)
        .bind(step_id)
        .bind(now() - CHECKPOINT_FRESH_SECS)
        .fetch_one(&app.db)
        .await?;
        if !fresh {
            return Ok(tool_text(
                "Call save_progress first (or set nothing_filled_yet if you have not filled in anything), then ask again.",
                true,
            ));
        }
    }
    // Do not hand off an unrelated tab if the form moved during the request.
    let tabs = app.browser.turn_tabs(token);
    let tab = a
        .url
        .as_deref()
        .and_then(|url| tabs.iter().rev().find(|t| t.url == url))
        .or_else(|| if tabs.len() == 1 { tabs.first() } else { None });
    let url = a.url.clone().or_else(|| tab.map(|t| t.url.clone()));

    let id: i64 = sqlx::query_scalar(
        "INSERT INTO requests (step_id, job_id, kind, message, target_id, url, created_at, remember)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(step_id)
    .bind(job_id)
    .bind(a.kind.as_str())
    .bind(message)
    .bind(tab.map(|t| t.target_id.clone()))
    .bind(&url)
    .bind(now())
    .bind(a.save_answer != Some(false))
    .fetch_one(&app.db)
    .await?;
    let reply = app.requests.wait(id);
    let _ = sqlx::query("UPDATE steps SET activity = ? WHERE id = ?")
        .bind(format!("Waiting for you: {message}"))
        .bind(step_id)
        .execute(&app.db)
        .await;
    app.events.send(Event::RequestsChanged);
    app.events.job_changed(job_id);

    let wait = settings::load(&app.db).await?.waiting_tab_minutes as u64;
    let reply = tokio::time::timeout(Duration::from_secs(wait * 60), reply).await;
    let _ = sqlx::query("UPDATE steps SET activity = 'Continuing' WHERE id = ?")
        .bind(step_id)
        .execute(&app.db)
        .await;
    app.events.send(Event::RequestsChanged);
    app.events.job_changed(job_id);

    let text = match reply {
        Ok(Ok(Reply::Done(text))) => match a.kind {
            RequestKind::Question => {
                let answer = text.unwrap_or_default();
                // The user's tick on Needs you decides.
                let remember: bool = sqlx::query_scalar("SELECT remember FROM requests WHERE id = ?")
                    .bind(id)
                    .fetch_one(&app.db)
                    .await?;
                if remember {
                    save_answer(&app.db, message, &answer).await?;
                }
                format!("The user answered: {answer}")
            }
            RequestKind::Login | RequestKind::Captcha => {
                let note = text.map(|t| format!(" They wrote: {t}")).unwrap_or_default();
                format!(
                    "The user says they are done.{note} Inspect your application tab for confirmation first. If already submitted, report it and stop. Otherwise recheck the fields before continuing. Do not reload a filled form or repeat a submission."
                )
            }
            RequestKind::Check => {
                let note = text.map(|t| format!(" They wrote: {t}")).unwrap_or_default();
                format!("The user is done with the form.{note} Look at the page to see whether it was submitted, then report_result.")
            }
        },
        Ok(Ok(Reply::Cancel)) => {
            "The user cancelled this application. Do not submit anything. Call report_result with not_possible (\"Cancelled by the user\") and stop.".to_string()
        }
        Ok(Err(_)) => "The step is ending. Stop now.".to_string(),
        Err(_) => {
            sqlx::query("UPDATE requests SET status = 'expired', answered_at = ? WHERE id = ? AND status = 'open'")
                .bind(now())
                .bind(id)
                .execute(&app.db)
                .await?;
            app.requests.answer(id, Reply::Cancel);
            app.events.send(Event::RequestsChanged);
            format!(
                "No reply within {wait} minutes. Call save_progress, then report_result with not_possible (\"No reply from the user\") and stop. The user can start it again later."
            )
        }
    };
    Ok(tool_text(text, false))
}

async fn report_result(app: &AppState, step_id: i64, job_id: i64, args: Value) -> anyhow::Result<Value> {
    let a: ResultArgs = match parse_args(args) {
        Ok(a) => a,
        Err(e) => return Ok(e),
    };
    if has_result(&app.db, step_id).await? {
        return Ok(tool_text("You already reported the result. Stop now.", true));
    }
    let details = a.details.trim();
    if details.is_empty() {
        return Ok(tool_text("Say what happened in details.", true));
    }
    let mode = mode_of_step(&app.db, step_id).await?;
    if mode == ApplyMode::FillOnly && a.outcome == Outcome::Submitted {
        // Fine only if the user submitted it after a check request.
        let checked: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM requests WHERE step_id = ? AND kind = 'check' AND status = 'answered')",
        )
        .bind(step_id)
        .fetch_one(&app.db)
        .await?;
        if !checked {
            return Ok(tool_text(
                "In fill-only mode the user submits. Report filled, or ask_user with kind check first.",
                true,
            ));
        }
    }
    let mut tx = app.db.begin().await?;
    sqlx::query(
        "INSERT INTO applications (job_id, step_id, outcome, details, url, email_thread_id, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(job_id)
    .bind(step_id)
    .bind(a.outcome.as_str())
    .bind(details)
    .bind(a.url.as_deref().map(str::trim))
    .bind(
        a.email_thread_id
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty()),
    )
    .bind(now())
    .execute(&mut *tx)
    .await?;
    if a.outcome.sent() {
        sqlx::query("UPDATE jobs SET status = 'applied', applied_at = ?1, updated_at = ?1 WHERE id = ?2")
            .bind(now())
            .bind(job_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM apply_progress WHERE job_id = ?")
            .bind(job_id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    app.events.job_changed(job_id);
    Ok(tool_text("Saved. You are done: stop now.", false))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_are_normalized() {
        assert_eq!(
            normalize_host("https://www.Example.com/jobs/1?x=1"),
            "example.com"
        );
        assert_eq!(normalize_host("jobs.example.com"), "jobs.example.com");
        assert_eq!(normalize_host("http://user@host.de:8080/x"), "host.de");
    }

    #[test]
    fn file_names_are_safe() {
        assert_eq!(file_name_part("Anna-Lena Müller"), "Anna-Lena_Mueller");
        assert_eq!(file_name_part("  Jo  Doe "), "Jo_Doe");
        let long = file_name_part("Leistungsübersicht Master Medieninformatik (TH Köln)");
        assert_eq!(shorten_name(&long, 32), "Leistungsuebersicht_Master");
        assert_eq!(shorten_name("Short", 32), "Short");
    }

    #[test]
    fn letter_text_reads_the_letter() {
        let data = json!({
            "salutation": "Dear Ms Smith,",
            "paragraphs": ["One.", "Two."],
            "closing": "Kind regards,",
            "senderName": "Jo Doe"
        })
        .to_string();
        let text = cover_letter_text(&data).unwrap();
        assert!(text.starts_with("Dear Ms Smith,\n\nOne."));
        assert!(text.ends_with("Kind regards,\nJo Doe"));
    }

    #[tokio::test]
    async fn only_current_compatible_documents_count() {
        let db = crate::db::open_in_memory().await.unwrap();
        sqlx::query("INSERT INTO jobs(id,url,description,created_at,updated_at) VALUES (1,'https://example.org','CV only',0,0)")
            .execute(&db).await.unwrap();
        assert_eq!(missing_documents(&db, 1).await.unwrap(), [StepKind::Cv]);
        let letter = json!({"salutation":"Dear team,", "paragraphs":["Example."]}).to_string();
        let answer = json!({"answer":"First. Second. Third."}).to_string();
        sqlx::query(
            "INSERT INTO documents(job_id,kind,version,data,pdf,pages,created_at) VALUES
            (1, 'cv', 1, '{}', x'00', 1, 0), (1, 'cover_letter', 1, ?, x'00', 1, 0)",
        )
        .bind(&letter)
        .execute(&db)
        .await
        .unwrap();
        assert!(missing_documents(&db, 1).await.unwrap().is_empty());
        sqlx::query("UPDATE jobs SET description = 'Send 3 to 5 sentences about your project.' WHERE id = 1")
            .execute(&db)
            .await
            .unwrap();
        assert_eq!(missing_documents(&db, 1).await.unwrap(), [StepKind::CoverLetter]);
        sqlx::query(
            "INSERT INTO documents(job_id,kind,version,data,pdf,pages,created_at) VALUES
            (1, 'cover_letter', 2, ?, x'00', 1, 0)",
        )
        .bind(&answer)
        .execute(&db)
        .await
        .unwrap();
        assert!(missing_documents(&db, 1).await.unwrap().is_empty());
        assert_eq!(
            response_text(ApplicationFormat::ShortAnswer, "3 sentences", &answer).as_deref(),
            Some("First. Second. Third.")
        );
        assert!(response_text(ApplicationFormat::ShortAnswer, "4 sentences", &answer).is_none());
        assert!(response_text(ApplicationFormat::CvOnly, "CV only", &letter).is_none());
        sqlx::query("UPDATE jobs SET description = 'Include a cover letter.' WHERE id = 1")
            .execute(&db)
            .await
            .unwrap();
        assert_eq!(missing_documents(&db, 1).await.unwrap(), [StepKind::CoverLetter]);
    }

    #[test]
    fn schemas_have_no_refs() {
        for tool in tools() {
            let s = tool["inputSchema"].to_string();
            assert!(!s.contains("$ref"), "{}: {s}", tool["name"]);
        }
    }
}
