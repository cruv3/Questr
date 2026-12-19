//! The agent's mail tools. Questr's MCP server offers them to a turn only as
//! far as its [`MailAccess`] allows, and checks that again on every call:
//! the agent never sees the login, cannot delete mail, may attach only the
//! files of its own apply step, and sends at most one mail per step.

use std::path::{Path, PathBuf};

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use super::MailAccess;
use super::account::{self, Account};
use super::client::{self, Draft, Header, Imap};
use crate::AppState;
use crate::db::now;
use crate::mcp::{parse_args, schema_of, tool_text};

/// Who calls a mail tool.
#[derive(Clone, Copy, Debug)]
pub enum Scope {
    Step { step_id: i64, job_id: i64 },
    Task { task_id: i64 },
    Chat { chat_id: i64 },
}

const MAX_RESULTS: usize = 200;
const MAX_TEXT: usize = 20_000;
/// All attachments of one mail together, at most: with the encoding they
/// grow by a third, and many mail servers refuse more than 20 to 25 MB.
const MAX_ATTACHMENTS_BYTES: usize = 15 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Folder {
    Inbox,
    /// Legacy IDs from the original Gmail ! job-folder support.
    Job,
    Sent,
    Drafts,
    Custom(String),
}

impl Folder {
    fn key(&self) -> String {
        match self {
            Self::Inbox => "inbox".into(),
            Self::Job => "job".into(),
            Self::Sent => "sent".into(),
            Self::Drafts => "drafts".into(),
            Self::Custom(name) => format!("folder-{}", encode_folder(name)),
        }
    }

    fn parse_key(s: &str) -> Option<Self> {
        match s {
            "inbox" => Some(Self::Inbox),
            "job" => Some(Self::Job),
            "sent" => Some(Self::Sent),
            "drafts" => Some(Self::Drafts),
            key if key.starts_with("folder-") => decode_folder(&key[7..]).map(Self::Custom),
            _ => None,
        }
    }

    fn from_search(s: &str, watched: &[String]) -> Option<Self> {
        match s.trim() {
            "inbox" => Some(Self::Inbox),
            "job" => Some(Self::Job),
            "sent" => Some(Self::Sent),
            "drafts" => Some(Self::Drafts),
            name if watched.iter().any(|folder| folder == name) => Some(Self::Custom(name.to_string())),
            _ => None,
        }
    }

    /// The folder's name on the server.
    pub fn name(&self, account: &Account) -> anyhow::Result<String> {
        match self {
            Self::Inbox => Ok("INBOX".to_string()),
            Self::Job => Ok("! job".to_string()),
            Self::Sent => account
                .sent_folder
                .clone()
                .ok_or_else(|| anyhow::anyhow!("Questr found no sent folder in this mailbox.")),
            Self::Drafts => account
                .drafts_folder
                .clone()
                .ok_or_else(|| anyhow::anyhow!("Questr found no drafts folder in this mailbox.")),
            Self::Custom(name) => Ok(name.clone()),
        }
    }
}

fn encode_folder(name: &str) -> String {
    name.as_bytes().iter().map(|b| format!("{b:02x}")).collect()
}

fn decode_folder(hex: &str) -> Option<String> {
    if hex.is_empty() || !hex.len().is_multiple_of(2) {
        return None;
    }
    let bytes = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).ok())
        .collect::<Option<Vec<_>>>()?;
    String::from_utf8(bytes).ok()
}

/// "inbox/123" → (Inbox, 123)
pub fn parse_id(id: &str) -> Option<(Folder, u32)> {
    let (folder, uid) = id.trim().split_once('/')?;
    Some((Folder::parse_key(folder)?, uid.parse().ok()?))
}

pub(super) fn id_of(folder: &Folder, uid: u32) -> String {
    format!("{}/{uid}", folder.key())
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SearchArgs {
    /// inbox (default), an exact watched folder name, sent or drafts.
    #[serde(default)]
    folder: String,
    /// Only mail received on or after this: a date ("2026-12-01") or unix
    /// seconds.
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    since: Option<Value>,
    /// Part of the sender's name or address.
    #[serde(default)]
    from: Option<String>,
    /// Part of a recipient's address.
    #[serde(default)]
    to: Option<String>,
    /// Part of the subject.
    #[serde(default)]
    subject: Option<String>,
    /// A word or phrase anywhere in the mail.
    #[serde(default)]
    text: Option<String>,
    /// At most this many, newest first (default 50, at most 200).
    #[serde(default)]
    limit: Option<usize>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ReadArgs {
    /// The id from mail_search, for example "inbox/123".
    id: String,
    /// Also list the mail's links with their text (for job alerts, whose
    /// text often lacks them).
    #[serde(default)]
    links: bool,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ComposeArgs {
    /// Recipients: "name@example.com" or "Name <name@example.com>".
    to: Vec<String>,
    #[serde(default)]
    cc: Vec<String>,
    subject: String,
    /// The message from the greeting to the last sentence, in paragraphs
    /// separated by an empty line. Plain text: no Markdown, no line breaks
    /// inside a paragraph. Questr formats it.
    text: String,
    /// The closing and the signature, one line each, for example
    /// ["Mit freundlichen Grüßen", "Anna Müller", "+49 170 1234567",
    /// "anna@example.com"].
    signature: Vec<String>,
    /// The id (from mail_search) of the mail this answers: the reply goes
    /// into its conversation.
    #[serde(default)]
    reply_to: Option<String>,
    /// Absolute paths of PDF files to attach: only the files from
    /// get_application (CV, cover letter, extra documents).
    #[serde(default)]
    attachments: Vec<String>,
}

pub fn list(access: MailAccess) -> Vec<Value> {
    if access == MailAccess::Off {
        return Vec::new();
    }
    let mut tools = vec![
        json!({
            "name": "mail_search",
        "description": "Search the user's mailbox (inbox, sent, drafts, or an exact folder name the user configured in chat). Returns newest matching mails with an id that can be used with mail_read; criteria combine (all must match).",
            "inputSchema": schema_of::<SearchArgs>(),
        }),
        json!({
            "name": "mail_read",
            "description": "Read one mail: headers, the text and the names of attachments; with links: true also its links.",
            "inputSchema": schema_of::<ReadArgs>(),
        }),
    ];
    if matches!(access, MailAccess::Drafts | MailAccess::Send) {
        tools.push(json!({
            "name": "mail_draft",
            "description": "Save a mail as a draft in the user's drafts folder; the user checks and sends it in their mail program. Questr formats the text and adds the sender. Returns the draft_id and the thread_id.",
            "inputSchema": schema_of::<ComposeArgs>(),
        }));
    }
    if access == MailAccess::Send {
        tools.push(json!({
            "name": "mail_send",
            "description": "Send a mail from the user's address: at most one per step. Questr formats the text, adds the sender and keeps a copy in the sent folder. Returns the message_id and the thread_id.",
            "inputSchema": schema_of::<ComposeArgs>(),
        }));
    }
    tools
}

pub async fn call(
    app: &AppState,
    access: MailAccess,
    scope: Scope,
    name: &str,
    args: Value,
) -> anyhow::Result<Value> {
    let offered = list(access)
        .iter()
        .any(|t| t.get("name").and_then(Value::as_str) == Some(name));
    if !offered {
        return Ok(tool_text(format!("Unknown tool: {name}"), true));
    }
    let Some(account) = account::load(&app.db).await? else {
        return Ok(tool_text("No mailbox is connected. Stop using mail tools.", true));
    };
    let result = match name {
        "mail_search" => search(app, scope, &account, args).await,
        "mail_read" => read(app, &account, args).await,
        "mail_draft" => compose(app, &account, scope, args, false).await,
        "mail_send" => compose(app, &account, scope, args, true).await,
        _ => return Ok(tool_text(format!("Unknown tool: {name}"), true)),
    };
    // Trouble with the mail server is for the agent to report, not a crash.
    Ok(result.unwrap_or_else(|e| tool_text(format!("Mail error: {e:#}"), true)))
}

/// Unix seconds or "YYYY-MM-DD".
fn parse_since(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => n.as_i64().map(|n| if n > 100_000_000_000 { n / 1000 } else { n }),
        Value::String(s) => {
            let s = s.trim();
            if let Ok(n) = s.parse::<i64>() {
                return Some(n);
            }
            let mut parts = s.splitn(3, '-').map(|p| p.parse::<i64>().ok());
            let (y, m, d) = (parts.next()??, parts.next()??, parts.next()??);
            Some(crate::db::days_from_civil(y, m, d) * 86_400)
        }
        _ => None,
    }
}

async fn search(app: &AppState, scope: Scope, account: &Account, args: Value) -> anyhow::Result<Value> {
    let a: SearchArgs = match parse_args(args) {
        Ok(a) => a,
        Err(e) => return Ok(e),
    };
    let since = match &a.since {
        Some(v) => match parse_since(v) {
            Some(s) => Some(s),
            None => {
                return Ok(tool_text(
                    "since must be a date like 2026-12-01 or unix seconds.",
                    true,
                ));
            }
        },
        None => None,
    };
    let mut criteria = Vec::new();
    if let Some(s) = since {
        // IMAP searches by day; the exact time is checked below.
        criteria.push(format!("SINCE {}", client::imap_date(s)));
    }
    for (key, value) in [
        ("FROM", &a.from),
        ("TO", &a.to),
        ("SUBJECT", &a.subject),
        ("TEXT", &a.text),
    ] {
        if let Some(v) = value.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
            criteria.push(format!("{key} {}", client::quote(v)));
        }
    }
    if criteria.is_empty() {
        criteria.push("ALL".to_string());
    }
    let limit = a.limit.unwrap_or(50).clamp(1, MAX_RESULTS);
    let watched = super::watched_folders(&app.db).await?;
    let Some(folder) = Folder::from_search(&a.folder, &watched) else {
        return Ok(tool_text(
            format!(
                "Folder {:?} is not available. Use inbox, sent, drafts, or first add the exact folder name with the chat mail-folder setting.",
                a.folder
            ),
            true,
        ));
    };
    if folder == Folder::Job && !account.supports_gmail_labels() {
        return Ok(tool_text(
            "The job folder is Gmail's ! job label and is available only for Gmail mailboxes.",
            true,
        ));
    }
    let folder_name = folder.name(account)?;
    let mut imap = client::imap(account).await?;
    let found = imap.search(&folder_name, &criteria.join(" "), limit).await;
    imap.logout().await;
    let found: Vec<Header> = found?
        .into_iter()
        .filter(|h| since.is_none_or(|s| h.received_at >= s))
        .collect();
    if let Scope::Task { task_id } = scope {
        match &folder {
            Folder::Job => mark_folder_scanned(&app.db, task_id, "! job").await?,
            Folder::Custom(name) => mark_folder_scanned(&app.db, task_id, name).await?,
            _ => {}
        }
    }
    let mails: Vec<Value> = found
        .iter()
        .map(|h| {
            json!({
                "id": id_of(&folder, h.uid),
                "date": h.received_at,
                "from": h.from,
                "to": h.to,
                "subject": h.subject,
                "message_id": h.message_id,
                "thread_id": h.thread_id,
            })
        })
        .collect();
    let mut text = serde_json::to_string_pretty(&json!({ "mails": mails }))?;
    if found.len() == limit {
        text.push_str("\n(There may be more: narrow the search or raise the limit.)");
    }
    Ok(tool_text(text, false))
}

async fn mark_folder_scanned(db: &sqlx::SqlitePool, task_id: i64, folder: &str) -> anyhow::Result<()> {
    let raw: Option<Option<String>> = sqlx::query_scalar("SELECT input FROM tasks WHERE id = ?")
        .bind(task_id)
        .fetch_optional(db)
        .await?;
    let Some(raw) = raw else { return Ok(()) };
    let mut input = raw
        .as_deref()
        .and_then(|value| serde_json::from_str::<Value>(value).ok())
        .unwrap_or_else(|| json!({}));
    let scanned = input["foldersScanned"].as_array_mut();
    if let Some(scanned) = scanned {
        if !scanned.iter().any(|name| name.as_str() == Some(folder)) {
            scanned.push(json!(folder));
        }
    } else {
        input["foldersScanned"] = json!([folder]);
    }
    sqlx::query("UPDATE tasks SET input = ? WHERE id = ?")
        .bind(input.to_string())
        .bind(task_id)
        .execute(db)
        .await?;
    Ok(())
}

async fn read(app: &AppState, account: &Account, args: Value) -> anyhow::Result<Value> {
    let a: ReadArgs = match parse_args(args) {
        Ok(a) => a,
        Err(e) => return Ok(e),
    };
    let Some((folder, uid)) = parse_id(&a.id) else {
        return Ok(tool_text(
            "Use an id from mail_search, for example inbox/123.",
            true,
        ));
    };
    if let Folder::Custom(name) = &folder
        && !super::watched_folders(&app.db).await?.iter().any(|f| f == name)
    {
        return Ok(tool_text(
            "That folder is no longer configured for mail access.",
            true,
        ));
    }
    let name = folder.name(account)?;
    let mut imap = client::imap(account).await?;
    let mail = imap.read(&name, uid).await;
    imap.logout().await;
    let Some(m) = mail? else {
        return Ok(tool_text(format!("There is no mail {}.", a.id), true));
    };
    let mut text = m.text.trim().to_string();
    if text.chars().count() > MAX_TEXT {
        text = text.chars().take(MAX_TEXT).collect::<String>() + "\n[... cut]";
    }
    let links: Option<Vec<Value>> = a.links.then(|| {
        m.links
            .iter()
            .map(|(text, url)| json!({ "text": text, "url": url }))
            .collect()
    });
    Ok(tool_text(
        serde_json::to_string_pretty(&json!({
            "links": links,
            "id": a.id,
            "date": m.header.received_at,
            "from": m.header.from,
            "to": m.header.to,
            "cc": m.cc,
            "subject": m.header.subject,
            "message_id": m.header.message_id,
            "thread_id": m.header.thread_id,
            "attachments": m.attachments,
            "text": text,
        }))?,
        false,
    ))
}

/// The attachments: PDF files inside the step's own folder only.
pub(super) fn attachments(
    app: &AppState,
    scope: Scope,
    paths: &[String],
) -> Result<Vec<(String, Vec<u8>)>, String> {
    if paths.is_empty() {
        return Ok(Vec::new());
    }
    let dir = match scope {
        Scope::Step { step_id, .. } => crate::apply::step_dir(&app.config.data_dir, step_id),
        Scope::Task { task_id } => app.config.data_dir.join("work").join(format!("task-{task_id}")),
        Scope::Chat { .. } => return Err("Attachments are only possible when applying or replying.".into()),
    };
    let dir = dir
        .canonicalize()
        .map_err(|_| "Call get_application first.".to_string())?;
    let files = paths
        .iter()
        .map(|p| {
            let path = PathBuf::from(p.trim());
            let real = path.canonicalize().map_err(|_| format!("{p}: no such file"))?;
            if !real.starts_with(&dir) || real.extension().and_then(|e| e.to_str()) != Some("pdf") {
                return Err(format!(
                    "{p}: only the PDF files Questr gave you (get_application or get_reply) can be attached"
                ));
            }
            let name = file_name(&real);
            let bytes = std::fs::read(&real).map_err(|e| format!("{p}: {e}"))?;
            Ok((name, bytes))
        })
        .collect::<Result<Vec<_>, String>>()?;
    let total: usize = files.iter().map(|(_, b)| b.len()).sum();
    if total > MAX_ATTACHMENTS_BYTES {
        return Err(format!(
            "The attachments are {} MB together; mail servers often refuse more than {} MB. Leave out the least important extra documents (never the CV or the cover letter).",
            total.div_ceil(1024 * 1024),
            MAX_ATTACHMENTS_BYTES / (1024 * 1024)
        ));
    }
    Ok(files)
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "attachment.pdf".into())
}

// A compact application has exactly one attachment. It must match the
// current CV, even if a retry left older files in the working directory.
async fn package_issue(
    db: &sqlx::SqlitePool,
    job_id: i64,
    text: &str,
    files: &[(String, Vec<u8>)],
) -> anyhow::Result<Option<&'static str>> {
    use crate::format::{self, ApplicationFormat};
    let posting: Option<String> = sqlx::query_scalar("SELECT description FROM jobs WHERE id=?")
        .bind(job_id)
        .fetch_one(db)
        .await?;
    let posting = posting.unwrap_or_default();
    let format = format::detect(&posting);
    if format == ApplicationFormat::Letter {
        return Ok(None);
    }
    let pdf: Option<Vec<u8>> = sqlx::query_scalar(
        "SELECT pdf FROM documents WHERE job_id=? AND kind='cv' ORDER BY version DESC LIMIT 1",
    )
    .bind(job_id)
    .fetch_optional(db)
    .await?;
    if files.len() != 1 || pdf.as_ref() != Some(&files[0].1) {
        return Ok(Some("Attach only the latest CV from get_application."));
    }
    if format == ApplicationFormat::ShortAnswer {
        let data: Option<String> = sqlx::query_scalar(
            "SELECT data FROM documents WHERE job_id=? AND kind='cover_letter' ORDER BY version DESC LIMIT 1",
        )
        .bind(job_id)
        .fetch_optional(db)
        .await?;
        let answer = data
            .as_deref()
            .and_then(|d| crate::apply::response_text(format, &posting, d));
        if !answer.is_some_and(|answer| text.contains(&answer)) {
            return Ok(Some(
                "Include the exact shortAnswer from get_application in the email body.",
            ));
        }
    }
    Ok(None)
}

async fn compose(
    app: &AppState,
    account: &Account,
    scope: Scope,
    args: Value,
    send: bool,
) -> anyhow::Result<Value> {
    let a: ComposeArgs = match parse_args(args) {
        Ok(a) => a,
        Err(e) => return Ok(e),
    };
    if a.text.trim().is_empty() || a.subject.trim().is_empty() {
        return Ok(tool_text("subject and text are needed.", true));
    }
    let sent_query = match scope {
        Scope::Step { step_id, .. } => Some((
            "SELECT EXISTS (SELECT 1 FROM mail_log WHERE step_id = ? AND kind = 'sent')",
            step_id,
        )),
        Scope::Task { task_id } => Some((
            "SELECT EXISTS (SELECT 1 FROM mail_log WHERE task_id = ? AND kind = 'sent')",
            task_id,
        )),
        Scope::Chat { .. } => None,
    };
    if send && let Some((sql, id)) = sent_query {
        let sent: bool = sqlx::query_scalar(sql).bind(id).fetch_one(&app.db).await?;
        if sent {
            return Ok(tool_text(
                "This already sent a mail. Never send a second one: check the sent folder with mail_search instead.",
                true,
            ));
        }
    }
    let files = match attachments(app, scope, &a.attachments) {
        Ok(f) => f,
        Err(e) => return Ok(tool_text(e, true)),
    };
    if let Scope::Step { job_id, .. } = scope
        && let Some(message) = package_issue(&app.db, job_id, &a.text, &files).await?
    {
        return Ok(tool_text(message, true));
    }
    let from_name = crate::profile::load(&app.db).await?.name;

    let mut imap: Option<Imap> = None;
    let reply_to = match a.reply_to.as_deref().map(str::trim).filter(|r| !r.is_empty()) {
        Some(id) => {
            let Some((folder, uid)) = parse_id(id) else {
                return Ok(tool_text(
                    "reply_to must be an id from mail_search, for example inbox/123.",
                    true,
                ));
            };
            if let Folder::Custom(name) = &folder
                && !super::watched_folders(&app.db).await?.iter().any(|f| f == name)
            {
                return Ok(tool_text(
                    "That folder is no longer configured for mail access.",
                    true,
                ));
            }
            let name = folder.name(account)?;
            let session = imap.insert(client::imap(account).await?);
            match session.header(&name, uid).await? {
                Some(h) => Some(h),
                None => return Ok(tool_text(format!("There is no mail {id}."), true)),
            }
        }
        None => None,
    };
    let built = client::build(
        account,
        &Draft {
            from_name: &from_name,
            to: &a.to,
            cc: &a.cc,
            subject: &a.subject,
            text: &a.text,
            signature: &a.signature,
            reply_to: reply_to.as_ref(),
            attachments: files,
        },
    );
    let built = match built {
        Ok(b) => b,
        Err(e) => {
            if let Some(i) = imap {
                i.logout().await;
            }
            return Ok(tool_text(format!("{e:#}"), true));
        }
    };

    let mut note = String::new();
    if send {
        if let Some(i) = imap.take() {
            i.logout().await;
        }
        note = send_built(app, account, scope, &built, &a.to, &a.subject).await?;
    } else {
        let folder = Folder::Drafts.name(account)?;
        let session = match imap.as_mut() {
            Some(s) => s,
            None => imap.insert(client::imap(account).await?),
        };
        let r = session.append(&folder, "(\\Draft \\Seen)", &built.raw).await;
        if let Some(i) = imap.take() {
            i.logout().await;
        }
        r?;
        log(
            app,
            scope,
            "draft",
            &built.message_id,
            &built.thread_id,
            &a.to,
            &a.subject,
        )
        .await?;
    }
    let what = if send {
        format!("Sent to {}.{note}", a.to.join(", "))
    } else {
        format!(
            "Saved as a draft in the user's drafts folder, to {}.",
            a.to.join(", ")
        )
    };
    Ok(tool_text(
        format!(
            "{what}\n{}: {}\nthread_id: {}",
            if send { "message_id" } else { "draft_id" },
            built.message_id,
            built.thread_id
        ),
        false,
    ))
}

/// Sends a built mail, logs it and files a copy in the sent folder when
/// the server does not. Returns a note for the caller when that copy
/// failed (the mail was sent all the same).
pub(super) async fn send_built(
    app: &AppState,
    account: &Account,
    scope: Scope,
    built: &client::Built,
    to: &[String],
    subject: &str,
) -> anyhow::Result<String> {
    client::send(account, built).await?;
    log(
        app,
        scope,
        "sent",
        &built.message_id,
        &built.thread_id,
        to,
        subject,
    )
    .await?;
    if !account.server_saves_sent() {
        let copy = async {
            let folder = Folder::Sent.name(account)?;
            let mut session = client::imap(account).await?;
            let r = session.append(&folder, "(\\Seen)", &built.raw).await;
            session.logout().await;
            r
        };
        if let Err(e) = copy.await {
            tracing::warn!("mail: no copy in the sent folder: {e:#}");
            return Ok(" (No copy in the sent folder: the server refused it. The mail was sent.)".into());
        }
    }
    Ok(String::new())
}

async fn log(
    app: &AppState,
    scope: Scope,
    kind: &str,
    message_id: &str,
    thread_id: &str,
    to: &[String],
    subject: &str,
) -> anyhow::Result<()> {
    let (step, task, chat) = match scope {
        Scope::Step { step_id, .. } => (Some(step_id), None, None),
        Scope::Task { task_id } => (None, Some(task_id), None),
        Scope::Chat { chat_id } => (None, None, Some(chat_id)),
    };
    sqlx::query(
        "INSERT INTO mail_log (kind, step_id, task_id, chat_id, message_id, thread_id, recipients, subject, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(kind)
    .bind(step)
    .bind(task)
    .bind(chat)
    .bind(message_id)
    .bind(thread_id)
    .bind(to.join(", "))
    .bind(subject.trim())
    .bind(now())
    .execute(&app.db)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn compact_mail_requires_the_current_cv_and_inline_answer() {
        let db = crate::db::open_in_memory().await.unwrap();
        sqlx::query("INSERT INTO jobs(id,url,description,created_at,updated_at) VALUES (1,'https://example.org','Send 3 to 5 sentences about your project.',0,0)")
            .execute(&db).await.unwrap();
        let answer = "First. Second. Third.";
        sqlx::query(
            "INSERT INTO documents(job_id,kind,version,data,pdf,pages,created_at) VALUES
            (1,'cv',1,'{}',x'01',1,0), (1,'cv',2,'{}',x'02',1,0), (1,'cover_letter',1,?,x'03',1,0)",
        )
        .bind(json!({"answer":answer}).to_string())
        .execute(&db)
        .await
        .unwrap();
        let cv = ("cv.pdf".to_string(), vec![2]);
        let files = std::slice::from_ref(&cv);
        assert!(package_issue(&db, 1, answer, files).await.unwrap().is_none());
        assert!(package_issue(&db, 1, "See CV", files).await.unwrap().is_some());
        for invalid in [
            vec![],
            vec![("old.pdf".into(), vec![1])],
            vec![cv.clone(), ("extra.pdf".into(), vec![3])],
        ] {
            assert!(package_issue(&db, 1, answer, &invalid).await.unwrap().is_some());
        }
        sqlx::query("UPDATE jobs SET description = 'CV only'")
            .execute(&db)
            .await
            .unwrap();
        assert!(package_issue(&db, 1, "See CV", files).await.unwrap().is_none());
    }

    #[test]
    fn ids_and_dates() {
        assert_eq!(parse_id("inbox/42"), Some((Folder::Inbox, 42)));
        assert_eq!(parse_id("sent/7"), Some((Folder::Sent, 7)));
        assert_eq!(parse_id("trash/7"), None);
        assert_eq!(parse_id("inbox/x"), None);
        assert_eq!(parse_since(&json!("2026-12-09")), Some(1_796_774_400));
        assert_eq!(parse_since(&json!(1_796_817_535)), Some(1_796_817_535));
        assert_eq!(parse_since(&json!("1796817535")), Some(1_796_817_535));
        assert_eq!(parse_since(&json!("soon")), None);
    }

    #[test]
    fn tools_follow_access() {
        let names = |a| {
            list(a)
                .iter()
                .map(|t| t["name"].as_str().unwrap().to_string())
                .collect::<Vec<_>>()
        };
        assert!(names(MailAccess::Off).is_empty());
        assert_eq!(names(MailAccess::Read), vec!["mail_search", "mail_read"]);
        assert_eq!(
            names(MailAccess::Drafts),
            vec!["mail_search", "mail_read", "mail_draft"]
        );
        assert_eq!(
            names(MailAccess::Send),
            vec!["mail_search", "mail_read", "mail_draft", "mail_send"]
        );
    }
}
