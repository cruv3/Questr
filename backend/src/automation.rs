//! Applying on its own. After a job is scored at least the minimum score,
//! the setting "Applying" decides what happens:
//! - never: nothing; the user clicks Apply on the job;
//! - ask: Questr writes cover letter and CV, and the job waits on the
//!   Needs you page for the user's approval;
//! - automatic: Questr writes the documents and applies, up to the daily
//!   limit; above it, the job waits for approval instead.
//!
//! Mail is never sent on its own: replies wait for the user (see
//! `mail::reply`).

use axum::Json;
use axum::extract::{Path, State};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;

use crate::AppState;
use crate::apply::{self, ApplyMode};
use crate::db::now;
use crate::error::{ApiError, ApiResult};
use crate::jobs::{self, JobSummary};
use crate::settings::{self, ApprovalMode};
use ts_rs::TS;

/// Called when a run ended well. Returns true when it queued work.
pub async fn after_run(db: &SqlitePool, run_id: i64, job_id: i64) -> anyhow::Result<bool> {
    let kinds: Vec<String> = sqlx::query_scalar("SELECT kind FROM steps WHERE run_id = ?")
        .bind(run_id)
        .fetch_all(db)
        .await?;
    // Only a fresh score, not a rewrite of documents or an application.
    if kinds != ["score"] {
        return Ok(false);
    }
    decide(db, job_id).await
}

/// What the "Applying" setting does with one scored job that has not been
/// decided yet. Returns true when it queued work.
pub async fn decide(db: &SqlitePool, job_id: i64) -> anyhow::Result<bool> {
    let s = settings::load(db).await?;
    let mode = s.approvals.applications;
    if mode == ApprovalMode::Never {
        return Ok(false);
    }
    let row: Option<(Option<i64>, String, Option<String>)> =
        sqlx::query_as("SELECT score, status, approval FROM jobs WHERE id = ?")
            .bind(job_id)
            .fetch_optional(db)
            .await?;
    let Some((Some(score), status, None)) = row else {
        return Ok(false);
    };
    if score < i64::from(s.search.min_score) || status != "scored" {
        return Ok(false);
    }
    if has_active_run(db, job_id).await? {
        return Ok(false);
    }
    if mode == ApprovalMode::Automatic && under_limit(db, s.approvals.apply_per_day).await? {
        apply::queue(db, job_id, ApplyMode::Submit, true).await?;
        set_approval(db, job_id, "auto").await?;
        return Ok(true);
    }
    let missing = apply::missing_documents(db, job_id).await?;
    if !missing.is_empty() {
        jobs::create_run_with(db, job_id, &missing, None).await?;
    }
    set_approval(db, job_id, "waiting").await?;
    Ok(!missing.is_empty())
}

async fn has_active_run(db: &SqlitePool, job_id: i64) -> anyhow::Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM runs WHERE job_id = ? AND status IN ('queued', 'running'))",
    )
    .bind(job_id)
    .fetch_one(db)
    .await?)
}

/// Jobs the triage kept whose scoring never finished because it was
/// stopped (by "Stop everything", a restart or a click on Stop): they get
/// a new score run. Failed runs are left alone; they wait on Needs you.
/// Returns how many were queued.
pub async fn requeue_unscored(db: &SqlitePool) -> anyhow::Result<usize> {
    let ids: Vec<i64> = sqlx::query_scalar(
        "SELECT j.id FROM jobs j
         WHERE j.status = 'found' AND j.score IS NULL
           AND NOT EXISTS (SELECT 1 FROM runs r WHERE r.job_id = j.id AND r.status IN ('queued', 'running', 'failed')
                           AND r.id = (SELECT MAX(id) FROM runs WHERE job_id = j.id))
         ORDER BY j.id",
    )
    .fetch_all(db)
    .await?;
    for &id in &ids {
        jobs::create_run(db, id).await?;
    }
    Ok(ids.len())
}

/// Matches that were scored while applying was off, or before it existed:
/// the "Applying" setting decides about them now. Returns how many got
/// work queued.
pub async fn decide_matches(db: &SqlitePool) -> anyhow::Result<usize> {
    let min = settings::load(db).await?.search.min_score;
    let ids: Vec<i64> = sqlx::query_scalar(
        "SELECT id FROM jobs WHERE status = 'scored' AND approval IS NULL AND score >= ? ORDER BY score DESC, id",
    )
    .bind(i64::from(min))
    .fetch_all(db)
    .await?;
    let mut queued = 0;
    for id in ids {
        if decide(db, id).await? {
            queued += 1;
        }
    }
    Ok(queued)
}

#[derive(Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum ScoreWhich {
    /// Jobs that were kept but have no score yet.
    Unscored,
    /// Those, and every open scored job again (after a profile change).
    All,
}

#[derive(Deserialize, TS)]
#[ts(export)]
pub struct ScoreAllRequest {
    pub which: ScoreWhich,
}

#[derive(Serialize, TS)]
#[ts(export)]
pub struct BulkResult {
    /// How many jobs got a run.
    pub queued: u32,
}

/// "Score all" on the Jobs page.
pub async fn score_all(
    State(app): State<AppState>,
    Json(req): Json<ScoreAllRequest>,
) -> ApiResult<Json<BulkResult>> {
    // Applied, dismissed and sorted-out jobs keep their score.
    let ids: Vec<i64> = sqlx::query_scalar(
        "SELECT j.id FROM jobs j
         WHERE NOT EXISTS (SELECT 1 FROM runs r WHERE r.job_id = j.id AND r.status IN ('queued', 'running'))
           AND (j.status = 'found' OR (? AND j.status = 'scored'))
         ORDER BY j.id",
    )
    .bind(req.which == ScoreWhich::All)
    .fetch_all(&app.db)
    .await?;
    for &id in &ids {
        jobs::create_run(&app.db, id).await?;
    }
    if req.which == ScoreWhich::All {
        // A new score is a new decision: jobs waiting for approval are
        // offered again only if they still match.
        sqlx::query("UPDATE jobs SET approval = NULL WHERE status = 'scored' AND approval = 'waiting'")
            .execute(&app.db)
            .await?;
    }
    app.pipeline.wake();
    app.events.job_changed(0);
    Ok(Json(BulkResult {
        queued: ids.len() as u32,
    }))
}

/// "Apply to all" on the Jobs page: every open match the user has not
/// declined gets an application, as if Apply was clicked on each.
pub async fn apply_matches(State(app): State<AppState>) -> ApiResult<Json<BulkResult>> {
    let min = settings::load(&app.db).await?.search.min_score;
    let ids: Vec<i64> = sqlx::query_scalar(
        "SELECT j.id FROM jobs j
         WHERE j.status = 'scored' AND j.score >= ? AND j.description IS NOT NULL
           AND COALESCE(j.approval, '') <> 'declined'
           AND NOT EXISTS (SELECT 1 FROM runs r WHERE r.job_id = j.id AND r.status IN ('queued', 'running'))
         ORDER BY j.score DESC, j.id",
    )
    .bind(i64::from(min))
    .fetch_all(&app.db)
    .await?;
    for &id in &ids {
        apply::queue(&app.db, id, ApplyMode::Submit, false).await?;
        set_approval(&app.db, id, "approved").await?;
    }
    app.pipeline.wake();
    app.events.job_changed(0);
    Ok(Json(BulkResult {
        queued: ids.len() as u32,
    }))
}

#[derive(Serialize, TS)]
#[ts(export)]
pub struct RunNowResult {
    /// Sources whose search started.
    pub searches: u32,
    /// Jobs whose scoring started again.
    pub scoring: u32,
    /// Matches the "Applying" setting queued work for.
    pub applying: u32,
    /// Why the search did not start, if it did not.
    pub note: Option<String>,
}

/// "Run now": resume, search every source, finish stopped scoring and let
/// the "Applying" setting decide about open matches.
pub async fn run_now(State(app): State<AppState>) -> ApiResult<Json<RunNowResult>> {
    settings::set_paused(&app.db, false).await?;
    let (searches, note) = match crate::sources::trigger_scan(&app, None).await {
        Ok(n) => (n as u32, None),
        Err(e) => (0, Some(e)),
    };
    let scoring = requeue_unscored(&app.db).await? as u32;
    let applying = decide_matches(&app.db).await? as u32;
    app.pipeline.wake();
    app.scanner.wake();
    app.events.send(crate::events::Event::SourcesChanged);
    app.events.job_changed(0);
    Ok(Json(RunNowResult {
        searches,
        scoring,
        applying,
        note,
    }))
}

/// Fewer automatic applications than the limit in the last 24 hours.
async fn under_limit(db: &SqlitePool, per_day: u32) -> anyhow::Result<bool> {
    if per_day == 0 {
        return Ok(true);
    }
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM runs WHERE auto = 1 AND created_at >= ?")
        .bind(now() - 24 * 60 * 60)
        .fetch_one(db)
        .await?;
    Ok(count < i64::from(per_day))
}

async fn set_approval(db: &SqlitePool, job_id: i64, approval: &str) -> anyhow::Result<()> {
    sqlx::query("UPDATE jobs SET approval = ? WHERE id = ?")
        .bind(approval)
        .bind(job_id)
        .execute(db)
        .await?;
    Ok(())
}

/// Jobs that wait for the user's approval, with their documents written,
/// best first.
pub async fn waiting(db: &SqlitePool) -> anyhow::Result<Vec<JobSummary>> {
    let ids: Vec<i64> = sqlx::query_scalar(
        "SELECT j.id FROM jobs j
         WHERE j.approval = 'waiting' AND j.status NOT IN ('applied', 'dismissed')
           AND EXISTS (SELECT 1 FROM documents d WHERE d.job_id = j.id AND d.kind = 'cv')
           AND EXISTS (SELECT 1 FROM documents d WHERE d.job_id = j.id AND d.kind = 'cover_letter')
           AND NOT EXISTS (SELECT 1 FROM runs r WHERE r.job_id = j.id AND r.status IN ('queued', 'running'))
         ORDER BY j.score DESC, j.id",
    )
    .fetch_all(db)
    .await?;
    let mut out = Vec::new();
    for id in ids {
        if let Some(job) = jobs::job_summary(db, id).await? {
            out.push(job);
        }
    }
    Ok(out)
}

pub async fn list(State(app): State<AppState>) -> ApiResult<Json<Vec<JobSummary>>> {
    Ok(Json(waiting(&app.db).await?))
}

/// "Not this one": the job leaves the Needs you page and is not offered
/// again.
pub async fn decline(
    State(app): State<AppState>,
    Path(job_id): Path<i64>,
) -> ApiResult<Json<Vec<JobSummary>>> {
    let changed = sqlx::query("UPDATE jobs SET approval = 'declined' WHERE id = ? AND approval = 'waiting'")
        .bind(job_id)
        .execute(&app.db)
        .await?;
    if changed.rows_affected() == 0 {
        return Err(ApiError::not_found("This job does not wait for your approval."));
    }
    app.events.job_changed(job_id);
    Ok(Json(waiting(&app.db).await?))
}
