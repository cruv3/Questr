//! Jobs, pipeline runs, steps, step logs and documents: storage and the
//! REST API around them. The pipeline itself is in `pipeline.rs`.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::header;
use axum::response::IntoResponse;
use serde::{Deserialize, Serialize};
// Dynamic SQL here only joins constant fragments, never user input.
use sqlx::{AssertSqlSafe, FromRow, SqlitePool};
use ts_rs::TS;

use crate::AppState;
use crate::assessment::{self, RequirementMatch};
use crate::db::now;
use crate::documents::DocumentKind;
use crate::error::{ApiError, ApiResult};

// ---------------------------------------------------------------- types

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum StepKind {
    Score,
    CoverLetter,
    Cv,
    /// Fill in (and submit) the application form in the browser.
    Apply,
}

impl StepKind {
    /// The steps of a pipeline run, in order.
    pub const PIPELINE: [StepKind; 4] = [
        StepKind::Score,
        StepKind::CoverLetter,
        StepKind::Cv,
        StepKind::Apply,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Score => "score",
            Self::CoverLetter => "cover_letter",
            Self::Cv => "cv",
            Self::Apply => "apply",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::PIPELINE.into_iter().find(|k| k.as_str() == s)
    }

    /// Steps that must be done before this one starts.
    pub fn needs(self) -> &'static [StepKind] {
        match self {
            Self::Score => &[],
            Self::CoverLetter | Self::Cv => &[StepKind::Score],
            Self::Apply => &[StepKind::CoverLetter, StepKind::Cv],
        }
    }

    /// The skill in `agent/skills/` that tells the agent what to do.
    pub fn skill(self) -> &'static str {
        match self {
            Self::Score => "score-job",
            Self::CoverLetter => "write-cover-letter",
            Self::Cv => "tailor-cv",
            Self::Apply => "fill-application-form",
        }
    }

    /// Steps that need the browser.
    pub fn uses_browser(self) -> bool {
        self == Self::Apply
    }
}

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum StepStatus {
    Pending,
    Running,
    Done,
    Failed,
    Cancelled,
    /// Not needed: the job scored below the run's minimum score.
    Skipped,
}

impl StepStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Running => "running",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Skipped => "skipped",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "running" => Self::Running,
            "done" => Self::Done,
            "failed" => Self::Failed,
            "cancelled" => Self::Cancelled,
            "skipped" => Self::Skipped,
            _ => Self::Pending,
        }
    }
}

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum RunStatus {
    Queued,
    Running,
    Done,
    Failed,
    Cancelled,
}

impl RunStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "running" => Self::Running,
            "done" => Self::Done,
            "failed" => Self::Failed,
            "cancelled" => Self::Cancelled,
            _ => Self::Queued,
        }
    }

    pub fn is_active(self) -> bool {
        matches!(self, Self::Queued | Self::Running)
    }
}

#[derive(Serialize, TS, Clone, Debug)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct StepView {
    pub id: i64,
    pub run_id: i64,
    pub kind: StepKind,
    pub status: StepStatus,
    /// What the agent is doing right now, or did last.
    pub activity: Option<String>,
    pub error: Option<String>,
    pub input_tokens: i64,
    pub cached_input_tokens: i64,
    pub output_tokens: i64,
    pub started_at: Option<i64>,
    pub finished_at: Option<i64>,
}

#[derive(Serialize, TS, Clone, Debug)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RunView {
    pub id: i64,
    pub job_id: i64,
    pub status: RunStatus,
    pub created_at: i64,
    pub started_at: Option<i64>,
    pub finished_at: Option<i64>,
    pub steps: Vec<StepView>,
}

#[derive(Serialize, TS, Clone, Debug)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct JobSummary {
    pub id: i64,
    pub url: String,
    pub title: Option<String>,
    pub company: Option<String>,
    pub location: Option<String>,
    pub status: String,
    pub score: Option<i64>,
    pub score_summary: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
    /// When the user marked the job applied or dismissed.
    pub applied_at: Option<i64>,
    pub last_run_status: Option<RunStatus>,
    /// What the employer answered by mail: rejected, interview or offer.
    pub response: Option<String>,
}

#[derive(Serialize, TS, Clone, Debug)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DocumentInfo {
    pub id: i64,
    pub kind: DocumentKind,
    pub answer: Option<String>,
    pub review: Option<crate::review::DocumentReview>,
    pub version: i64,
    pub pages: i64,
    pub step_id: Option<i64>,
    pub created_at: i64,
}

#[derive(Serialize, TS, Clone, Debug)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct JobDetail {
    pub job: JobSummary,
    pub language: Option<String>,
    pub description: Option<String>,
    /// The same posting on another site, where one can apply without the
    /// job board's captcha (Arbeitsagentur postings).
    pub apply_url: Option<String>,
    /// The website of the employer or agency that placed the posting.
    pub company_site: Option<String>,
    pub pros: Vec<String>,
    pub cons: Vec<String>,
    /// Newest first.
    pub runs: Vec<RunView>,
    /// Newest first.
    pub documents: Vec<DocumentInfo>,
    /// Attempts to apply through the browser, newest first.
    pub applications: Vec<crate::apply::ApplicationInfo>,
    /// Mail about this job, newest first.
    pub emails: Vec<crate::mail::EmailView>,
    /// Other jobs the user applied to: the same posting found elsewhere,
    /// or another job at the same company.
    pub earlier_applications: Vec<EarlierApplication>,
    pub application_format: crate::format::ApplicationFormat,
    pub requirements: Vec<RequirementMatch>,
    pub analysis_outdated: bool,
}

/// Another job the user already applied to that matters for this one.
#[derive(Serialize, TS, Clone, Debug)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct EarlierApplication {
    pub job_id: i64,
    pub title: Option<String>,
    pub company: Option<String>,
    pub applied_at: Option<i64>,
    /// The same job (company, title and place), only found under another
    /// address. False: another job at the same company.
    pub same_job: bool,
}

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum LogKind {
    /// Something the agent said.
    Message,
    Reasoning,
    Command,
    Tool,
    /// A named workflow skill loaded for the agent.
    Skill,
    Search,
    /// A steering message from the user.
    User,
    Error,
    /// Something Questr did, for example "step started".
    Info,
    /// The Assistant changed the user's data (it can be undone).
    Change,
    /// A document the Assistant made; the entry links to it.
    Document,
}

impl LogKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Message => "message",
            Self::Reasoning => "reasoning",
            Self::Command => "command",
            Self::Tool => "tool",
            Self::Skill => "skill",
            Self::Search => "search",
            Self::User => "user",
            Self::Error => "error",
            Self::Info => "info",
            Self::Change => "change",
            Self::Document => "document",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "message" => Self::Message,
            "reasoning" => Self::Reasoning,
            "command" => Self::Command,
            "tool" => Self::Tool,
            "skill" => Self::Skill,
            "search" => Self::Search,
            "user" => Self::User,
            "error" => Self::Error,
            "change" => Self::Change,
            "document" => Self::Document,
            _ => Self::Info,
        }
    }
}

#[derive(Serialize, TS, Clone, Debug)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct LogEntry {
    pub id: i64,
    pub at: i64,
    pub kind: LogKind,
    pub text: String,
    /// More text, for example a command's output.
    pub detail: Option<String>,
}

#[derive(Serialize, TS, Clone, Debug)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RunCard {
    pub run: RunView,
    pub job: JobSummary,
}

#[derive(Serialize, TS, Clone, Debug)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Activity {
    pub running: Vec<RunCard>,
    pub queued: Vec<RunCard>,
    /// Finished runs of the last day, newest first.
    pub recent: Vec<RunCard>,
    /// Work is paused manually or by a Codex usage limit.
    pub paused: bool,
    /// Agent tasks of the job search (learning, searching, sorting,
    /// reviews): waiting or running, then those of the last day.
    pub tasks: Vec<crate::sources::tasks::TaskCard>,
    // Codex's explanation, including reset information when available.
    pub usage_limit: Option<String>,
    // Older failures eligible for Retry all, including those beyond the first page.
    pub limit_run_ids: Vec<i64>,
}

// ---------------------------------------------------------------- rows

#[derive(FromRow)]
struct JobRow {
    id: i64,
    url: String,
    title: Option<String>,
    company: Option<String>,
    location: Option<String>,
    status: String,
    score: Option<i64>,
    score_summary: Option<String>,
    created_at: i64,
    updated_at: i64,
    applied_at: Option<i64>,
    last_run_status: Option<String>,
    response: Option<String>,
}

impl From<JobRow> for JobSummary {
    fn from(r: JobRow) -> Self {
        Self {
            id: r.id,
            url: r.url,
            title: r.title,
            company: r.company,
            location: r.location,
            status: r.status,
            score: r.score,
            score_summary: r.score_summary,
            created_at: r.created_at,
            updated_at: r.updated_at,
            applied_at: r.applied_at,
            last_run_status: r.last_run_status.as_deref().map(RunStatus::parse),
            response: r.response,
        }
    }
}

const JOB_SELECT: &str = "SELECT j.id, j.url, j.title, j.company, j.location, j.status, j.score,
        j.score_summary, j.created_at, j.updated_at, j.applied_at,
        (SELECT status FROM runs WHERE job_id = j.id ORDER BY id DESC LIMIT 1) AS last_run_status,
        j.response
    FROM jobs j";

#[derive(FromRow)]
struct StepRow {
    id: i64,
    run_id: i64,
    kind: String,
    status: String,
    activity: Option<String>,
    error: Option<String>,
    input_tokens: i64,
    cached_input_tokens: i64,
    output_tokens: i64,
    started_at: Option<i64>,
    finished_at: Option<i64>,
}

impl StepRow {
    fn view(self) -> Option<StepView> {
        Some(StepView {
            id: self.id,
            run_id: self.run_id,
            kind: StepKind::parse(&self.kind)?,
            status: StepStatus::parse(&self.status),
            activity: self.activity,
            error: self.error,
            input_tokens: self.input_tokens,
            cached_input_tokens: self.cached_input_tokens,
            output_tokens: self.output_tokens,
            started_at: self.started_at,
            finished_at: self.finished_at,
        })
    }
}

const STEP_SELECT: &str = "SELECT id, run_id, kind, status, activity, error, input_tokens,
        cached_input_tokens, output_tokens, started_at, finished_at FROM steps";

#[derive(FromRow)]
struct RunRow {
    id: i64,
    job_id: i64,
    status: String,
    created_at: i64,
    started_at: Option<i64>,
    finished_at: Option<i64>,
}

// ---------------------------------------------------------------- queries

pub async fn job_summary(db: &SqlitePool, job_id: i64) -> anyhow::Result<Option<JobSummary>> {
    let row: Option<JobRow> = sqlx::query_as(AssertSqlSafe(format!("{JOB_SELECT} WHERE j.id = ?")))
        .bind(job_id)
        .fetch_optional(db)
        .await?;
    Ok(row.map(Into::into))
}

pub async fn steps_of_run(db: &SqlitePool, run_id: i64) -> anyhow::Result<Vec<StepView>> {
    let rows: Vec<StepRow> = sqlx::query_as(AssertSqlSafe(format!(
        "{STEP_SELECT} WHERE run_id = ? ORDER BY id"
    )))
    .bind(run_id)
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().filter_map(StepRow::view).collect())
}

pub async fn step(db: &SqlitePool, step_id: i64) -> anyhow::Result<Option<StepView>> {
    let row: Option<StepRow> = sqlx::query_as(AssertSqlSafe(format!("{STEP_SELECT} WHERE id = ?")))
        .bind(step_id)
        .fetch_optional(db)
        .await?;
    Ok(row.and_then(StepRow::view))
}

async fn run_views(db: &SqlitePool, rows: Vec<RunRow>) -> anyhow::Result<Vec<RunView>> {
    let mut runs = Vec::with_capacity(rows.len());
    for r in rows {
        runs.push(RunView {
            steps: steps_of_run(db, r.id).await?,
            id: r.id,
            job_id: r.job_id,
            status: RunStatus::parse(&r.status),
            created_at: r.created_at,
            started_at: r.started_at,
            finished_at: r.finished_at,
        });
    }
    Ok(runs)
}

pub async fn run(db: &SqlitePool, run_id: i64) -> anyhow::Result<Option<RunView>> {
    let rows: Vec<RunRow> = sqlx::query_as("SELECT * FROM runs WHERE id = ?")
        .bind(run_id)
        .fetch_all(db)
        .await?;
    Ok(run_views(db, rows).await?.pop())
}

pub async fn job_detail(db: &SqlitePool, job_id: i64) -> anyhow::Result<Option<JobDetail>> {
    let Some(job) = job_summary(db, job_id).await? else {
        return Ok(None);
    };
    #[allow(clippy::type_complexity)]
    let (language, description, details, apply_url, company_site): (
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
    ) = sqlx::query_as(
        "SELECT language, description, score_details, apply_url, company_site FROM jobs WHERE id = ?",
    )
    .bind(job_id)
    .fetch_one(db)
    .await?;
    let details: serde_json::Value = details
        .and_then(|d| serde_json::from_str(&d).ok())
        .unwrap_or_default();
    let analysis_outdated = if let Some(saved) = details.get("fingerprint") {
        let profile = crate::profile::load(db).await?;
        let current = assessment::fingerprint(description.as_deref().unwrap_or_default(), &profile);
        saved != &serde_json::json!(current)
    } else {
        false
    };
    let requirements = details
        .get("requirements")
        .filter(|_| !analysis_outdated)
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default();
    let list = |key: &str| -> Vec<String> {
        details
            .get(key)
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default()
    };
    let rows: Vec<RunRow> = sqlx::query_as("SELECT * FROM runs WHERE job_id = ? ORDER BY id DESC")
        .bind(job_id)
        .fetch_all(db)
        .await?;
    #[derive(FromRow)]
    struct DocRow {
        id: i64,
        kind: String,
        version: i64,
        pages: i64,
        step_id: Option<i64>,
        created_at: i64,
        answer: Option<String>,
        review: Option<String>,
    }
    let docs: Vec<DocRow> = sqlx::query_as(
        "SELECT id, kind, version, pages, step_id, created_at, CASE WHEN json_valid(data) THEN json_extract(data, '$.answer') END AS answer, review FROM documents WHERE job_id = ? ORDER BY id DESC",
    )
    .bind(job_id)
    .fetch_all(db)
    .await?;
    let applications = crate::apply::applications_of(db, job_id).await?;
    Ok(Some(JobDetail {
        earlier_applications: earlier_applications(db, job_id).await?,
        applications,
        emails: crate::mail::emails_of(db, job_id).await?,
        pros: list("pros"),
        cons: list("cons"),
        requirements,
        analysis_outdated,
        application_format: crate::format::detect(description.as_deref().unwrap_or_default()),
        job,
        language,
        description,
        apply_url,
        company_site,
        runs: run_views(db, rows).await?,
        documents: docs
            .into_iter()
            .filter_map(
                |DocRow {
                     id,
                     kind,
                     version,
                     pages,
                     step_id,
                     created_at,
                     answer,
                     review,
                 }| {
                    Some(DocumentInfo {
                        id,
                        kind: DocumentKind::parse(&kind)?,
                        answer,
                        review: review.and_then(|s| serde_json::from_str(&s).ok()),
                        version,
                        pages,
                        step_id,
                        created_at,
                    })
                },
            )
            .collect(),
    }))
}

/// Jobs marked applied that are the same job as this one (same company,
/// title and place under another address) or at the same company, newest
/// first. Empty when the job has no company yet.
pub async fn earlier_applications(db: &SqlitePool, job_id: i64) -> anyhow::Result<Vec<EarlierApplication>> {
    type Row = (
        i64,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<i64>,
    );
    let keys = |r: &Row| -> Vec<String> {
        let computed =
            r.2.as_deref()
                .zip(r.1.as_deref())
                .and_then(|(company, title)| crate::sources::dedup_key(Some(company), title, r.3.as_deref()));
        r.4.iter().cloned().chain(computed).collect()
    };
    let this: Option<Row> =
        sqlx::query_as("SELECT id, title, company, location, dedup_key, applied_at FROM jobs WHERE id = ?")
            .bind(job_id)
            .fetch_optional(db)
            .await?;
    let Some(this) = this else { return Ok(Vec::new()) };
    let Some(company) = this.2.as_deref().and_then(crate::sources::company_key) else {
        return Ok(Vec::new());
    };
    let this_keys = keys(&this);
    let applied: Vec<Row> = sqlx::query_as(
        "SELECT id, title, company, location, dedup_key, applied_at FROM jobs
         WHERE status = 'applied' AND id != ? AND company IS NOT NULL
         ORDER BY COALESCE(applied_at, updated_at) DESC",
    )
    .bind(job_id)
    .fetch_all(db)
    .await?;
    Ok(applied
        .into_iter()
        .filter_map(|r| {
            let same_job = keys(&r).iter().any(|k| this_keys.contains(k));
            let same_company =
                r.2.as_deref().and_then(crate::sources::company_key).as_ref() == Some(&company);
            (same_job || same_company).then_some(EarlierApplication {
                job_id: r.0,
                title: r.1,
                company: r.2,
                applied_at: r.5,
                same_job,
            })
        })
        .collect())
}

/// The job the user already applied to that is the same as this one, if
/// any: applying again would send the same company a second application.
pub async fn applied_duplicate(db: &SqlitePool, job_id: i64) -> anyhow::Result<Option<EarlierApplication>> {
    Ok(earlier_applications(db, job_id)
        .await?
        .into_iter()
        .find(|e| e.same_job))
}

/// Adds a queued run that reads and scores a job. Cover letter and CV are
/// written only when the user wants to apply: see [`prepare`].
pub async fn create_run(db: &SqlitePool, job_id: i64) -> anyhow::Result<i64> {
    create_run_with(db, job_id, &[StepKind::Score], None).await
}

/// Adds a queued run with some steps and an optional note from the user
/// that every step of the run sees.
pub async fn create_run_with(
    db: &SqlitePool,
    job_id: i64,
    kinds: &[StepKind],
    note: Option<&str>,
) -> anyhow::Result<i64> {
    let mut tx = db.begin().await?;
    let run_id: i64 = sqlx::query_scalar(
        "INSERT INTO runs (job_id, status, note, created_at) VALUES (?, 'queued', ?, ?) RETURNING id",
    )
    .bind(job_id)
    .bind(note)
    .bind(now())
    .fetch_one(&mut *tx)
    .await?;
    for kind in StepKind::PIPELINE.into_iter().filter(|k| kinds.contains(k)) {
        sqlx::query("INSERT INTO steps (run_id, kind, status) VALUES (?, ?, 'pending')")
            .bind(run_id)
            .bind(kind.as_str())
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(run_id)
}

pub async fn append_log(
    db: &SqlitePool,
    step_id: i64,
    kind: LogKind,
    text: &str,
    detail: Option<&str>,
) -> anyhow::Result<LogEntry> {
    let at = now();
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO step_log (step_id, at, kind, text, detail) VALUES (?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(step_id)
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

async fn activity_cards(
    db: &SqlitePool,
    sql: impl sqlx::SqlSafeStr,
    bind: Option<i64>,
) -> anyhow::Result<Vec<RunCard>> {
    let mut query = sqlx::query_as::<_, RunRow>(sql);
    if let Some(value) = bind {
        query = query.bind(value);
    }
    let rows = query.fetch_all(db).await?;
    let mut cards = Vec::new();
    for run in run_views(db, rows).await? {
        if let Some(job) = job_summary(db, run.job_id).await? {
            cards.push(RunCard { run, job });
        }
    }
    Ok(cards)
}

// ---------------------------------------------------------------- API

const OPEN_FAILURES: &str = "FROM runs r JOIN jobs j ON j.id = r.job_id
    WHERE r.status = 'failed' AND r.hidden_at IS NULL
      AND j.status NOT IN ('applied', 'dismissed', 'skipped', 'archived')
      AND r.id = (SELECT MAX(id) FROM runs WHERE job_id = r.job_id)";

/// Failed runs that wait for the user: the newest run of an open job, not
/// put aside.
pub async fn failed(State(app): State<AppState>) -> ApiResult<Json<Vec<RunCard>>> {
    Ok(Json(
        activity_cards(
            &app.db,
            AssertSqlSafe(format!("SELECT r.* {OPEN_FAILURES} ORDER BY r.id DESC LIMIT 30")),
            None,
        )
        .await?,
    ))
}

/// Older versions exhausted the whole queue on a usage limit. Only retry
/// runs where every failure was a limit and no step could submit anything.
async fn limit_run_ids(db: &mut sqlx::SqliteConnection) -> anyhow::Result<Vec<i64>> {
    let rows: Vec<(i64, Option<String>)> = sqlx::query_as(AssertSqlSafe(format!(
        "SELECT r.id, s.error FROM steps s JOIN (SELECT r.id {OPEN_FAILURES}
            AND NOT EXISTS (SELECT 1 FROM runs active WHERE active.job_id = r.job_id
                            AND active.status IN ('queued', 'running'))
            AND NOT EXISTS (SELECT 1 FROM steps x WHERE x.run_id = r.id
                            AND (x.kind = 'apply' OR x.status IN ('running', 'cancelled'))))
         r ON s.run_id = r.id WHERE s.status = 'failed' ORDER BY r.id"
    )))
    .fetch_all(db)
    .await?;
    Ok(rows
        .chunk_by(|a, b| a.0 == b.0)
        .filter(|steps| {
            steps
                .iter()
                .all(|(_, error)| error.as_deref().is_some_and(crate::codex::usage_limit_message))
        })
        .map(|steps| steps[0].0)
        .collect())
}

/// Recheck eligibility under a write lock, including work hidden or retried
/// since the page loaded. An explicit Stop everything remains in force.
pub async fn retry_limited(State(app): State<AppState>) -> ApiResult<Json<crate::automation::BulkResult>> {
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    let ids = limit_run_ids(&mut tx).await?;
    let selected = serde_json::to_string(&ids)?;
    sqlx::query(
        "UPDATE steps SET status='pending', error=NULL, activity=NULL, finished_at=NULL
        WHERE run_id IN (SELECT value FROM json_each(?)) AND status='failed'",
    )
    .bind(&selected)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE runs SET status='queued', finished_at=NULL
        WHERE id IN (SELECT value FROM json_each(?))",
    )
    .bind(&selected)
    .execute(&mut *tx)
    .await?;
    sqlx::query("UPDATE settings SET value='false' WHERE key='paused' AND value LIKE 'limit:%'")
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    app.pipeline.wake();
    app.scanner.wake();
    app.events.send(crate::events::Event::SourcesChanged);
    app.events.job_changed(0);
    Ok(Json(crate::automation::BulkResult {
        queued: ids.len() as u32,
    }))
}

/// Puts a failed run aside.
pub async fn hide_run(
    State(app): State<AppState>,
    Path(run_id): Path<i64>,
) -> ApiResult<Json<serde_json::Value>> {
    let job_id: Option<i64> =
        sqlx::query_scalar("UPDATE runs SET hidden_at = ? WHERE id = ? RETURNING job_id")
            .bind(now())
            .bind(run_id)
            .fetch_optional(&app.db)
            .await?;
    let Some(job_id) = job_id else {
        return Err(ApiError::not_found("No such run."));
    };
    app.events.job_changed(job_id);
    Ok(Json(serde_json::json!({ "ok": true })))
}

#[derive(Deserialize, TS)]
#[ts(export)]
pub struct AddJobRequest {
    pub url: String,
}

#[derive(Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AddJobResponse {
    pub job_id: i64,
    /// The URL was already known: no new job and no new run.
    pub duplicate: bool,
}

pub async fn list(State(app): State<AppState>) -> ApiResult<Json<Vec<JobSummary>>> {
    let rows: Vec<JobRow> = sqlx::query_as(AssertSqlSafe(format!("{JOB_SELECT} ORDER BY j.id DESC")))
        .fetch_all(&app.db)
        .await?;
    Ok(Json(rows.into_iter().map(Into::into).collect()))
}

/// Adds a job by its link and queues its pipeline. Returns the job id and
/// whether it was already there, or a message for the user.
pub async fn insert_job(app: &AppState, url: &str) -> anyhow::Result<Result<(i64, bool), String>> {
    let url = url.trim();
    let parsed_ok =
        (url.starts_with("https://") || url.starts_with("http://")) && url.len() > 10 && !url.contains(' ');
    if !parsed_ok {
        return Ok(Err(
            "Please paste a full link that starts with https://.".to_string()
        ));
    }
    if let Some(job_id) = sqlx::query_scalar::<_, i64>("SELECT id FROM jobs WHERE url = ?")
        .bind(url)
        .fetch_optional(&app.db)
        .await?
    {
        return Ok(Ok((job_id, true)));
    }
    let t = now();
    let job_id: i64 =
        sqlx::query_scalar("INSERT INTO jobs (url, created_at, updated_at) VALUES (?, ?, ?) RETURNING id")
            .bind(url)
            .bind(t)
            .bind(t)
            .fetch_one(&app.db)
            .await?;
    create_run(&app.db, job_id).await?;
    app.events.job_changed(job_id);
    app.pipeline.wake();
    Ok(Ok((job_id, false)))
}

pub async fn add(
    State(app): State<AppState>,
    Json(req): Json<AddJobRequest>,
) -> ApiResult<Json<AddJobResponse>> {
    let (job_id, duplicate) = insert_job(&app, &req.url).await?.map_err(ApiError::bad_request)?;
    Ok(Json(AddJobResponse { job_id, duplicate }))
}

pub async fn get(State(app): State<AppState>, Path(job_id): Path<i64>) -> ApiResult<Json<JobDetail>> {
    job_detail(&app.db, job_id)
        .await?
        .map(Json)
        .ok_or_else(|| ApiError::not_found("No such job."))
}

pub async fn delete(
    State(app): State<AppState>,
    Path(job_id): Path<i64>,
) -> ApiResult<Json<serde_json::Value>> {
    let active: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM runs WHERE job_id = ? AND status IN ('queued', 'running'))",
    )
    .bind(job_id)
    .fetch_one(&app.db)
    .await?;
    if active {
        return Err(ApiError::bad_request("Stop the running pipeline first."));
    }
    sqlx::query("DELETE FROM jobs WHERE id = ?")
        .bind(job_id)
        .execute(&app.db)
        .await?;
    app.events.job_changed(job_id);
    Ok(Json(serde_json::json!({ "ok": true })))
}

/// Runs the whole pipeline for a job again.
pub async fn rerun(State(app): State<AppState>, Path(job_id): Path<i64>) -> ApiResult<Json<RunView>> {
    if job_summary(&app.db, job_id).await?.is_none() {
        return Err(ApiError::not_found("No such job."));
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
    let run_id = create_run(&app.db, job_id).await?;
    app.events.job_changed(job_id);
    app.pipeline.wake();
    run(&app.db, run_id)
        .await?
        .map(Json)
        .ok_or_else(|| ApiError::not_found("No such run."))
}

pub async fn activity(State(app): State<AppState>) -> ApiResult<Json<Activity>> {
    let db = &app.db;
    let pause = crate::settings::pause(db).await?;
    let limit_run_ids = limit_run_ids(&mut *db.acquire().await?).await?;
    Ok(Json(Activity {
        running: activity_cards(
            db,
            "SELECT * FROM runs WHERE status = 'running' ORDER BY started_at",
            None,
        )
        .await?,
        queued: activity_cards(db, "SELECT * FROM runs WHERE status = 'queued' ORDER BY id", None).await?,
        recent: activity_cards(
            db,
            "SELECT * FROM runs WHERE status IN ('done', 'failed', 'cancelled') AND finished_at > ?
             ORDER BY finished_at DESC LIMIT 50",
            Some(now() - 24 * 3600),
        )
        .await?,
        paused: pause != crate::settings::Pause::Running,
        usage_limit: match pause {
            crate::settings::Pause::UsageLimit(message) => Some(message),
            _ => None,
        },
        limit_run_ids,
        tasks: crate::sources::tasks::activity_cards(db).await?,
    }))
}

/// Stops every run and agent task and pauses Questr: no scan, run or task
/// starts until the user resumes.
pub async fn stop_all(State(app): State<AppState>) -> ApiResult<Json<serde_json::Value>> {
    crate::settings::set_paused(&app.db, true).await?;
    app.pipeline.stop_all().await?;
    app.scanner.stop_all().await?;
    app.events.send(crate::events::Event::SourcesChanged);
    app.events.job_changed(0);
    Ok(Json(serde_json::json!({ "ok": true })))
}

pub async fn resume(State(app): State<AppState>) -> ApiResult<Json<serde_json::Value>> {
    crate::settings::set_paused(&app.db, false).await?;
    // Scoring that "Stop everything" cut off starts again.
    crate::automation::requeue_unscored(&app.db).await?;
    app.pipeline.wake();
    app.scanner.wake();
    app.events.send(crate::events::Event::SourcesChanged);
    app.events.job_changed(0);
    Ok(Json(serde_json::json!({ "ok": true })))
}

#[derive(Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum JobMark {
    /// The user applied, through Questr or by hand.
    Applied,
    /// Not interesting: out of the lists, and its queued work is stopped.
    Dismissed,
    /// Put away without a verdict (a low score): it leaves the open lists
    /// and is never scored again, but Questr still knows it.
    Archived,
    /// Back to the open jobs.
    Open,
}

#[derive(Deserialize, TS)]
#[ts(export)]
pub struct MarkJobRequest {
    pub mark: JobMark,
}

/// Marks a job applied or dismissed, or opens it again. Marking stops the
/// job's pipeline: there is nothing left to do for it.
pub async fn mark(
    State(app): State<AppState>,
    Path(job_id): Path<i64>,
    Json(req): Json<MarkJobRequest>,
) -> ApiResult<Json<JobSummary>> {
    set_mark(&app, job_id, req.mark)
        .await?
        .map(Json)
        .ok_or_else(|| ApiError::not_found("No such job."))
}

/// Sets a job's mark. Returns the changed job, or `None` if there is none.
pub async fn set_mark(app: &AppState, job_id: i64, mark: JobMark) -> anyhow::Result<Option<JobSummary>> {
    if job_summary(&app.db, job_id).await?.is_none() {
        return Ok(None);
    }
    let sql = match mark {
        JobMark::Applied => {
            "UPDATE jobs SET status = 'applied', applied_at = ?1, updated_at = ?1 WHERE id = ?2"
        }
        JobMark::Dismissed => {
            "UPDATE jobs SET status = 'dismissed', applied_at = ?1, updated_at = ?1 WHERE id = ?2"
        }
        JobMark::Archived => {
            "UPDATE jobs SET status = 'archived', applied_at = ?1, updated_at = ?1 WHERE id = ?2"
        }
        JobMark::Open => {
            "UPDATE jobs SET status = CASE WHEN score IS NULL THEN 'found' ELSE 'scored' END,
                 applied_at = NULL, updated_at = ?1 WHERE id = ?2"
        }
    };
    sqlx::query(sql).bind(now()).bind(job_id).execute(&app.db).await?;
    if mark == JobMark::Open {
        // "Doesn't fit" no longer holds for a job the user opens again.
        sqlx::query("DELETE FROM job_ratings WHERE job_id = ? AND rating = 'dislike'")
            .bind(job_id)
            .execute(&app.db)
            .await?;
    } else {
        let runs: Vec<i64> =
            sqlx::query_scalar("SELECT id FROM runs WHERE job_id = ? AND status IN ('queued', 'running')")
                .bind(job_id)
                .fetch_all(&app.db)
                .await?;
        for run_id in runs {
            app.pipeline.stop(run_id).await?;
        }
    }
    app.events.job_changed(job_id);
    job_summary(&app.db, job_id).await
}

/// Writes cover letter and CV for a scored job: the first step towards
/// applying.
pub async fn prepare(State(app): State<AppState>, Path(job_id): Path<i64>) -> ApiResult<Json<RunView>> {
    let read: Option<Option<String>> = sqlx::query_scalar("SELECT description FROM jobs WHERE id = ?")
        .bind(job_id)
        .fetch_optional(&app.db)
        .await?;
    let description = match read {
        None => return Err(ApiError::not_found("No such job.")),
        Some(None) => return Err(ApiError::bad_request("Score this job first.")),
        Some(Some(text)) => text,
    };
    let active: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM runs WHERE job_id = ? AND status IN ('queued', 'running'))",
    )
    .bind(job_id)
    .fetch_one(&app.db)
    .await?;
    if active {
        return Err(ApiError::bad_request("This job already has a pipeline running."));
    }
    let kinds: &[StepKind] =
        if crate::format::detect(&description) == crate::format::ApplicationFormat::CvOnly {
            &[StepKind::Cv]
        } else {
            &[StepKind::CoverLetter, StepKind::Cv]
        };
    let run_id = create_run_with(&app.db, job_id, kinds, None).await?;
    app.events.job_changed(job_id);
    app.pipeline.wake();
    run(&app.db, run_id)
        .await?
        .map(Json)
        .ok_or_else(|| ApiError::not_found("No such run."))
}

pub async fn get_run(State(app): State<AppState>, Path(run_id): Path<i64>) -> ApiResult<Json<RunCard>> {
    let Some(run) = run(&app.db, run_id).await? else {
        return Err(ApiError::not_found("No such run."));
    };
    let job = job_summary(&app.db, run.job_id)
        .await?
        .ok_or_else(|| ApiError::not_found("No such job."))?;
    Ok(Json(RunCard { run, job }))
}

pub async fn step_log(
    State(app): State<AppState>,
    Path(step_id): Path<i64>,
) -> ApiResult<Json<Vec<LogEntry>>> {
    let rows: Vec<(i64, i64, String, String, Option<String>)> =
        sqlx::query_as("SELECT id, at, kind, text, detail FROM step_log WHERE step_id = ? ORDER BY id")
            .bind(step_id)
            .fetch_all(&app.db)
            .await?;
    Ok(Json(
        rows.into_iter()
            .map(|(id, at, kind, text, detail)| LogEntry {
                id,
                at,
                kind: LogKind::parse(&kind),
                text,
                detail,
            })
            .collect(),
    ))
}

pub async fn document_pdf(
    State(app): State<AppState>,
    Path(doc_id): Path<i64>,
) -> ApiResult<impl IntoResponse> {
    let row: Option<(Vec<u8>, String, i64)> =
        sqlx::query_as("SELECT pdf, kind, version FROM documents WHERE id = ?")
            .bind(doc_id)
            .fetch_optional(&app.db)
            .await?;
    let Some((pdf, kind, version)) = row else {
        return Err(ApiError::not_found("No such document."));
    };
    let filename = format!("{}-v{version}.pdf", kind.replace('_', "-"));
    Ok(pdf_response(pdf, &filename))
}

/// One page of a document as a PNG: a preview without the browser's PDF
/// viewer around it. Pages count from 1.
pub async fn document_page(
    State(app): State<AppState>,
    Path((doc_id, page)): Path<(i64, u32)>,
) -> ApiResult<impl IntoResponse> {
    let row: Option<(Vec<u8>, i64)> = sqlx::query_as("SELECT pdf, pages FROM documents WHERE id = ?")
        .bind(doc_id)
        .fetch_optional(&app.db)
        .await?;
    let Some((pdf, pages)) = row else {
        return Err(ApiError::not_found("No such document."));
    };
    if page == 0 || i64::from(page) > pages {
        return Err(ApiError::not_found("No such page."));
    }
    let png = render_page(&pdf, page).await?;
    Ok((
        [
            (header::CONTENT_TYPE, "image/png"),
            // A document version never changes.
            (header::CACHE_CONTROL, "private, max-age=31536000, immutable"),
        ],
        png,
    ))
}

/// Renders one page with `pdftoppm` (poppler), sharp enough for HiDPI.
pub(crate) async fn render_page(pdf: &[u8], page: u32) -> anyhow::Result<Vec<u8>> {
    use anyhow::Context;
    let path = std::env::temp_dir().join(format!("questr-page-{}.pdf", uuid::Uuid::new_v4().simple()));
    tokio::fs::write(&path, pdf).await?;
    let page = page.to_string();
    let output = tokio::process::Command::new("pdftoppm")
        .args(["-png", "-r", "150", "-singlefile", "-f", &page, "-l", &page])
        .arg(&path)
        .output()
        .await;
    let _ = tokio::fs::remove_file(&path).await;
    let output = output.context("cannot run pdftoppm")?;
    if !output.status.success() {
        anyhow::bail!(
            "pdftoppm failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(output.stdout)
}

/// A stored PDF, shown in the browser.
pub(crate) fn pdf_response(pdf: Vec<u8>, filename: &str) -> impl IntoResponse + use<> {
    (
        [
            (header::CONTENT_TYPE, "application/pdf".to_string()),
            (
                header::CONTENT_DISPOSITION,
                format!("inline; filename=\"{filename}\""),
            ),
            (
                header::CACHE_CONTROL,
                "private, max-age=31536000, immutable".to_string(),
            ),
        ],
        pdf,
    )
}

#[derive(Deserialize, TS)]
#[ts(export)]
pub struct SteerRequest {
    pub text: String,
}

pub async fn steer(
    State(app): State<AppState>,
    Path(step_id): Path<i64>,
    Json(req): Json<SteerRequest>,
) -> ApiResult<Json<serde_json::Value>> {
    let text = req.text.trim();
    if text.is_empty() {
        return Err(ApiError::bad_request("The message is empty."));
    }
    app.pipeline
        .steer(step_id, text)
        .await
        .map_err(|e| ApiError::bad_request(format!("{e:#}")))?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

pub async fn stop_run(
    State(app): State<AppState>,
    Path(run_id): Path<i64>,
) -> ApiResult<Json<serde_json::Value>> {
    if !app.pipeline.stop(run_id).await? {
        return Err(ApiError::bad_request("This run is not running."));
    }
    if let Some(run) = run(&app.db, run_id).await? {
        app.events.job_changed(run.job_id);
    }
    Ok(Json(serde_json::json!({ "ok": true })))
}

pub async fn retry_run(
    State(app): State<AppState>,
    Path(run_id): Path<i64>,
) -> ApiResult<Json<serde_json::Value>> {
    if !app.pipeline.retry(run_id).await? {
        return Err(ApiError::bad_request(
            "Only a failed or stopped run can be retried.",
        ));
    }
    if let Some(run) = run(&app.db, run_id).await? {
        app.events.job_changed(run.job_id);
    }
    Ok(Json(serde_json::json!({ "ok": true })))
}
