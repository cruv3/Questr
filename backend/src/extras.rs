//! Extra documents: PDFs the user uploads once (job references, degree
//! certificates, transcripts of grades) and the apply step adds to every
//! application whose form or mail can take them.
//!
//! Many forms take at most 2 MB a file, and scans are often larger. For such
//! a document Questr makes a smaller copy with Ghostscript. The apply step
//! uses that copy only after the user opened it and approved it: a copy
//! nobody looked at could be unreadable.

use std::process::Stdio;
use std::time::Duration;

use anyhow::{Context, ensure};
use axum::Json;
use axum::extract::{Multipart, Path, State};
use axum::response::IntoResponse;
use serde::Serialize;
use sqlx::SqlitePool;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use ts_rs::TS;

use crate::AppState;
use crate::db::now;
use crate::error::{ApiError, ApiResult};
use crate::events::Event;

/// One upload, at most.
pub const UPLOAD_MAX_BYTES: usize = 10 * 1024 * 1024;
/// What many application forms take per file ("2 MB"). Above it a document
/// gets a smaller copy.
pub const FORM_LIMIT_BYTES: usize = 2_000_000;

#[derive(Serialize, TS, Clone, Debug)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ExtraDocument {
    pub id: i64,
    /// What it is, for example "Reference letter Acme GmbH".
    pub label: String,
    /// The name of the uploaded file.
    pub file_name: String,
    pub size: i64,
    pub created_at: i64,
    pub url: String,
    /// Above the form limit: whether Questr could make a smaller copy.
    pub too_large: bool,
    pub small: Option<SmallCopy>,
}

/// The smaller copy of a large document.
#[derive(Serialize, TS, Clone, Debug)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SmallCopy {
    pub size: i64,
    /// The user looked at it and lets the agent upload it.
    pub approved: bool,
    pub url: String,
}

/// An extra document with its content, for the apply step.
pub struct ExtraFile {
    pub label: String,
    pub pdf: Vec<u8>,
    /// The smaller copy, only when the user approved it.
    pub small: Option<Vec<u8>>,
}

pub async fn load_all(db: &SqlitePool) -> anyhow::Result<Vec<ExtraFile>> {
    let rows: Vec<(String, Vec<u8>, Option<Vec<u8>>)> = sqlx::query_as(
        "SELECT label, pdf, CASE WHEN small_approved = 1 THEN small_pdf END FROM extra_documents ORDER BY id",
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(label, pdf, small)| ExtraFile { label, pdf, small })
        .collect())
}

type ListRow = (i64, String, String, i64, i64, Option<i64>, bool);
const LIST: &str = "SELECT id, label, file_name, length(pdf), created_at, length(small_pdf), small_approved = 1 FROM extra_documents";

fn document(r: ListRow) -> ExtraDocument {
    let (id, label, file_name, size, created_at, small, approved) = r;
    ExtraDocument {
        id,
        label,
        file_name,
        too_large: size as usize > FORM_LIMIT_BYTES,
        size,
        created_at,
        url: format!("/api/profile/extras/{id}/pdf"),
        small: small.map(|size| SmallCopy {
            size,
            approved,
            url: format!("/api/profile/extras/{id}/small.pdf"),
        }),
    }
}

pub async fn list_all(db: &SqlitePool) -> anyhow::Result<Vec<ExtraDocument>> {
    let rows: Vec<ListRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!("{LIST} ORDER BY id")))
        .fetch_all(db)
        .await?;
    Ok(rows.into_iter().map(document).collect())
}

pub async fn find(db: &SqlitePool, id: i64) -> anyhow::Result<Option<ExtraDocument>> {
    let row: Option<ListRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!("{LIST} WHERE id = ?")))
        .bind(id)
        .fetch_optional(db)
        .await?;
    Ok(row.map(document))
}

/// Read a single page of the original upload. Even a page that has text
/// can contain a scanned certificate or a grade written by hand.
pub(crate) struct Page {
    pub pages: u32,
    pub text: String,
    pub jpeg: Option<Vec<u8>>,
}

pub(crate) async fn read_page(pdf: &[u8], page: u32) -> anyhow::Result<Page> {
    let info = poppler("pdfinfo", &["-"], pdf, 128 * 1024).await?;
    let pages: u32 = String::from_utf8_lossy(&info)
        .lines()
        .rev()
        .find_map(|line| line.strip_prefix("Pages:")?.trim().parse().ok())
        .context("Cannot determine the number of pages in this PDF.")?;
    ensure!((1..=pages).contains(&page), "Choose a page from 1 to {pages}.");
    let n = page.to_string();
    let text = poppler(
        "pdftotext",
        &["-f", &n, "-l", &n, "-layout", "-nopgbrk", "-", "-"],
        pdf,
        32 * 1024,
    )
    .await
    .unwrap_or_default();
    let text = String::from_utf8_lossy(&text).trim().to_string();
    let jpeg = poppler(
        "pdftoppm",
        &[
            "-f",
            &n,
            "-l",
            &n,
            "-singlefile",
            "-scale-to",
            "1800",
            "-jpeg",
            "-",
        ],
        pdf,
        3 * 1024 * 1024,
    )
    .await
    .ok()
    .filter(|data| data.starts_with(&[0xff, 0xd8]));
    ensure!(
        jpeg.is_some() || !text.is_empty(),
        "Cannot read page {page} of this PDF."
    );
    Ok(Page { pages, text, jpeg })
}

/// Stream through Poppler without leaving a personal document on disk.
/// Bound the output as well as the runtime of each subprocess.
async fn poppler(program: &str, args: &[&str], pdf: &[u8], limit: u64) -> anyhow::Result<Vec<u8>> {
    let mut child = tokio::process::Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .with_context(|| format!("Cannot start {program}. Check the poppler-utils installation."))?;
    let mut input = child.stdin.take().unwrap();
    let mut output = child.stdout.take().unwrap().take(limit + 1);
    let mut data = Vec::new();
    tokio::time::timeout(Duration::from_secs(10), async {
        let write = async move { input.write_all(pdf).await };
        tokio::try_join!(write, output.read_to_end(&mut data))?;
        ensure!(data.len() as u64 <= limit, "The PDF output is too large.");
        ensure!(
            child.wait().await?.success(),
            "Cannot read this PDF. It may be damaged or password-protected."
        );
        Ok(data)
    })
    .await
    .context("Reading this PDF timed out.")?
}

/// Makes the smaller copy of a document above the form limit, if it has
/// none yet. The copy waits for the user's approval. Returns the document,
/// or `None` when there is no such document.
pub async fn ensure_small(db: &SqlitePool, id: i64) -> anyhow::Result<Option<ExtraDocument>> {
    let Some(doc) = find(db, id).await? else {
        return Ok(None);
    };
    if !doc.too_large || doc.small.is_some() {
        return Ok(Some(doc));
    }
    let pdf: Vec<u8> = sqlx::query_scalar("SELECT pdf FROM extra_documents WHERE id = ?")
        .bind(id)
        .fetch_one(db)
        .await?;
    if let Some(small) = compress(&pdf).await {
        sqlx::query("UPDATE extra_documents SET small_pdf = ?, small_approved = 0 WHERE id = ?")
            .bind(small)
            .bind(id)
            .execute(db)
            .await?;
    }
    find(db, id).await
}

/// Lets the apply step use the smaller copy, or stops it.
pub async fn set_small_approved(db: &SqlitePool, id: i64, approved: bool) -> anyhow::Result<bool> {
    let done =
        sqlx::query("UPDATE extra_documents SET small_approved = ? WHERE id = ? AND small_pdf IS NOT NULL")
            .bind(approved)
            .bind(id)
            .execute(db)
            .await?;
    Ok(done.rows_affected() == 1)
}

/// Ghostscript settings, from the sharpest: images at 150 dpi, then lower.
/// Text and vector graphics stay sharp in every one.
const QUALITIES: [Option<u32>; 3] = [None, Some(120), Some(96)];

/// A smaller copy of a PDF with Ghostscript: the sharpest that fits the
/// form limit, else the smallest one. `None` when Ghostscript is missing or
/// fails, or no copy is smaller than the original.
async fn compress(pdf: &[u8]) -> Option<Vec<u8>> {
    let dir = std::env::temp_dir().join(format!("questr-small-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).ok()?;
    let input = dir.join("in.pdf");
    std::fs::write(&input, pdf).ok()?;
    let mut best: Option<Vec<u8>> = None;
    for dpi in QUALITIES {
        let output = dir.join("out.pdf");
        let mut cmd = tokio::process::Command::new("gs");
        cmd.args([
            "-sDEVICE=pdfwrite",
            "-dCompatibilityLevel=1.6",
            "-dPDFSETTINGS=/ebook",
            "-dNOPAUSE",
            "-dQUIET",
            "-dBATCH",
            "-dSAFER",
        ]);
        if let Some(dpi) = dpi {
            cmd.args([
                "-dDownsampleColorImages=true",
                "-dDownsampleGrayImages=true",
                &format!("-dColorImageResolution={dpi}"),
                &format!("-dGrayImageResolution={dpi}"),
            ]);
        }
        cmd.arg(format!("-sOutputFile={}", output.display())).arg(&input);
        let ok = matches!(cmd.output().await, Ok(o) if o.status.success());
        let copy = if ok { std::fs::read(&output).ok() } else { None };
        let Some(copy) = copy.filter(|c| !c.is_empty() && c.len() < pdf.len()) else {
            continue;
        };
        let fits = copy.len() <= FORM_LIMIT_BYTES;
        if best.as_ref().is_none_or(|b| copy.len() < b.len()) {
            best = Some(copy);
        }
        if fits {
            break;
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    best
}

pub async fn list(State(app): State<AppState>) -> ApiResult<Json<Vec<ExtraDocument>>> {
    Ok(Json(list_all(&app.db).await?))
}

/// An upload as multipart form data: `label` and `file` (a PDF).
pub async fn upload(State(app): State<AppState>, mut form: Multipart) -> ApiResult<Json<Vec<ExtraDocument>>> {
    let bad = |e: axum::extract::multipart::MultipartError| ApiError::bad_request(e.body_text());
    let mut label = String::new();
    let mut file: Option<(String, Vec<u8>)> = None;
    while let Some(field) = form.next_field().await.map_err(bad)? {
        match field.name().unwrap_or("") {
            "label" => label = field.text().await.map_err(bad)?,
            "file" => {
                let name = field.file_name().unwrap_or("document.pdf").to_string();
                file = Some((name, field.bytes().await.map_err(bad)?.to_vec()));
            }
            _ => {}
        }
    }
    let Some((file_name, pdf)) = file.filter(|(_, b)| !b.is_empty()) else {
        return Err(ApiError::bad_request("Choose a PDF file."));
    };
    if !pdf.starts_with(b"%PDF") {
        return Err(ApiError::bad_request(
            "Only PDF files are possible. Scan or export the document as a PDF.",
        ));
    }
    let label = match label.trim() {
        "" => file_name
            .trim_end_matches(".pdf")
            .trim_end_matches(".PDF")
            .to_string(),
        l => l.to_string(),
    };
    let id =
        sqlx::query("INSERT INTO extra_documents (label, file_name, pdf, created_at) VALUES (?, ?, ?, ?)")
            .bind(label.chars().take(120).collect::<String>())
            .bind(&file_name)
            .bind(pdf)
            .bind(now())
            .execute(&app.db)
            .await?
            .last_insert_rowid();
    // A large scan gets its smaller copy right away, for the user to check.
    ensure_small(&app.db, id).await?;
    app.events.send(Event::ProfileChanged);
    Ok(Json(list_all(&app.db).await?))
}

pub async fn delete(State(app): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<Vec<ExtraDocument>>> {
    sqlx::query("DELETE FROM extra_documents WHERE id = ?")
        .bind(id)
        .execute(&app.db)
        .await?;
    app.events.send(Event::ProfileChanged);
    Ok(Json(list_all(&app.db).await?))
}

/// Makes the smaller copy of a large document now.
pub async fn make_small(
    State(app): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Json<Vec<ExtraDocument>>> {
    match ensure_small(&app.db, id).await? {
        None => return Err(ApiError::not_found("No such document.")),
        Some(d) if !d.too_large => {
            return Err(ApiError::bad_request("This document is small enough already."));
        }
        Some(d) if d.small.is_none() => {
            return Err(ApiError::bad_request(
                "Questr could not make a smaller copy of this PDF. Scan it again at a lower resolution (150 to 200 dpi) and upload that.",
            ));
        }
        Some(_) => {}
    }
    app.events.send(Event::ProfileChanged);
    Ok(Json(list_all(&app.db).await?))
}

/// The user looked at the smaller copy: the agent may upload it.
pub async fn approve_small(
    State(app): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Json<Vec<ExtraDocument>>> {
    if !set_small_approved(&app.db, id, true).await? {
        return Err(ApiError::not_found("This document has no smaller copy."));
    }
    app.events.send(Event::ProfileChanged);
    Ok(Json(list_all(&app.db).await?))
}

/// Throws the smaller copy away.
pub async fn discard_small(
    State(app): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Json<Vec<ExtraDocument>>> {
    sqlx::query("UPDATE extra_documents SET small_pdf = NULL, small_approved = 0 WHERE id = ?")
        .bind(id)
        .execute(&app.db)
        .await?;
    app.events.send(Event::ProfileChanged);
    Ok(Json(list_all(&app.db).await?))
}

pub async fn small_pdf(State(app): State<AppState>, Path(id): Path<i64>) -> ApiResult<impl IntoResponse> {
    let row: Option<(Option<Vec<u8>>, String)> =
        sqlx::query_as("SELECT small_pdf, file_name FROM extra_documents WHERE id = ?")
            .bind(id)
            .fetch_optional(&app.db)
            .await?;
    let Some((Some(pdf), file_name)) = row else {
        return Err(ApiError::not_found("This document has no smaller copy."));
    };
    let base = file_name.trim_end_matches(".pdf").trim_end_matches(".PDF");
    let safe: String = format!("{base}_small.pdf")
        .chars()
        .filter(|c| !matches!(c, '"' | '\\' | '\r' | '\n'))
        .collect();
    Ok(crate::jobs::pdf_response(pdf, &safe))
}

pub async fn pdf(State(app): State<AppState>, Path(id): Path<i64>) -> ApiResult<impl IntoResponse> {
    let row: Option<(Vec<u8>, String)> =
        sqlx::query_as("SELECT pdf, file_name FROM extra_documents WHERE id = ?")
            .bind(id)
            .fetch_optional(&app.db)
            .await?;
    let Some((pdf, file_name)) = row else {
        return Err(ApiError::not_found("No such document."));
    };
    let safe: String = file_name
        .chars()
        .filter(|c| !matches!(c, '"' | '\\' | '\r' | '\n'))
        .collect();
    Ok(crate::jobs::pdf_response(pdf, &safe))
}
