//! A writer and a separate reviewer alternate on a private draft. Only an
//! approved PDF is promoted to the version history used for applications.
use anyhow::{Context, ensure};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use ts_rs::TS;

use crate::{db::now, jobs};

pub const MAX_REVISIONS: usize = 2;

#[derive(Serialize, Deserialize, JsonSchema, TS, Clone, Debug)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct DocumentReview {
    /// True only if every material concern was resolved and the PDF was inspected.
    pub approved: bool,
    /// One sentence about fit and accuracy, grounded in the posting and master CV.
    pub assessment: String,
    /// What you saw on the supplied page images, including any layout problems.
    pub layout: String,
    /// Concrete required changes. Empty if and only if approved.
    pub changes: Vec<String>,
}

impl DocumentReview {
    pub fn valid(&self) -> bool {
        !self.assessment.trim().is_empty()
            && !self.layout.trim().is_empty()
            && self.approved == self.changes.is_empty()
            && self.changes.iter().all(|s| !s.trim().is_empty())
    }
}

/// Rotate the step token for each turn. Invalidate the old writer before
/// extracting the PDF so a late tool call cannot modify a reviewed draft.
pub async fn next_turn(db: &SqlitePool, step_id: i64, reviewing: bool) -> anyhow::Result<String> {
    let token = uuid::Uuid::new_v4().simple().to_string();
    let mut tx = db.begin().await?;
    let changed = sqlx::query("UPDATE steps SET token = ?, result_saved = 0 WHERE id = ? AND status = 'running' AND result_saved = 1")
        .bind(&token).bind(step_id).execute(&mut *tx).await?;
    ensure!(
        changed.rows_affected() == 1,
        "The agent did not save its result. See the last message in the step log."
    );
    let updated = sqlx::query(
        "UPDATE writing_drafts SET reviewing = ?, verdict = NULL WHERE step_id = ? AND reviewing != ?",
    )
    .bind(reviewing)
    .bind(step_id)
    .bind(reviewing)
    .execute(&mut *tx)
    .await?;
    ensure!(updated.rows_affected() == 1, "No draft ready for this turn");
    tx.commit().await?;
    Ok(token)
}

pub async fn previews(db: &SqlitePool, step_id: i64) -> anyhow::Result<Vec<Vec<u8>>> {
    let (pdf, pages): (Vec<u8>, u32) =
        sqlx::query_as("SELECT pdf, pages FROM writing_drafts WHERE step_id = ? AND reviewing = 1")
            .bind(step_id)
            .fetch_one(db)
            .await?;
    let mut images = Vec::new();
    for page in 1..=pages {
        images.push(jobs::render_page(&pdf, page).await?);
    }
    Ok(images)
}

/// A failed or interrupted turn never publishes, even if it called the review tool.
pub async fn finish(db: &SqlitePool, step_id: i64, token: &str) -> anyhow::Result<DocumentReview> {
    let mut tx = db.begin().await?;
    let verdict: String = sqlx::query_scalar(
        "SELECT d.verdict FROM writing_drafts d JOIN steps s ON s.id=d.step_id
         WHERE s.id=? AND s.token=? AND s.status='running' AND s.result_saved=1
           AND d.reviewing=1 AND d.verdict IS NOT NULL",
    )
    .bind(step_id)
    .bind(token)
    .fetch_optional(&mut *tx)
    .await?
    .context("Reviewer finished without a verdict")?;
    let review: DocumentReview = serde_json::from_str(&verdict)?;
    ensure!(review.valid(), "Invalid review");
    if review.approved {
        sqlx::query("INSERT INTO documents(job_id,step_id,kind,version,data,pdf,pages,created_at,review)
            SELECT r.job_id, s.id, s.kind,
              (SELECT COALESCE(MAX(version),0)+1 FROM documents WHERE job_id=r.job_id AND kind=s.kind),
              d.data, d.pdf, d.pages, ?, d.verdict
            FROM writing_drafts d JOIN steps s ON s.id=d.step_id JOIN runs r ON r.id=s.run_id WHERE d.step_id=?")
            .bind(now()).bind(step_id).execute(&mut *tx).await?;
        sqlx::query("DELETE FROM writing_drafts WHERE step_id=?")
            .bind(step_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE steps SET token=NULL WHERE id=?")
            .bind(step_id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(review)
}
