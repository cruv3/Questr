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
use sqlx::SqlitePool;

use crate::AppState;
use crate::apply::{self, ApplyMode};
use crate::db::now;
use crate::error::{ApiError, ApiResult};
use crate::jobs::{self, JobSummary};
use crate::settings::{self, ApprovalMode};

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
    let active: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM runs WHERE job_id = ? AND status IN ('queued', 'running'))",
    )
    .bind(job_id)
    .fetch_one(db)
    .await?;
    if active {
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
