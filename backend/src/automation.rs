//! What happens after a job is scored at least the minimum score. Searching
//! and scoring run on their own; applying never does, because an
//! application often needs the user (a login, a captcha, a question) and
//! would hang in the background. The setting "Applying" decides:
//! - never: nothing; the user clicks Apply on the job or Apply to all;
//! - ask: Questr writes cover letter and CV, and the job waits on the
//!   Needs you page for the user's approval.
//!
//! Mail is never sent on its own: replies wait for the user (see
//! `mail::reply`).

use axum::Json;
use axum::extract::{Path, State};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;

use crate::AppState;
use crate::apply::{self, ApplyMode};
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
    // The same job under another address that the user applied to already:
    // no documents, no approval. The job page shows the earlier one.
    if jobs::applied_duplicate(db, job_id).await?.is_some() {
        return Ok(false);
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
    /// Open jobs that scored at least the minimum score, again.
    Matches,
    /// Open jobs that scored below the minimum score, again.
    Below,
    /// Unscored jobs, and every open scored job again.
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
    // Applied, dismissed, archived and sorted-out jobs keep their score.
    let min = i64::from(settings::load(&app.db).await?.search.min_score);
    let (found, low, high) = match req.which {
        ScoreWhich::Unscored => (true, None, None),
        ScoreWhich::Matches => (false, Some(min), None),
        ScoreWhich::Below => (false, None, Some(min)),
        ScoreWhich::All => (true, Some(i64::MIN), None),
    };
    // Scored jobs from `low` (inclusive) up to `high` (exclusive).
    let rescore = low.is_some() || high.is_some();
    let ids: Vec<i64> = sqlx::query_scalar(
        "SELECT j.id FROM jobs j
         WHERE NOT EXISTS (SELECT 1 FROM runs r WHERE r.job_id = j.id AND r.status IN ('queued', 'running'))
           AND ((? AND j.status = 'found')
             OR (? AND j.status = 'scored' AND COALESCE(j.score, 0) >= ? AND COALESCE(j.score, 0) < ?))
         ORDER BY j.id",
    )
    .bind(found)
    .bind(rescore)
    .bind(low.unwrap_or(i64::MIN))
    .bind(high.unwrap_or(i64::MAX))
    .fetch_all(&app.db)
    .await?;
    for &id in &ids {
        jobs::create_run(&app.db, id).await?;
        if rescore {
            // A new score is a new decision: a job waiting for approval is
            // offered again only if it still matches.
            sqlx::query(
                "UPDATE jobs SET approval = NULL WHERE id = ? AND status = 'scored' AND approval = 'waiting'",
            )
            .bind(id)
            .execute(&app.db)
            .await?;
        }
    }
    app.pipeline.wake();
    app.events.job_changed(0);
    Ok(Json(BulkResult {
        queued: ids.len() as u32,
    }))
}

/// "Archive all" on the Jobs page: every open job below the minimum score
/// leaves the lists. `queued` counts the archived jobs.
pub async fn archive_below(State(app): State<AppState>) -> ApiResult<Json<BulkResult>> {
    let min = settings::load(&app.db).await?.search.min_score;
    let archived = sqlx::query(
        "UPDATE jobs SET status = 'archived', applied_at = ?1, updated_at = ?1
         WHERE status = 'scored' AND score < ?2
           AND NOT EXISTS (SELECT 1 FROM runs r WHERE r.job_id = jobs.id AND r.status IN ('queued', 'running'))",
    )
    .bind(crate::db::now())
    .bind(i64::from(min))
    .execute(&app.db)
    .await?
    .rows_affected();
    app.events.job_changed(0);
    Ok(Json(BulkResult {
        queued: archived as u32,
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
        apply::queue(&app.db, id, ApplyMode::Submit).await?;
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
    /// Matches whose cover letter and CV started (Applying: Prepare).
    pub preparing: u32,
    /// Why the search did not start, if it did not.
    pub note: Option<String>,
}

/// "Run now": resume, search every source, finish stopped scoring and let
/// the "Applying" setting decide about open matches. It never applies.
pub async fn run_now(State(app): State<AppState>) -> ApiResult<Json<RunNowResult>> {
    settings::set_paused(&app.db, false).await?;
    let (searches, note) = match crate::sources::trigger_scan(&app, None).await {
        Ok(n) => (n as u32, None),
        Err(e) => (0, Some(e)),
    };
    let scoring = requeue_unscored(&app.db).await? as u32;
    let preparing = decide_matches(&app.db).await? as u32;
    app.pipeline.wake();
    app.scanner.wake();
    app.events.send(crate::events::Event::SourcesChanged);
    app.events.job_changed(0);
    Ok(Json(RunNowResult {
        searches,
        scoring,
        preparing,
        note,
    }))
}

async fn set_approval(db: &SqlitePool, job_id: i64, approval: &str) -> anyhow::Result<()> {
    sqlx::query("UPDATE jobs SET approval = ? WHERE id = ?")
        .bind(approval)
        .bind(job_id)
        .execute(db)
        .await?;
    Ok(())
}

/// A job waiting for the user's approval.
#[derive(Serialize, TS, Clone, Debug)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Approval {
    pub job: JobSummary,
    /// Applications the user sent to the same company before.
    pub earlier_applications: Vec<jobs::EarlierApplication>,
}

/// Jobs that wait for the user's approval, with their documents written,
/// best first.
pub async fn waiting(db: &SqlitePool) -> anyhow::Result<Vec<Approval>> {
    let ids: Vec<i64> = sqlx::query_scalar(
        "SELECT j.id FROM jobs j
         WHERE j.approval = 'waiting' AND j.status NOT IN ('applied', 'dismissed', 'archived')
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
            out.push(Approval {
                earlier_applications: jobs::earlier_applications(db, id).await?,
                job,
            });
        }
    }
    Ok(out)
}

pub async fn list(State(app): State<AppState>) -> ApiResult<Json<Vec<Approval>>> {
    Ok(Json(waiting(&app.db).await?))
}

/// "Not this one": the job leaves the Needs you page and is not offered
/// again.
pub async fn decline(State(app): State<AppState>, Path(job_id): Path<i64>) -> ApiResult<Json<Vec<Approval>>> {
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
