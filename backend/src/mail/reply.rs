//! Replies the user asked for. Mail never goes out on its own: a mail
//! from an employer waits on the Needs you page, and the user says what to
//! answer ("send my certificates again"). A task then writes that reply
//! and sends it, once, in the mail's conversation, with the files the user
//! has: the job's CV and cover letter, the general CV, the extra documents.

use axum::Json;
use axum::extract::{Path, State};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::SqlitePool;
use ts_rs::TS;

use super::{EmailView, account, client, open_emails, tools::Folder};
use crate::AppState;
use crate::db::now;
use crate::documents::DocumentKind;
use crate::error::{ApiError, ApiResult};
use crate::events::Event;
use crate::mcp::{empty_schema, parse_args, schema_of, tool_text};
use crate::sources::tasks::{self, TaskKind, TaskRow};

#[derive(Deserialize, TS)]
#[ts(export)]
pub struct ReplyRequest {
    /// What to answer, in the user's words.
    pub instruction: String,
}

/// POST /api/mail/{id}/reply: Questr writes and sends the reply.
pub async fn start(
    State(app): State<AppState>,
    Path(email_id): Path<i64>,
    Json(req): Json<ReplyRequest>,
) -> ApiResult<Json<Vec<EmailView>>> {
    let instruction = req.instruction.trim();
    if instruction.is_empty() {
        return Err(ApiError::bad_request("Say what Questr should answer."));
    }
    let row: Option<(String, Option<String>)> = sqlx::query_as(
        "SELECT e.status, t.status FROM emails e LEFT JOIN tasks t ON t.id = e.reply_task_id WHERE e.id = ?",
    )
    .bind(email_id)
    .fetch_optional(&app.db)
    .await?;
    let Some((status, task_status)) = row else {
        return Err(ApiError::not_found("No such email."));
    };
    if status != "open" {
        return Err(ApiError::bad_request("This mail is already done."));
    }
    if matches!(task_status.as_deref(), Some("queued" | "running")) {
        return Err(ApiError::bad_request(
            "Questr is already writing a reply to this mail.",
        ));
    }
    if !super::is_on(&app.db).await? {
        return Err(ApiError::bad_request(
            "Connect a mailbox first (Settings → Mail).",
        ));
    }
    let task_id = tasks::create(
        &app.db,
        TaskKind::Reply,
        None,
        Some(json!({ "emailId": email_id, "instruction": instruction })),
    )
    .await?;
    sqlx::query("UPDATE emails SET reply_task_id = ? WHERE id = ?")
        .bind(task_id)
        .bind(email_id)
        .execute(&app.db)
        .await?;
    app.scanner.wake();
    app.events.send(Event::MailChanged);
    Ok(Json(open_emails(&app.db).await?))
}

pub fn prompt(row: &TaskRow) -> String {
    let input = row.input();
    format!(
        "The user asks you to answer a mail from an employer. Their instruction:\n\n{}\n\nCall get_reply first.",
        input["instruction"].as_str().unwrap_or("")
    )
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ReportArgs {
    /// What you did, in one or two sentences in English: "Sent the two
    /// certificates to ..." or why you could not send the reply.
    details: String,
}

pub fn tools() -> Vec<Value> {
    vec![
        json!({
            "name": "get_reply",
            "description": "Start here. The mail to answer (its id for mail_read and reply_to), the user's instruction, the job, the user's contact data and writing style, and the files that can be attached (absolute paths): CV, cover letter, extra documents such as references, certificates and transcripts.",
            "inputSchema": empty_schema(),
        }),
        json!({
            "name": "report_reply",
            "description": "Say what you did, last: after sending the reply, or instead of it when you could not send it.",
            "inputSchema": schema_of::<ReportArgs>(),
        }),
    ]
}

pub async fn call(app: &AppState, row: &TaskRow, name: &str, args: Value) -> anyhow::Result<Value> {
    match name {
        "get_reply" => get_reply(app, row).await,
        "report_reply" => {
            let a: ReportArgs = match parse_args(args) {
                Ok(a) => a,
                Err(e) => return Ok(e),
            };
            sqlx::query("UPDATE tasks SET result = ? WHERE id = ?")
                .bind(a.details.trim())
                .bind(row.id)
                .execute(&app.db)
                .await?;
            Ok(tool_text("Saved. You are done.", false))
        }
        _ => Ok(tool_text(format!("Unknown tool: {name}"), true)),
    }
}

async fn get_reply(app: &AppState, row: &TaskRow) -> anyhow::Result<Value> {
    let input = row.input();
    let email_id = input["emailId"].as_i64().unwrap_or(0);
    type Row = (
        String,
        String,
        String,
        String,
        Option<i64>,
        Option<String>,
        Option<String>,
    );
    let email: Option<Row> = sqlx::query_as(
        "SELECT e.message_id, e.sender, e.subject, e.summary, e.job_id, j.title, j.company
         FROM emails e LEFT JOIN jobs j ON j.id = e.job_id WHERE e.id = ?",
    )
    .bind(email_id)
    .fetch_optional(&app.db)
    .await?;
    let Some((message_id, sender, subject, summary, job_id, title, company)) = email else {
        return Ok(tool_text(
            "The mail no longer exists. Report that and stop.",
            true,
        ));
    };
    let Some(account) = account::load(&app.db).await? else {
        return Ok(tool_text("No mailbox is connected. Report that and stop.", true));
    };
    let mut imap = client::imap(&account).await?;
    let inbox = Folder::Inbox.name(&account)?;
    let uid = imap.find(&inbox, &message_id).await.ok().flatten();
    imap.logout().await;
    let Some(uid) = uid else {
        return Ok(tool_text(
            "The mail is not in the inbox any more. Report that and stop.",
            true,
        ));
    };

    let dir = app.config.data_dir.join("work").join(format!("task-{}", row.id));
    std::fs::create_dir_all(&dir)?;
    let profile = crate::profile::load(&app.db).await?;
    let mut files = serde_json::Map::new();
    if let Some(job_id) = job_id {
        for (kind, key, base) in [
            (DocumentKind::Cv, "cv", "CV"),
            (DocumentKind::CoverLetter, "coverLetter", "Cover_letter"),
        ] {
            let pdf: Option<Vec<u8>> = sqlx::query_scalar(
                "SELECT pdf FROM documents WHERE job_id = ? AND kind = ? ORDER BY version DESC LIMIT 1",
            )
            .bind(job_id)
            .bind(kind.as_str())
            .fetch_optional(&app.db)
            .await?;
            if let Some(pdf) = pdf {
                files.insert(key.into(), json!(write(&dir, base, &profile.name, &pdf)?));
            }
        }
    }
    if !files.contains_key("cv") {
        let pdf: Option<Vec<u8>> = sqlx::query_scalar(
            "SELECT pdf FROM profile_documents WHERE kind = 'cv' ORDER BY version DESC LIMIT 1",
        )
        .fetch_optional(&app.db)
        .await?;
        if let Some(pdf) = pdf {
            files.insert("cv".into(), json!(write(&dir, "CV", &profile.name, &pdf)?));
        }
    }
    let mut extra = Vec::new();
    for (i, doc) in crate::extras::load_all(&app.db).await?.into_iter().enumerate() {
        let path = write(&dir, &doc.label, "", &doc.pdf)
            .or_else(|_| write(&dir, &format!("Document_{}", i + 1), "", &doc.pdf))?;
        extra.push(json!({ "label": doc.label, "path": path }));
    }
    files.insert("extra".into(), json!(extra));

    let sender_advice = super::sender(&app.db).await?.advice();
    let value = json!({
        "instruction": input["instruction"],
        "mail": {
            "id": format!("inbox/{uid}"),
            "from": sender,
            "subject": subject,
            "summary": summary,
        },
        "job": job_id.map(|id| json!({ "id": id, "title": title, "company": company })),
        "profile": {
            "name": profile.name,
            "email": profile.email,
            "phone": profile.phone,
            "writingStyle": profile.writing_style,
        },
        "files": files,
        "signature": sender_advice,
    });
    Ok(tool_text(serde_json::to_string_pretty(&value)?, false))
}

/// Writes a PDF as "<base>_<Name>.pdf" and returns its absolute path.
fn write(dir: &std::path::Path, base: &str, name: &str, pdf: &[u8]) -> anyhow::Result<String> {
    let base = crate::apply::file_name_part(base);
    anyhow::ensure!(!base.is_empty(), "empty file name");
    let name = crate::apply::file_name_part(name);
    let file = if name.is_empty() {
        format!("{base}.pdf")
    } else {
        format!("{base}_{name}.pdf")
    };
    let path = dir.join(file);
    std::fs::write(&path, pdf)?;
    Ok(path.display().to_string())
}

/// The end of a reply task: a sent reply settles the mail; otherwise the
/// mail stays open and the card says why.
pub async fn finish(
    db: &SqlitePool,
    row: &TaskRow,
    status: &mut &'static str,
    error: &mut Option<String>,
) -> anyhow::Result<()> {
    let sent: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM mail_log WHERE task_id = ? AND kind = 'sent')")
            .bind(row.id)
            .fetch_one(db)
            .await?;
    let result = tasks::task(db, row.id).await?.and_then(|t| t.result);
    if sent {
        *status = "done";
        *error = None;
        sqlx::query("UPDATE emails SET status = 'done', done_at = ? WHERE id = ?")
            .bind(now())
            .bind(row.input()["emailId"].as_i64().unwrap_or(0))
            .execute(db)
            .await?;
        if result.is_none() {
            sqlx::query("UPDATE tasks SET result = 'Reply sent' WHERE id = ?")
                .bind(row.id)
                .execute(db)
                .await?;
        }
    } else if *status == "done" {
        *status = "failed";
        *error = Some(result.unwrap_or_else(|| "The agent ended without sending the reply.".into()));
    }
    Ok(())
}
