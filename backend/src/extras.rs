//! Extra documents: PDFs the user uploads once (job references, degree
//! certificates, transcripts of grades) and the apply step adds to every
//! application whose form or mail can take them.

use axum::Json;
use axum::extract::{Multipart, Path, State};
use axum::response::IntoResponse;
use serde::Serialize;
use sqlx::SqlitePool;
use ts_rs::TS;

use crate::AppState;
use crate::db::now;
use crate::error::{ApiError, ApiResult};
use crate::events::Event;

/// One upload, at most.
pub const UPLOAD_MAX_BYTES: usize = 10 * 1024 * 1024;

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
}

/// An extra document with its content, for the apply step.
pub struct ExtraFile {
    pub label: String,
    pub pdf: Vec<u8>,
}

pub async fn load_all(db: &SqlitePool) -> anyhow::Result<Vec<ExtraFile>> {
    let rows: Vec<(String, Vec<u8>)> = sqlx::query_as("SELECT label, pdf FROM extra_documents ORDER BY id")
        .fetch_all(db)
        .await?;
    Ok(rows
        .into_iter()
        .map(|(label, pdf)| ExtraFile { label, pdf })
        .collect())
}

async fn list_all(db: &SqlitePool) -> anyhow::Result<Vec<ExtraDocument>> {
    let rows: Vec<(i64, String, String, i64, i64)> = sqlx::query_as(
        "SELECT id, label, file_name, length(pdf), created_at FROM extra_documents ORDER BY id",
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, label, file_name, size, created_at)| ExtraDocument {
            id,
            label,
            file_name,
            size,
            created_at,
            url: format!("/api/profile/extras/{id}/pdf"),
        })
        .collect())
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
    sqlx::query("INSERT INTO extra_documents (label, file_name, pdf, created_at) VALUES (?, ?, ?, ?)")
        .bind(label.chars().take(120).collect::<String>())
        .bind(&file_name)
        .bind(pdf)
        .bind(now())
        .execute(&app.db)
        .await?;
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
