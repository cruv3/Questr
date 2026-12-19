//! Replies the user asked for. Mail never goes out on its own: a mail
//! from an employer waits on the Needs you page, and the user may say what
//! to answer ("send my certificates again"). A task then suggests a reply,
//! with the files the user has (the job's CV and cover letter, the general
//! CV, the extra documents) and tips. The user reads and edits it, asks
//! for changes (a new task that gets the previous suggestion) or sends it:
//! Questr sends it then, once, in the mail's conversation.

use axum::Json;
use axum::extract::{Path, State};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::SqlitePool;
use ts_rs::TS;

use super::tools::{self, Folder, Scope};
use super::{EmailView, account, client, open_emails};
use crate::AppState;
use crate::db::now;
use crate::documents::DocumentKind;
use crate::error::{ApiError, ApiResult};
use crate::events::Event;
use crate::format::{self, ApplicationFormat};
use crate::mcp::{empty_schema, parse_args, schema_of, tool_text};
use crate::sources::tasks::{self, TaskKind, TaskRow};

#[derive(Deserialize, TS)]
#[ts(export)]
pub struct ReplyRequest {
    /// What to answer, in the user's words; or, when a suggestion is
    /// there, what to change in it. Empty: Questr suggests an answer.
    #[serde(default)]
    pub instruction: String,
}

/// The reply Questr suggests, stored on the mail until the user sends or
/// discards it.
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct StoredDraft {
    pub task_id: i64,
    pub to: Vec<String>,
    #[serde(default)]
    pub cc: Vec<String>,
    pub subject: String,
    pub text: String,
    pub signature: Vec<String>,
    /// Absolute paths in the task's folder.
    #[serde(default)]
    pub attachments: Vec<String>,
    #[serde(default)]
    pub tips: Vec<String>,
}

/// The suggested reply as the page shows it.
#[derive(Serialize, TS, Clone, Debug)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ReplyDraft {
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub subject: String,
    pub text: String,
    /// Closing and signature, one line each.
    pub signature: Vec<String>,
    /// File names of the attachments.
    pub attachments: Vec<String>,
    /// Hints for the user: what to check, add or decide before sending.
    pub tips: Vec<String>,
}

impl StoredDraft {
    pub fn view(&self) -> ReplyDraft {
        ReplyDraft {
            to: self.to.clone(),
            cc: self.cc.clone(),
            subject: self.subject.clone(),
            text: self.text.clone(),
            signature: self.signature.clone(),
            attachments: self
                .attachments
                .iter()
                .map(|p| {
                    std::path::Path::new(p)
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_else(|| p.clone())
                })
                .collect(),
            tips: self.tips.clone(),
        }
    }
}

async fn stored_draft(db: &SqlitePool, email_id: i64) -> anyhow::Result<Option<StoredDraft>> {
    let raw: Option<Option<String>> = sqlx::query_scalar("SELECT reply_draft FROM emails WHERE id = ?")
        .bind(email_id)
        .fetch_optional(db)
        .await?;
    Ok(raw.flatten().and_then(|r| serde_json::from_str(&r).ok()))
}

/// An open mail whose reply may change: not done, no reply being written.
async fn open_for_reply(db: &SqlitePool, email_id: i64) -> ApiResult<()> {
    let row: Option<(String, Option<String>)> = sqlx::query_as(
        "SELECT e.status, t.status FROM emails e LEFT JOIN tasks t ON t.id = e.reply_task_id WHERE e.id = ?",
    )
    .bind(email_id)
    .fetch_optional(db)
    .await?;
    let Some((status, task_status)) = row else {
        return Err(ApiError::not_found("No such email."));
    };
    if status != "open" {
        return Err(ApiError::bad_request("This mail is already done."));
    }
    if matches!(task_status.as_deref(), Some("queued" | "running")) {
        return Err(ApiError::bad_request(
            "Questr is still writing a reply to this mail.",
        ));
    }
    Ok(())
}

/// POST /api/mail/{id}/reply: Questr suggests a reply, or changes its
/// suggestion as the user says. Nothing is sent: the user reads it first.
pub async fn start(
    State(app): State<AppState>,
    Path(email_id): Path<i64>,
    Json(req): Json<ReplyRequest>,
) -> ApiResult<Json<Vec<EmailView>>> {
    open_for_reply(&app.db, email_id).await?;
    if !super::is_on(&app.db).await? {
        return Err(ApiError::bad_request(
            "Connect a mailbox first (Settings → Mail).",
        ));
    }
    let previous = stored_draft(&app.db, email_id).await?;
    let task_id = tasks::create(
        &app.db,
        TaskKind::Reply,
        None,
        Some(json!({
            "emailId": email_id,
            "instruction": req.instruction.trim(),
            "previous": previous,
            // The user waits for it: it runs even while Questr is paused.
            "manual": true,
        })),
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

#[derive(Deserialize, TS)]
#[ts(export)]
pub struct SendReplyRequest {
    /// The subject and text as the user left them.
    pub subject: String,
    pub text: String,
}

/// POST /api/mail/{id}/reply/send: sends the suggested reply, with the
/// user's edits, in the mail's conversation. The mail is then done.
pub async fn send(
    State(app): State<AppState>,
    Path(email_id): Path<i64>,
    Json(req): Json<SendReplyRequest>,
) -> ApiResult<Json<Vec<EmailView>>> {
    open_for_reply(&app.db, email_id).await?;
    let Some(draft) = stored_draft(&app.db, email_id).await? else {
        return Err(ApiError::bad_request("There is no suggested reply to send."));
    };
    let (subject, text) = (req.subject.trim(), req.text.trim());
    if subject.is_empty() || text.is_empty() {
        return Err(ApiError::bad_request("The reply needs a subject and a text."));
    }
    let Some(account) = account::load(&app.db).await? else {
        return Err(ApiError::bad_request(
            "Connect a mailbox first (Settings → Mail).",
        ));
    };
    let message_id: String = sqlx::query_scalar("SELECT message_id FROM emails WHERE id = ?")
        .bind(email_id)
        .fetch_one(&app.db)
        .await?;
    let scope = Scope::Task {
        task_id: draft.task_id,
    };
    let files = tools::attachments(&app, scope, &draft.attachments).map_err(ApiError::bad_request)?;

    // The mail may have been archived or sorted into a watched folder.
    let mut imap = client::imap(&account)
        .await
        .map_err(|e| ApiError::bad_request(format!("Could not reach the mailbox: {e:#}")))?;
    let inbox = Folder::Inbox.name(&account)?;
    let header = match imap.find(&inbox, &message_id).await {
        Ok(Some(uid)) => imap.header(&inbox, uid).await.ok().flatten(),
        _ => None,
    };
    imap.logout().await;

    let from_name = crate::profile::load(&app.db).await?.name;
    let built = client::build(
        &account,
        &client::Draft {
            from_name: &from_name,
            to: &draft.to,
            cc: &draft.cc,
            subject,
            text,
            signature: &draft.signature,
            reply_to: header.as_ref(),
            attachments: files,
        },
    )
    .map_err(|e| ApiError::bad_request(format!("{e:#}")))?;
    tools::send_built(&app, &account, scope, &built, &draft.to, subject)
        .await
        .map_err(|e| ApiError::bad_request(format!("The reply was not sent: {e:#}")))?;
    sqlx::query("UPDATE emails SET status = 'done', done_at = ?, reply_draft = NULL WHERE id = ?")
        .bind(now())
        .bind(email_id)
        .execute(&app.db)
        .await?;
    sqlx::query("UPDATE tasks SET result = 'Reply sent' WHERE id = ?")
        .bind(draft.task_id)
        .execute(&app.db)
        .await?;
    app.events.send(Event::MailChanged);
    Ok(Json(open_emails(&app.db).await?))
}

/// DELETE /api/mail/{id}/reply: throws the suggested reply away.
pub async fn discard(
    State(app): State<AppState>,
    Path(email_id): Path<i64>,
) -> ApiResult<Json<Vec<EmailView>>> {
    open_for_reply(&app.db, email_id).await?;
    sqlx::query("UPDATE emails SET reply_draft = NULL WHERE id = ?")
        .bind(email_id)
        .execute(&app.db)
        .await?;
    app.events.send(Event::MailChanged);
    Ok(Json(open_emails(&app.db).await?))
}

pub fn prompt(row: &TaskRow) -> String {
    let input = row.input();
    let instruction = input["instruction"].as_str().unwrap_or("").trim();
    let revising = !input["previous"].is_null();
    let ask = match (revising, instruction.is_empty()) {
        (false, true) => "The user asks you to suggest a reply to a mail from an employer. They gave no instruction: suggest the answer that fits best.".to_string(),
        (false, false) => format!(
            "The user asks you to suggest a reply to a mail from an employer. Their instruction:\n\n{instruction}"
        ),
        (true, true) => "The user asks you to improve your suggested reply to a mail from an employer.".to_string(),
        (true, false) => format!(
            "The user read your suggested reply to a mail from an employer and wants changes:\n\n{instruction}"
        ),
    };
    format!("{ask}\n\nNothing is sent: you save a suggestion with propose_reply. Call get_reply first.")
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ProposeArgs {
    /// Recipients: "name@example.com" or "Name <name@example.com>".
    to: Vec<String>,
    #[serde(default)]
    cc: Vec<String>,
    /// "Re: " and the mail's subject.
    subject: String,
    /// The message from the greeting to the last sentence, in paragraphs
    /// separated by an empty line. Plain text, no Markdown.
    text: String,
    /// The closing and the signature, one line each.
    signature: Vec<String>,
    /// Absolute paths of the PDF files from get_reply to attach.
    #[serde(default)]
    attachments: Vec<String>,
    /// One to three short hints for the user, in English: what to check,
    /// fill in or decide before sending (a missing fact, a date to
    /// confirm, a question worth asking). Empty when there is nothing.
    #[serde(default)]
    tips: Vec<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ReportArgs {
    /// Why you could not suggest a reply, in one or two sentences in
    /// English.
    details: String,
}

pub fn tools() -> Vec<Value> {
    vec![
        json!({
            "name": "get_reply",
            "description": "Start here. The mail to answer (its id for mail_read), the user's instruction, your previous suggestion if the user wants changes, the job, the user's contact data and writing style, and the files that can be attached (absolute paths): CV, cover letter, extra documents such as references, certificates and transcripts.",
            "inputSchema": empty_schema(),
        }),
        json!({
            "name": "propose_reply",
            "description": "Save your suggested reply with tips for the user. Nothing is sent: the user reads it, edits it, asks for changes or sends it. Call it once, last.",
            "inputSchema": schema_of::<ProposeArgs>(),
        }),
        json!({
            "name": "report_reply",
            "description": "Only when you cannot suggest a reply: say why.",
            "inputSchema": schema_of::<ReportArgs>(),
        }),
    ]
}

pub async fn call(app: &AppState, row: &TaskRow, name: &str, args: Value) -> anyhow::Result<Value> {
    match name {
        "get_reply" => get_reply(app, row).await,
        "propose_reply" => {
            let a: ProposeArgs = match parse_args(args) {
                Ok(a) => a,
                Err(e) => return Ok(e),
            };
            if a.text.trim().is_empty() || a.subject.trim().is_empty() || a.to.is_empty() {
                return Ok(tool_text("to, subject and text are needed.", true));
            }
            if let Err(e) = tools::attachments(app, Scope::Task { task_id: row.id }, &a.attachments) {
                return Ok(tool_text(e, true));
            }
            let draft = StoredDraft {
                task_id: row.id,
                to: a.to,
                cc: a.cc,
                subject: a.subject.trim().to_string(),
                text: a.text.trim().to_string(),
                signature: a.signature,
                attachments: a.attachments.iter().map(|p| p.trim().to_string()).collect(),
                tips: a
                    .tips
                    .into_iter()
                    .map(|t| t.trim().to_string())
                    .filter(|t| !t.is_empty())
                    .take(3)
                    .collect(),
            };
            sqlx::query("UPDATE emails SET reply_draft = ? WHERE id = ?")
                .bind(serde_json::to_string(&draft)?)
                .bind(row.input()["emailId"].as_i64().unwrap_or(0))
                .execute(&app.db)
                .await?;
            sqlx::query("UPDATE tasks SET result = 'Reply suggested' WHERE id = ?")
                .bind(row.id)
                .execute(&app.db)
                .await?;
            app.events.send(Event::MailChanged);
            Ok(tool_text(
                "Saved. The user reads it and sends it or asks for changes. You are done.",
                false,
            ))
        }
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
        Option<String>,
    );
    let email: Option<Row> = sqlx::query_as(
        "SELECT e.message_id, e.sender, e.subject, e.summary, e.job_id, j.title, j.company, j.description
         FROM emails e LEFT JOIN jobs j ON j.id = e.job_id WHERE e.id = ?",
    )
    .bind(email_id)
    .fetch_optional(&app.db)
    .await?;
    let Some((message_id, sender, subject, summary, job_id, title, company, description)) = email else {
        return Ok(tool_text(
            "The mail no longer exists. Report that and stop.",
            true,
        ));
    };
    let Some(account) = account::load(&app.db).await? else {
        return Ok(tool_text("No mailbox is connected. Report that and stop.", true));
    };
    let mut imap = client::imap(&account).await?;
    let mut folders = vec![
        (Folder::Inbox, Folder::Inbox.name(&account)?),
        (Folder::Job, Folder::Job.name(&account)?),
    ];
    folders.extend(
        super::watched_folders(&app.db)
            .await?
            .into_iter()
            .map(|name| (Folder::Custom(name.clone()), name)),
    );
    folders.sort_by(|a, b| a.1.cmp(&b.1));
    folders.dedup_by(|a, b| a.1 == b.1);
    let mut found = None;
    for (folder, folder_name) in folders {
        if let Ok(Some(uid)) = imap.find(&folder_name, &message_id).await
            && let Some(header) = imap.header(&folder_name, uid).await.ok().flatten()
        {
            found = Some((folder, uid, header));
            break;
        }
    }
    imap.logout().await;
    let Some((folder, uid, _header)) = found else {
        return Ok(tool_text(
            "The original mail could not be found in the inbox, the Gmail job label, or watched folders. Report that and stop.",
            true,
        ));
    };

    let dir = app.config.data_dir.join("work").join(format!("task-{}", row.id));
    std::fs::create_dir_all(&dir)?;
    let profile = crate::profile::load(&app.db).await?;
    let mut files = serde_json::Map::new();
    let mut short_answer = None;
    let description = description.as_deref().unwrap_or_default();
    let format = format::detect(description);
    if let Some(job_id) = job_id {
        for (kind, key, base) in [
            (DocumentKind::Cv, "cv", "CV"),
            (DocumentKind::CoverLetter, "coverLetter", "Cover_letter"),
        ] {
            let doc: Option<(Vec<u8>, String)> = sqlx::query_as(
                "SELECT pdf, data FROM documents WHERE job_id = ? AND kind = ? ORDER BY version DESC LIMIT 1",
            )
            .bind(job_id)
            .bind(kind.as_str())
            .fetch_optional(&app.db)
            .await?;
            if let Some((pdf, data)) = doc {
                if kind == DocumentKind::CoverLetter {
                    let Some(text) = crate::apply::response_text(format, description, &data) else {
                        continue;
                    };
                    if format == ApplicationFormat::ShortAnswer {
                        short_answer = Some(text);
                        continue;
                    }
                }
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
    // The previous suggestion, without Questr's own bookkeeping.
    let previous = serde_json::from_value::<StoredDraft>(input["previous"].clone())
        .ok()
        .map(|d| {
            json!({
                "to": d.to,
                "cc": d.cc,
                "subject": d.subject,
                "text": d.text,
                "signature": d.signature,
                "attachments": d.attachments.iter().map(|p| {
                    std::path::Path::new(p).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
                }).collect::<Vec<_>>(),
                "tips": d.tips,
            })
        });
    let value = json!({
        "instruction": input["instruction"],
        "previous": previous,
        "mail": {
            "id": tools::id_of(&folder, uid),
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
        "shortAnswer": short_answer,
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

/// The end of a reply task: a saved suggestion waits for the user;
/// otherwise the card says why there is none.
pub async fn finish(
    db: &SqlitePool,
    row: &TaskRow,
    status: &mut &'static str,
    error: &mut Option<String>,
) -> anyhow::Result<()> {
    let email_id = row.input()["emailId"].as_i64().unwrap_or(0);
    let suggested = stored_draft(db, email_id)
        .await?
        .is_some_and(|d| d.task_id == row.id);
    let result = tasks::task(db, row.id).await?.and_then(|t| t.result);
    if suggested {
        *status = "done";
        *error = None;
    } else if *status == "done" {
        *status = "failed";
        *error = Some(result.unwrap_or_else(|| "The agent ended without suggesting a reply.".into()));
    }
    Ok(())
}
