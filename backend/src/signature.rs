//! The user's handwritten signature: drawn once on the Profile page, stored
//! as a PNG with a transparent background, and printed on every cover letter
//! and German CV.
//!
//! When it changes, the documents of jobs not applied to yet are rendered
//! again from their data, as a new version, so the next application carries
//! the new signature. Sent documents stay as they were sent.

use axum::Json;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::header;
use axum::response::IntoResponse;
use serde::Serialize;
use sqlx::SqlitePool;
use ts_rs::TS;

use crate::AppState;
use crate::db::now;
use crate::documents::{self, DocumentKind, Rendered};
use crate::error::{ApiError, ApiResult};
use crate::events::Event;

/// A drawn signature is a few kilobytes; this leaves room for a scan.
pub const MAX_BYTES: usize = 2 * 1024 * 1024;

#[derive(Serialize, TS, Clone, Debug)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SignatureView {
    /// The PNG, or `None` when the user has not drawn one.
    pub url: Option<String>,
    pub updated_at: Option<i64>,
    /// Documents rendered again with the new signature by the last change.
    pub updated_documents: i64,
    /// Documents left as they were because the signature would have made
    /// them a page longer (a full one-page CV). They get it when they are
    /// written again.
    pub skipped_documents: i64,
}

pub async fn load(db: &SqlitePool) -> anyhow::Result<Option<Vec<u8>>> {
    Ok(sqlx::query_scalar("SELECT png FROM signature WHERE id = 1")
        .fetch_optional(db)
        .await?)
}

/// Renders a document with the user's signature, if they have one. The
/// inner error is a short text an agent can act on.
pub async fn render_draft(
    db: &SqlitePool,
    kind: DocumentKind,
    data: &serde_json::Value,
) -> anyhow::Result<Result<Rendered, String>> {
    let rendered = render(db, kind, data).await?;
    if let Ok(pdf) = &rendered
        && pdf.pages > kind.max_pages()
    {
        return Ok(Err(format!(
            "Not saved. The PDF has {} pages. Shorten it to at most {} and save again.",
            pdf.pages,
            kind.max_pages()
        )));
    }
    Ok(rendered)
}

async fn render(
    db: &SqlitePool,
    kind: DocumentKind,
    data: &serde_json::Value,
) -> anyhow::Result<Result<Rendered, String>> {
    let signature = load(db).await?;
    let data = data.clone();
    Ok(tokio::task::spawn_blocking(move || documents::render(kind, &data, signature.as_deref())).await?)
}

async fn view(
    db: &SqlitePool,
    (updated_documents, skipped_documents): (i64, i64),
) -> anyhow::Result<SignatureView> {
    let at: Option<i64> = sqlx::query_scalar("SELECT updated_at FROM signature WHERE id = 1")
        .fetch_optional(db)
        .await?;
    Ok(SignatureView {
        // The time busts the browser's cache when the signature changes.
        url: at.map(|at| format!("/api/profile/signature/png?v={at}")),
        updated_at: at,
        updated_documents,
        skipped_documents,
    })
}

pub async fn get(State(app): State<AppState>) -> ApiResult<Json<SignatureView>> {
    Ok(Json(view(&app.db, (0, 0)).await?))
}

pub async fn png(State(app): State<AppState>) -> ApiResult<impl IntoResponse> {
    let Some(png) = load(&app.db).await? else {
        return Err(ApiError::not_found("No signature yet."));
    };
    Ok((
        [
            (header::CONTENT_TYPE, "image/png"),
            (header::CACHE_CONTROL, "private, max-age=3600"),
        ],
        png,
    ))
}

/// The body is the PNG itself.
pub async fn put(State(app): State<AppState>, body: Bytes) -> ApiResult<Json<SignatureView>> {
    if !body.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err(ApiError::bad_request("The signature must be a PNG image."));
    }
    if body.len() > MAX_BYTES {
        return Err(ApiError::bad_request(
            "The signature image is too large (at most 2 MB).",
        ));
    }
    // A PNG Typst cannot read would break every document: try it first.
    let probe = body.to_vec();
    let check = tokio::task::spawn_blocking(move || {
        documents::render(
            DocumentKind::CoverLetter,
            &documents::sample_letter(),
            Some(&probe),
        )
    })
    .await
    .map_err(anyhow::Error::from)?;
    if let Err(message) = check {
        return Err(ApiError::bad_request(format!(
            "Questr cannot use this image: {message}"
        )));
    }
    sqlx::query(
        "INSERT INTO signature (id, png, updated_at) VALUES (1, ?, ?)
         ON CONFLICT (id) DO UPDATE SET png = excluded.png, updated_at = excluded.updated_at",
    )
    .bind(body.to_vec())
    .bind(now())
    .execute(&app.db)
    .await?;
    let updated = rerender_pending(&app).await?;
    app.events.send(Event::ProfileChanged);
    Ok(Json(view(&app.db, updated).await?))
}

pub async fn delete(State(app): State<AppState>) -> ApiResult<Json<SignatureView>> {
    sqlx::query("DELETE FROM signature").execute(&app.db).await?;
    let updated = rerender_pending(&app).await?;
    app.events.send(Event::ProfileChanged);
    Ok(Json(view(&app.db, updated).await?))
}

/// Renders the newest cover letter and CV of every job not applied to yet,
/// and the newest general CV, again with the current signature, each as a
/// new version, unless that makes them longer. Returns how many documents
/// it rendered and how many it left alone.
async fn rerender_pending(app: &AppState) -> anyhow::Result<(i64, i64)> {
    let docs: Vec<(i64, String, String, i64)> = sqlx::query_as(
        "SELECT d.job_id, d.kind, d.data, d.pages FROM documents d
         WHERE d.version = (SELECT MAX(version) FROM documents x WHERE x.job_id = d.job_id AND x.kind = d.kind)
           AND NOT EXISTS (SELECT 1 FROM applications a WHERE a.job_id = d.job_id
                           AND a.outcome IN ('submitted', 'maybe_submitted'))
           AND (SELECT status FROM jobs WHERE id = d.job_id) NOT IN ('applied', 'dismissed', 'archived')",
    )
    .fetch_all(&app.db)
    .await?;
    let mut count = 0;
    let mut skipped = 0;
    for (job_id, kind, data, pages) in docs {
        let Some(kind) = DocumentKind::parse(&kind) else {
            continue;
        };
        let Ok(data) = serde_json::from_str::<serde_json::Value>(&data) else {
            continue;
        };
        if data.get("answer").is_some() {
            continue;
        }
        let rendered = match render(&app.db, kind, &data).await? {
            Ok(r) => r,
            Err(message) => {
                tracing::warn!(job_id, "signature: cannot render again: {message}");
                continue;
            }
        };
        if rendered.pages as i64 > pages {
            skipped += 1;
            continue;
        }
        sqlx::query(
            "INSERT INTO documents (job_id, step_id, kind, version, data, pdf, pages, created_at)
             VALUES (?, NULL, ?, (SELECT COALESCE(MAX(version), 0) + 1 FROM documents WHERE job_id = ? AND kind = ?), ?, ?, ?, ?)",
        )
        .bind(job_id)
        .bind(kind.as_str())
        .bind(job_id)
        .bind(kind.as_str())
        .bind(data.to_string())
        .bind(&rendered.pdf)
        .bind(rendered.pages as i64)
        .bind(now())
        .execute(&app.db)
        .await?;
        app.events.job_changed(job_id);
        count += 1;
    }

    let general: Option<(String, i64)> = sqlx::query_as(
        "SELECT data, pages FROM profile_documents WHERE kind = 'cv' ORDER BY version DESC LIMIT 1",
    )
    .fetch_optional(&app.db)
    .await?;
    if let Some((data, pages)) = general
        && let Ok(data) = serde_json::from_str::<serde_json::Value>(&data)
        && let Ok(rendered) = render(&app.db, DocumentKind::Cv, &data).await?
    {
        if rendered.pages as i64 > pages {
            return Ok((count, skipped + 1));
        }
        sqlx::query(
            "INSERT INTO profile_documents (kind, version, data, pdf, pages, chat_id, created_at)
             VALUES ('cv', (SELECT COALESCE(MAX(version), 0) + 1 FROM profile_documents WHERE kind = 'cv'), ?, ?, ?, NULL, ?)",
        )
        .bind(data.to_string())
        .bind(&rendered.pdf)
        .bind(rendered.pages as i64)
        .bind(now())
        .execute(&app.db)
        .await?;
        count += 1;
    }
    Ok((count, skipped))
}
