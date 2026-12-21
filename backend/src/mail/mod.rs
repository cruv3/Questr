//! Email through the user's own mailbox: Questr reads it over IMAP and
//! sends over SMTP (see [`client`]). The login is stored encrypted
//! ([`account`]); the agent only gets Questr's mail tools ([`tools`]).
//!
//! - Each turn gets only the mail tools it may use ([`MailAccess`]).
//!   Sending is on only for an apply step the user approved; nothing ever
//!   deletes mail.
//! - The **inbox check** (a `mail` task, skill `check-mail`) reads the mail
//!   since the last check, saves what belongs to the job search in `emails`
//!   with the job it is about, and may write a reply draft. A rejection, an
//!   interview or an offer is shown on the job; mail that waits for the
//!   user is on the Needs you page. When the "Job alerts by email" source
//!   is on, the same check also reports the jobs in job alert mails (see
//!   `crate::sources::alerts`).
//! - An apply step whose posting takes applications only by email sends one
//!   (or leaves a draft in fill-only mode), see `crate::apply`.

pub mod account;
pub mod client;
pub mod discover;
pub mod reply;
pub mod tools;

use axum::Json;
use axum::extract::{Path, State};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::SqlitePool;
use std::collections::BTreeMap;
use ts_rs::TS;

use crate::AppState;
use crate::db::now;
use crate::error::{ApiError, ApiResult};
use crate::events::Event;
use crate::mcp::{empty_schema, parse_args, schema_of, tool_text};
use crate::settings::{self, ApprovalMode};
use crate::sources::alerts;
use crate::sources::tasks::{self, TaskKind, TaskRow, TaskView};

/// The first inbox check looks back this far.
const FIRST_LOOK_BACK: i64 = 30 * 24 * 3600;
/// Mails one check may save.
const MAX_SAVED: usize = 60;
const STATE_KEY: &str = "mail_state";

/// What a turn may do with mail.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MailAccess {
    Off,
    /// Search, read and label.
    Read,
    /// Also write drafts.
    Drafts,
    /// Also send.
    Send,
}

/// Mail is on: a mailbox is connected and the user did not turn it off.
pub async fn is_on(db: &SqlitePool) -> anyhow::Result<bool> {
    Ok(settings::load(db).await?.mail.enabled && account::view(db).await?.is_some())
}

/// Mail access of an agent task: the inbox check reads, and writes reply
/// drafts when drafts are automatic.
pub async fn access_for_task(db: &SqlitePool, kind: TaskKind) -> anyhow::Result<MailAccess> {
    let s = settings::load(db).await?;
    let on = is_on(db).await?;
    Ok(match kind {
        TaskKind::Mail if on => match s.approvals.mail_drafts {
            ApprovalMode::Automatic => MailAccess::Drafts,
            _ => MailAccess::Read,
        },
        // A reply task only suggests: Questr sends it when the user says so.
        TaskKind::Reply if on => MailAccess::Read,
        _ => MailAccess::Off,
    })
}

/// Mail access of an apply step: an approved application may be sent by
/// email; in fill-only mode it becomes a draft.
pub async fn access_for_apply(db: &SqlitePool, step_id: i64) -> anyhow::Result<MailAccess> {
    let s = settings::load(db).await?;
    if !is_on(db).await? {
        return Ok(MailAccess::Off);
    }
    Ok(match crate::apply::mode_of_step(db, step_id).await? {
        crate::apply::ApplyMode::Submit => MailAccess::Send,
        crate::apply::ApplyMode::FillOnly if s.approvals.mail_drafts == ApprovalMode::Never => {
            MailAccess::Read
        }
        crate::apply::ApplyMode::FillOnly => MailAccess::Drafts,
    })
}

/// Mail access of the Assistant: reading, and drafts unless they are off.
pub async fn access_for_chat(db: &SqlitePool) -> anyhow::Result<MailAccess> {
    let s = settings::load(db).await?;
    Ok(match (is_on(db).await?, s.approvals.mail_drafts) {
        (false, _) => MailAccess::Off,
        (true, ApprovalMode::Never) => MailAccess::Read,
        (true, _) => MailAccess::Drafts,
    })
}

// ---------------------------------------------------------------- state

#[derive(Serialize, Deserialize, Default, Clone, Debug)]
#[serde(default, rename_all = "camelCase")]
struct MailState {
    /// Mail up to here was checked (unix seconds).
    checked_through: Option<i64>,
    /// Mail folders the user asked Questr to monitor, by exact IMAP name.
    watched_folders: Vec<String>,
    /// Each monitored folder has its own cursor, including its initial backfill.
    folder_scanned_through: BTreeMap<String, i64>,
    /// Other addresses whose mail is seen arriving in this mailbox (for
    /// example the profile's address, forwarded here), lowercase.
    arrives: Vec<String>,
}

/// Which address mail from Questr comes from, and whether that is the
/// email in the profile.
#[derive(Serialize, TS, Clone, Debug)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Sender {
    /// The email in the user's profile.
    pub profile_email: String,
    /// The mailbox's address; none while no mailbox is connected.
    pub from_address: Option<String>,
    /// Mail to the profile's email was seen in the mailbox (it is
    /// forwarded there), so Questr reads its replies too.
    pub profile_email_arrives: bool,
    /// Mail goes out from another address, and mail to the profile's
    /// email does not reach the mailbox: replies may be missed.
    pub mismatch: bool,
}

pub async fn sender(db: &SqlitePool) -> anyhow::Result<Sender> {
    let profile_email = crate::profile::load(db).await?.email.trim().to_string();
    let arrives = load_state(db).await?.arrives;
    Ok(Sender::new(
        profile_email,
        account::view(db).await?.map(|a| a.address),
        &arrives,
    ))
}

impl Sender {
    fn new(profile_email: String, from_address: Option<String>, arrives: &[String]) -> Self {
        let profile_email_arrives = arrives.iter().any(|a| a.eq_ignore_ascii_case(&profile_email));
        let differs = match &from_address {
            Some(from) => !profile_email.is_empty() && !from.eq_ignore_ascii_case(&profile_email),
            None => false,
        };
        Self {
            mismatch: differs && !profile_email_arrives,
            profile_email,
            from_address,
            profile_email_arrives,
        }
    }

    /// Mail goes out from another address than the profile's email, and
    /// mail to that email does not reach the mailbox.
    pub fn mismatch(&self) -> bool {
        self.mismatch
    }

    /// What an apply step should do about the sender address.
    pub fn advice(&self) -> String {
        match &self.from_address {
            Some(from) if self.profile_email_arrives && !from.eq_ignore_ascii_case(&self.profile_email) => {
                format!(
                    "The mail comes from {from}. Mail to the profile email {} reaches the same mailbox, so keep {} as the email in the signature.",
                    self.profile_email, self.profile_email
                )
            }
            Some(from) if self.mismatch() => format!(
                "The mail comes from {from}, not from the profile email {}: give {from} as the email in the signature, so replies reach the mailbox Questr reads.",
                self.profile_email
            ),
            Some(from) => format!("The mail comes from {from}."),
            None => String::new(),
        }
    }
}

/// Looks in the inbox for mail to the profile's email, when that is not
/// the mailbox's own address: if there is some, the address is forwarded
/// here and Questr reads its replies too.
pub async fn learn_arrivals(db: &SqlitePool) -> anyhow::Result<()> {
    let Some(account) = account::load(db).await? else {
        return Ok(());
    };
    let profile_email = crate::profile::load(db).await?.email.trim().to_lowercase();
    if !profile_email.contains('@') || profile_email.eq_ignore_ascii_case(&account.address) {
        return Ok(());
    }
    let mut state = load_state(db).await?;
    if state.arrives.contains(&profile_email) {
        return Ok(());
    }
    let mut imap = client::imap(&account).await?;
    let quoted = client::quote(&profile_email);
    let criteria = format!("OR TO {quoted} CC {quoted}");
    let found = async {
        let mut found = imap.search("INBOX", &criteria, 1).await?;
        for folder in load_state(db).await?.watched_folders {
            if found.is_empty() {
                found = imap.search(&folder, &criteria, 1).await?;
            }
        }
        anyhow::Ok(found)
    }
    .await;
    imap.logout().await;
    if !found?.is_empty() {
        state.arrives.push(profile_email);
        store_state(db, &state).await?;
    }
    Ok(())
}

async fn load_state(db: &SqlitePool) -> anyhow::Result<MailState> {
    let value: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
        .bind(STATE_KEY)
        .fetch_optional(db)
        .await?;
    Ok(value
        .and_then(|v| serde_json::from_str(&v).ok())
        .unwrap_or_default())
}

async fn store_state(db: &SqlitePool, state: &MailState) -> anyhow::Result<()> {
    sqlx::query(
        "INSERT INTO settings (key, value) VALUES (?, ?) ON CONFLICT (key) DO UPDATE SET value = excluded.value",
    )
    .bind(STATE_KEY)
    .bind(serde_json::to_string(state)?)
    .execute(db)
    .await?;
    Ok(())
}

/// Adds or removes an exact IMAP folder name from the scheduled mail check.
pub async fn watch_folder(db: &SqlitePool, folder: &str, watch: bool) -> anyhow::Result<bool> {
    let folder = folder.trim();
    if folder.is_empty() || folder.len() > 200 || folder.chars().any(char::is_control) {
        anyhow::bail!("Folder names must be 1–200 characters and contain no control characters.");
    }
    if ["inbox", "sent", "drafts", "job"]
        .iter()
        .any(|reserved| reserved.eq_ignore_ascii_case(folder))
    {
        anyhow::bail!("That name is reserved. Use the exact mailbox folder name instead.");
    }
    let mut state = load_state(db).await?;
    let exists = state.watched_folders.iter().any(|name| name == folder);
    if watch && !exists {
        if state.watched_folders.len() >= 20 {
            anyhow::bail!("At most 20 mailbox folders can be watched.");
        }
        if let Some(account) = account::load(db).await? {
            let mut imap = client::imap(&account).await?;
            let checked = imap.search(folder, "ALL", 1).await;
            imap.logout().await;
            checked.map_err(|e| anyhow::anyhow!("Cannot open mailbox folder {folder:?}: {e:#}"))?;
        }
        state.watched_folders.push(folder.to_string());
    } else if !watch && exists {
        state.watched_folders.retain(|name| name != folder);
        state.folder_scanned_through.remove(folder);
    } else {
        return Ok(false);
    }
    store_state(db, &state).await?;
    Ok(true)
}

pub async fn watched_folders(db: &SqlitePool) -> anyhow::Result<Vec<String>> {
    Ok(load_state(db).await?.watched_folders)
}

async fn latest_task(db: &SqlitePool) -> anyhow::Result<Option<TaskRow>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{} WHERE kind = 'mail' ORDER BY id DESC LIMIT 1",
        tasks::TASK_SELECT
    )))
    .fetch_optional(db)
    .await?)
}

fn is_active(task: &Option<TaskRow>) -> bool {
    task.as_ref()
        .is_some_and(|t| t.status == "queued" || t.status == "running")
}

/// Queues an inbox check. The window is from the last good check (or a
/// month back) to now.
/// `manual`: the user asked for it, so it runs even while Questr is paused.
async fn queue(db: &SqlitePool, manual: bool) -> anyhow::Result<i64> {
    let state = load_state(db).await?;
    let until = now();
    let since = state.checked_through.unwrap_or(until - FIRST_LOOK_BACK);
    let mut input = json!({
        "since": since,
        "until": until,
        "first": state.checked_through.is_none(),
        "manual": manual,
    });
    if !state.watched_folders.is_empty() {
        let folders: Vec<Value> = state
            .watched_folders
            .iter()
            .map(|folder| {
                json!({
                    "name": folder,
                    "since": state.folder_scanned_through.get(folder).copied().unwrap_or(until - FIRST_LOOK_BACK),
                    "first": !state.folder_scanned_through.contains_key(folder),
                })
            })
            .collect();
        input["watchedFolders"] = json!(folders);
    }
    if let Some(alerts) = alerts::start_scan(db).await? {
        input["alerts"] = alerts;
    }
    let id = tasks::create(db, TaskKind::Mail, None, Some(input.clone())).await?;
    alerts::link_task(db, &input, id).await?;
    Ok(id)
}

/// Queues an inbox check now, unless mail is off or a check is running.
pub async fn queue_now(db: &SqlitePool) -> anyhow::Result<bool> {
    if !is_on(db).await? || is_active(&latest_task(db).await?) {
        return Ok(false);
    }
    queue(db, true).await?;
    Ok(true)
}

/// Queues an inbox check when mail is on and the interval has passed
/// since the last one (good or not).
pub async fn queue_if_due(db: &SqlitePool) -> anyhow::Result<bool> {
    let s = settings::load(db).await?;
    if !is_on(db).await? || s.mail.interval_minutes == 0 {
        return Ok(false);
    }
    let latest = latest_task(db).await?;
    if is_active(&latest) {
        return Ok(false);
    }
    let last = latest.map(|t| t.created_at).unwrap_or(0);
    if now() - last < i64::from(s.mail.interval_minutes) * 60 {
        return Ok(false);
    }
    queue(db, false).await?;
    Ok(true)
}

// ---------------------------------------------------------------- mail bodies

/// Paragraphs of a text, each on one line.
fn paragraphs(text: &str) -> Vec<String> {
    text.replace("\r\n", "\n")
        .split("\n\n")
        .map(|p| p.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|p| !p.is_empty())
        .collect()
}

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// A mail's plain text and simple HTML, so every mail from Questr looks the
/// same and reads well in every mail program.
pub fn body(text: &str, signature: &[String]) -> (String, String) {
    let paras = paragraphs(text);
    let sig: Vec<String> = signature
        .iter()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect();

    let mut plain = paras.join("\n\n");
    if !sig.is_empty() {
        plain.push_str("\n\n");
        plain.push_str(&sig.join("\n"));
    }

    let mut html = String::from(
        "<div style=\"font-family:Arial,Helvetica,sans-serif;font-size:14px;line-height:1.5;color:#202124\">",
    );
    for p in &paras {
        html.push_str(&format!("<p style=\"margin:0 0 12px\">{}</p>", escape_html(p)));
    }
    if !sig.is_empty() {
        let lines: Vec<String> = sig.iter().map(|l| escape_html(l)).collect();
        html.push_str(&format!(
            "<p style=\"margin:20px 0 0\">{}</p>",
            lines.join("<br>")
        ));
    }
    html.push_str("</div>");
    (plain, html)
}

// ---------------------------------------------------------------- the task

pub async fn prompt(db: &SqlitePool, row: &TaskRow) -> anyhow::Result<String> {
    let input = row.input();
    let since = input["since"].as_i64().unwrap_or_else(|| now() - FIRST_LOOK_BACK);
    let first = input["first"].as_bool().unwrap_or(false);
    let (y, m, d) = crate::db::today();
    let mut text = format!(
        "Check the user's mailbox for mail about their job search received since {} (mail_search with since: {since}). Save what belongs to it with save_emails, also when there is nothing (an empty list).",
        date_of(since)
    );
    if let Some(folders) = input["watchedFolders"].as_array() {
        for folder in folders {
            if let (Some(name), Some(since)) = (folder["name"].as_str(), folder["since"].as_i64()) {
                text.push_str(&format!(
                    " Search the watched mailbox folder {name:?} with since: {since}.",
                ));
                if folder["first"].as_bool().unwrap_or(false) {
                    text.push_str(" Its first check looks back 30 days.");
                }
            }
        }
    }
    if first {
        text.push_str(
            "\n\nThis is the first check: it looks back 30 days, so there may be more mail than usual.",
        );
    }
    if let Some(alerts) = alerts::prompt(db, &input).await? {
        text.push_str("\n\n");
        text.push_str(&alerts);
    }
    text.push_str(&format!("\n\nToday is {y}-{m:02}-{d:02}."));
    Ok(text)
}

/// "2026-12-09" for unix seconds.
fn date_of(secs: i64) -> String {
    let (y, m, d) = crate::db::civil_from_days(secs.div_euclid(86_400));
    format!("{y}-{m:02}-{d:02}")
}

#[derive(Serialize, Deserialize, TS, JsonSchema, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum EmailKind {
    /// "We received your application."
    Confirmation,
    Rejection,
    /// An invitation to an interview, a call or a test.
    Interview,
    /// The employer asks for something: documents, dates, answers.
    Question,
    Offer,
    /// About an application, but none of the above.
    Other,
}

impl EmailKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Confirmation => "confirmation",
            Self::Rejection => "rejection",
            Self::Interview => "interview",
            Self::Question => "question",
            Self::Offer => "offer",
            Self::Other => "other",
        }
    }

    fn parse(s: &str) -> Self {
        match s {
            "confirmation" => Self::Confirmation,
            "rejection" => Self::Rejection,
            "interview" => Self::Interview,
            "question" => Self::Question,
            "offer" => Self::Offer,
            _ => Self::Other,
        }
    }

    /// The job's `response` this mail sets.
    fn response(self) -> Option<&'static str> {
        match self {
            Self::Rejection => Some("rejected"),
            Self::Interview => Some("interview"),
            Self::Offer => Some("offer"),
            _ => None,
        }
    }

    /// Mail the user should act on, even without a question in it.
    fn needs_user(self) -> bool {
        matches!(self, Self::Interview | Self::Question | Self::Offer)
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct FoundEmail {
    /// The id from mail_search, for example "inbox/123".
    id: String,
    /// The job from get_applications it is about; leave it out when you
    /// cannot tell.
    #[serde(default)]
    job_id: Option<i64>,
    kind: EmailKind,
    /// What the mail says and what it wants from the user, in one or two
    /// short sentences in English. Dates, times and places in full.
    summary: String,
    /// The sender waits for an answer from the user.
    needs_reply: bool,
    /// The draft_id of the reply draft you wrote, if any.
    #[serde(default)]
    draft_id: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SaveEmailsArgs {
    /// Mail about the job search. An empty list when there was none.
    emails: Vec<FoundEmail>,
    /// Ids of open emails (from get_applications) that the user has
    /// answered in the meantime.
    #[serde(default)]
    answered: Vec<i64>,
}

pub fn tools() -> Vec<Value> {
    vec![
        json!({
            "name": "get_applications",
            "description": "Start here. The jobs the user applied to or prepared (id, title, company, posting address, when applied, the thread_id of an application sent by email, the employer's answer so far), and the emails that still wait for the user.",
            "inputSchema": empty_schema(),
        }),
        json!({
            "name": "get_profile",
            "description": "The user's profile, for reply drafts: name, contact data, preferences and writing style.",
            "inputSchema": empty_schema(),
        }),
        json!({
            "name": "save_emails",
            "description": "Save the mail about the job search, each with its job. Mail that is already saved is skipped. Call it once at the end (or in parts), also with an empty list.",
            "inputSchema": schema_of::<SaveEmailsArgs>(),
        }),
        alerts::tool(),
    ]
}

pub async fn call(app: &AppState, task_id: i64, name: &str, args: Value) -> anyhow::Result<Value> {
    match name {
        "get_applications" => get_applications(&app.db).await,
        "get_profile" => {
            let p = crate::profile::load(&app.db).await?;
            Ok(tool_text(
                serde_json::to_string_pretty(&json!({
                    "name": p.name,
                    "email": p.email,
                    "phone": p.phone,
                    "address": p.address,
                    "preferences": p.preferences,
                    "writingStyle": p.writing_style,
                }))?,
                false,
            ))
        }
        "save_emails" => save_emails(app, task_id, args).await,
        "report_alert_jobs" => alerts::report(app, task_id, args).await,
        _ => Ok(tool_text(format!("Unknown tool: {name}"), true)),
    }
}

async fn get_applications(db: &SqlitePool) -> anyhow::Result<Value> {
    #[allow(clippy::type_complexity)]
    let jobs: Vec<(i64, Option<String>, Option<String>, String, Option<String>, String, Option<i64>, Option<String>, Option<String>)> =
        sqlx::query_as(
            "SELECT j.id, j.title, j.company, j.url, j.location, j.status, j.applied_at, j.response,
                    (SELECT email_thread_id FROM applications a WHERE a.job_id = j.id AND email_thread_id IS NOT NULL
                     ORDER BY a.id DESC LIMIT 1)
             FROM jobs j
             WHERE j.status = 'applied'
                OR EXISTS (SELECT 1 FROM applications a WHERE a.job_id = j.id)
                OR EXISTS (SELECT 1 FROM documents d WHERE d.job_id = j.id)
             ORDER BY COALESCE(j.applied_at, j.updated_at) DESC LIMIT 300",
        )
        .fetch_all(db)
        .await?;
    let jobs: Vec<Value> = jobs
        .into_iter()
        .map(
            |(id, title, company, url, location, status, applied_at, response, thread)| {
                json!({
                    "jobId": id,
                    "title": title,
                    "company": company,
                    "url": url,
                    "location": location,
                    "applied": status == "applied",
                    "appliedOn": applied_at.filter(|_| status == "applied").map(date_of),
                    "thread_id": thread,
                    "response": response,
                })
            },
        )
        .collect();
    let open: Vec<(i64, String, String, String)> = sqlx::query_as(
        "SELECT id, thread_id, sender, subject FROM emails WHERE status = 'open' ORDER BY received_at",
    )
    .fetch_all(db)
    .await?;
    let open: Vec<Value> = open
        .into_iter()
        .map(|(id, thread, from, subject)| json!({ "id": id, "thread_id": thread, "from": from, "subject": subject }))
        .collect();
    Ok(tool_text(
        serde_json::to_string_pretty(&json!({ "jobs": jobs, "openEmails": open }))?,
        false,
    ))
}

async fn save_emails(app: &AppState, task_id: i64, args: Value) -> anyhow::Result<Value> {
    let a: SaveEmailsArgs = match parse_args(args) {
        Ok(a) => a,
        Err(e) => return Ok(e),
    };
    if a.emails.len() > MAX_SAVED {
        return Ok(tool_text(
            format!("At most {MAX_SAVED} emails per check; save only mail about the job search."),
            true,
        ));
    }
    let mut problems = Vec::new();
    let (mut saved, mut known, mut waiting) = (0, 0, 0);
    let mut changed_jobs = Vec::new();
    let account = match account::load(&app.db).await? {
        Some(a) => a,
        None => return Ok(tool_text("No mailbox is connected. Stop.", true)),
    };
    let mut imap = None;
    for e in &a.emails {
        let Some((folder, uid)) = tools::parse_id(&e.id) else {
            problems.push(format!("{}: use the id from mail_search", e.id));
            continue;
        };
        if let tools::Folder::Custom(name) = &folder
            && !watched_folders(&app.db).await?.iter().any(|f| f == name)
        {
            problems.push(format!(
                "{}: that folder is no longer configured for mail access",
                e.id
            ));
            continue;
        }
        if e.summary.trim().is_empty() {
            problems.push(format!("{}: the summary is missing", e.id));
            continue;
        }
        let job_id = match e.job_id {
            Some(id) => {
                let exists: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM jobs WHERE id = ?)")
                    .bind(id)
                    .fetch_one(&app.db)
                    .await?;
                if !exists {
                    problems.push(format!("{}: there is no job {id}", e.id));
                    continue;
                }
                Some(id)
            }
            None => None,
        };
        // The headers come from the server, not from the agent.
        let session = match imap.as_mut() {
            Some(s) => s,
            None => match client::imap(&account).await {
                Ok(s) => imap.insert(s),
                Err(err) => return Ok(tool_text(format!("Mail error: {err:#}. Try again once."), true)),
            },
        };
        let header = match session.header(&folder.name(&account)?, uid).await {
            Ok(Some(h)) => h,
            Ok(None) => {
                problems.push(format!("{}: there is no such mail", e.id));
                continue;
            }
            Err(err) => {
                problems.push(format!("{}: {err:#}", e.id));
                continue;
            }
        };
        let message_id = header
            .message_id
            .clone()
            .unwrap_or_else(|| format!("{}/{}", account.address, e.id));
        let thread_id = header.thread_id.clone().unwrap_or_else(|| message_id.clone());
        let received_at = if header.received_at > 0 {
            header.received_at
        } else {
            now()
        };
        let open = e.needs_reply || e.kind.needs_user();
        let inserted = sqlx::query(
            "INSERT INTO emails (message_id, thread_id, job_id, task_id, sender, subject, received_at, kind,
                 summary, needs_reply, draft_id, status, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT (message_id) DO NOTHING",
        )
        .bind(&message_id)
        .bind(&thread_id)
        .bind(job_id)
        .bind(task_id)
        .bind(&header.from)
        .bind(&header.subject)
        .bind(received_at)
        .bind(e.kind.as_str())
        .bind(e.summary.trim())
        .bind(e.needs_reply)
        .bind(e.draft_id.as_deref().map(str::trim).filter(|d| !d.is_empty()))
        .bind(if open { "open" } else { "done" })
        .bind(now())
        .execute(&app.db)
        .await?
        .rows_affected()
            > 0;
        if !inserted {
            known += 1;
            continue;
        }
        saved += 1;
        if open {
            waiting += 1;
        }
        if let Some(job_id) = job_id {
            update_job(&app.db, job_id, e.kind, received_at).await?;
            changed_jobs.push(job_id);
        }
    }
    if let Some(i) = imap {
        i.logout().await;
    }
    for id in &a.answered {
        sqlx::query("UPDATE emails SET status = 'done', done_at = ? WHERE id = ? AND status = 'open'")
            .bind(now())
            .bind(id)
            .execute(&app.db)
            .await?;
    }

    // Several calls add up.
    let before = tasks::task(&app.db, task_id)
        .await?
        .and_then(|t| t.result)
        .and_then(|r| serde_json::from_str::<Value>(&r).ok())
        .unwrap_or(json!({ "saved": 0, "waiting": 0 }));
    let total = json!({
        "saved": before["saved"].as_i64().unwrap_or(0) + saved,
        "waiting": before["waiting"].as_i64().unwrap_or(0) + waiting,
    });
    sqlx::query("UPDATE tasks SET result = ? WHERE id = ?")
        .bind(total.to_string())
        .bind(task_id)
        .execute(&app.db)
        .await?;
    for id in changed_jobs {
        app.events.job_changed(id);
    }
    app.events.send(Event::MailChanged);

    let mut text = format!("Saved {saved} emails ({waiting} wait for the user); {known} were saved before.");
    if !a.answered.is_empty() {
        text.push_str(&format!(" {} marked as answered.", a.answered.len()));
    }
    let alerts_on = tasks::task(&app.db, task_id)
        .await?
        .is_some_and(|t| t.input()["alerts"]["scanId"].is_i64());
    if problems.is_empty() {
        text.push_str(if alerts_on {
            " Now report the job alerts (step 7), if you have not yet; then end with a one-line summary."
        } else {
            " End now with a one-line summary."
        });
        Ok(tool_text(text, false))
    } else {
        text.push_str(&format!(
            " Not saved, fix and send only these again:\n- {}",
            problems.join("\n- ")
        ));
        Ok(tool_text(text, true))
    }
}

/// What a mail tells about a job: the employer's answer (the newest one
/// wins), and that the user applied (they may have applied without Questr).
async fn update_job(db: &SqlitePool, job_id: i64, kind: EmailKind, received_at: i64) -> anyhow::Result<()> {
    if kind != EmailKind::Other {
        sqlx::query(
            "UPDATE jobs SET status = 'applied', applied_at = COALESCE(applied_at, ?1), updated_at = ?2
             WHERE id = ?3 AND status != 'applied'",
        )
        .bind(received_at)
        .bind(now())
        .bind(job_id)
        .execute(db)
        .await?;
    }
    if let Some(response) = kind.response() {
        sqlx::query(
            "UPDATE jobs SET response = ?1, updated_at = ?2 WHERE id = ?3
             AND NOT EXISTS (SELECT 1 FROM emails WHERE job_id = ?3 AND received_at > ?4
                             AND kind IN ('rejection', 'interview', 'offer'))",
        )
        .bind(response)
        .bind(now())
        .bind(job_id)
        .bind(received_at)
        .execute(db)
        .await?;
    }
    Ok(())
}

/// The end of a check: a good one moves the window on.
pub async fn finish(
    db: &SqlitePool,
    row: &TaskRow,
    status: &mut &'static str,
    error: &mut Option<String>,
) -> anyhow::Result<()> {
    let result = tasks::task(db, row.id).await?.and_then(|t| t.result);
    if result.is_none() && *status == "done" {
        *status = "failed";
        *error = Some("The agent ended without saving what it found.".into());
    }
    let alert_line = alerts::finish_scan(db, &row.input(), status, error.as_deref()).await?;
    let Some(result) = result else {
        return Ok(());
    };
    if *status == "done"
        && let Some(until) = row.input()["until"].as_i64()
    {
        let mut state = load_state(db).await?;
        state.checked_through = Some(until);
        if let Some(scanned) = row.input()["foldersScanned"].as_array() {
            for folder in scanned.iter().filter_map(Value::as_str) {
                if state.watched_folders.iter().any(|f| f == folder) {
                    state.folder_scanned_through.insert(folder.to_string(), until);
                }
            }
        }
        store_state(db, &state).await?;
        if let Err(e) = learn_arrivals(db).await {
            tracing::warn!("mail: cannot look for forwarded mail: {e:#}");
        }
    }
    // "3 emails, 1 needs you" instead of the JSON the tool kept.
    let v: Value = serde_json::from_str(&result).unwrap_or_default();
    let saved = v["saved"].as_i64().unwrap_or(0);
    let waiting = v["waiting"].as_i64().unwrap_or(0);
    let mut text = match (saved, waiting) {
        (0, _) => "No new mail".to_string(),
        (1, 0) => "1 email".to_string(),
        (n, 0) => format!("{n} emails"),
        (n, w) => format!(
            "{n} email{}, {w} need{} you",
            if n == 1 { "" } else { "s" },
            if w == 1 { "s" } else { "" }
        ),
    };
    if let Some(line) = alert_line {
        text = if saved == 0 {
            line
        } else {
            format!("{text}; {line}")
        };
    }
    sqlx::query("UPDATE tasks SET result = ? WHERE id = ?")
        .bind(text)
        .bind(row.id)
        .execute(db)
        .await?;
    Ok(())
}

// ---------------------------------------------------------------- views

#[derive(Serialize, TS, Clone, Debug)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct EmailView {
    pub id: i64,
    pub job_id: Option<i64>,
    pub job_title: Option<String>,
    pub company: Option<String>,
    pub sender: String,
    pub subject: String,
    pub received_at: i64,
    pub kind: EmailKind,
    pub summary: String,
    pub needs_reply: bool,
    /// A reply draft is waiting in the drafts folder.
    pub has_draft: bool,
    /// open (waits for the user) or done.
    pub status: String,
    /// The mail in the provider's web mail, when Questr knows how to link
    /// it (Gmail).
    pub web_url: Option<String>,
    /// The reply the user asked Questr for: queued, running, done or
    /// failed.
    pub reply_status: Option<String>,
    /// Why there is no suggested reply.
    pub reply_error: Option<String>,
    /// The reply Questr suggests: the user edits it, asks for changes or
    /// sends it.
    pub reply_draft: Option<reply::ReplyDraft>,
}

const EMAIL_SELECT: &str =
    "SELECT e.id, e.job_id, j.title, j.company, e.sender, e.subject, e.received_at, e.kind,
    e.summary, e.needs_reply, e.draft_id, e.status, e.message_id, t.status, t.error, e.reply_draft
    FROM emails e LEFT JOIN jobs j ON j.id = e.job_id LEFT JOIN tasks t ON t.id = e.reply_task_id";

#[allow(clippy::type_complexity)]
type EmailRow = (
    i64,
    Option<i64>,
    Option<String>,
    Option<String>,
    String,
    String,
    i64,
    String,
    String,
    bool,
    Option<String>,
    String,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
);

fn percent_encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// A link to a mail in Gmail's web app, in the right account: Gmail finds
/// it by its Message-ID.
fn gmail_url(account: &account::AccountView, message_id: &str) -> Option<String> {
    let host = account.imap.host.to_ascii_lowercase();
    if !(host.ends_with("gmail.com") || host.ends_with("googlemail.com")) || !message_id.contains('@') {
        return None;
    }
    Some(format!(
        "https://mail.google.com/mail/u/?authuser={}#search/rfc822msgid%3A{}",
        percent_encode(&account.address),
        percent_encode(&percent_encode(message_id)),
    ))
}

async fn emails_where(db: &SqlitePool, filter: &str, bind: Option<i64>) -> anyhow::Result<Vec<EmailView>> {
    let account = account::view(db).await?;
    let sql = format!("{EMAIL_SELECT} {filter}");
    let mut q = sqlx::query_as::<_, EmailRow>(sqlx::AssertSqlSafe(sql));
    if let Some(b) = bind {
        q = q.bind(b);
    }
    Ok(q.fetch_all(db)
        .await?
        .into_iter()
        .map(
            |(
                id,
                job_id,
                job_title,
                company,
                sender,
                subject,
                received_at,
                kind,
                summary,
                needs_reply,
                draft,
                status,
                message_id,
                reply_status,
                reply_error,
                reply_draft,
            )| {
                EmailView {
                    id,
                    job_id,
                    job_title,
                    company,
                    sender,
                    subject,
                    received_at,
                    kind: EmailKind::parse(&kind),
                    summary,
                    needs_reply,
                    has_draft: draft.is_some(),
                    status,
                    web_url: account.as_ref().and_then(|a| gmail_url(a, &message_id)),
                    reply_status,
                    reply_error,
                    reply_draft: reply_draft
                        .and_then(|r| serde_json::from_str::<reply::StoredDraft>(&r).ok())
                        .map(|d| d.view()),
                }
            },
        )
        .collect())
}

/// The mail of one job, newest first.
pub async fn emails_of(db: &SqlitePool, job_id: i64) -> anyhow::Result<Vec<EmailView>> {
    emails_where(db, "WHERE e.job_id = ? ORDER BY e.received_at DESC", Some(job_id)).await
}

/// Mail that waits for the user, oldest first.
pub async fn open_emails(db: &SqlitePool) -> anyhow::Result<Vec<EmailView>> {
    emails_where(db, "WHERE e.status = 'open' ORDER BY e.received_at", None).await
}

#[derive(Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct MailView {
    /// The user wants mail on (it works only with a mailbox).
    pub enabled: bool,
    pub interval_minutes: u32,
    /// The connected mailbox.
    pub account: Option<account::AccountView>,
    /// Mail up to here was checked.
    pub checked_through: Option<i64>,
    /// Mailbox folders Questr checks, configured through chat.
    pub watched_folders: Vec<String>,
    /// The latest inbox check.
    pub task: Option<TaskView>,
    /// The latest saved mails, newest first.
    pub recent: Vec<EmailView>,
    pub sender: Sender,
}

async fn view(db: &SqlitePool) -> anyhow::Result<MailView> {
    let s = settings::load(db).await?;
    let state = load_state(db).await?;
    Ok(MailView {
        enabled: s.mail.enabled,
        interval_minutes: s.mail.interval_minutes,
        account: account::view(db).await?,
        checked_through: state.checked_through,
        watched_folders: state.watched_folders,
        task: latest_task(db).await?.and_then(TaskRow::view),
        recent: emails_where(db, "ORDER BY e.received_at DESC LIMIT 8", None).await?,
        sender: sender(db).await?,
    })
}

pub async fn get(State(app): State<AppState>) -> ApiResult<Json<MailView>> {
    Ok(Json(view(&app.db).await?))
}

#[derive(Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct MailPatch {
    #[ts(optional)]
    pub enabled: Option<bool>,
    #[ts(optional)]
    pub interval_minutes: Option<u32>,
}

/// Turns mail on or off, or changes how often the inbox is checked.
pub async fn patch(State(app): State<AppState>, Json(p): Json<MailPatch>) -> ApiResult<Json<MailView>> {
    let mut s = settings::load(&app.db).await?;
    if let Some(enabled) = p.enabled {
        if enabled && account::view(&app.db).await?.is_none() {
            return Err(ApiError::bad_request("Connect a mailbox first."));
        }
        s.mail.enabled = enabled;
    }
    if let Some(minutes) = p.interval_minutes {
        if minutes != 0 && !(15..=24 * 60).contains(&minutes) {
            return Err(ApiError::bad_request(
                "Check every 15 minutes to 24 hours, or only when asked.",
            ));
        }
        s.mail.interval_minutes = minutes;
    }
    settings::save(&app.db, &s).await?;
    app.scanner.wake();
    app.events.send(Event::MailChanged);
    Ok(Json(view(&app.db).await?))
}

/// Checks the inbox now.
pub async fn check(State(app): State<AppState>) -> ApiResult<Json<MailView>> {
    if !is_on(&app.db).await? {
        return Err(ApiError::bad_request("Connect a mailbox and turn mail on first."));
    }
    if is_active(&latest_task(&app.db).await?) {
        return Err(ApiError::bad_request("A check is already running."));
    }
    queue(&app.db, true).await?;
    app.scanner.wake();
    app.events.send(Event::SourcesChanged);
    app.events.send(Event::MailChanged);
    Ok(Json(view(&app.db).await?))
}

#[derive(Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DiscoverMail {
    pub address: String,
}

/// Finds the servers of an address.
pub async fn discover(Json(d): Json<DiscoverMail>) -> ApiResult<Json<discover::Discovery>> {
    discover::discover(&d.address)
        .await
        .map(Json)
        .map_err(|e| ApiError::bad_request(e.to_string()))
}

#[derive(Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ConnectMail {
    pub address: String,
    pub imap: account::Server,
    pub smtp: account::Server,
    pub username: String,
    /// Left out: keep the stored one.
    #[ts(optional)]
    pub password: Option<String>,
    /// Only when sending needs another login than reading.
    #[ts(optional)]
    pub smtp_username: Option<String>,
    #[ts(optional)]
    pub smtp_password: Option<String>,
    #[ts(optional)]
    pub provider: Option<String>,
}

fn non_empty(s: Option<String>) -> Option<String> {
    s.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// Tests the login for reading and sending, finds the folders, and saves
/// the mailbox. Mail is on afterwards.
pub async fn connect(State(app): State<AppState>, Json(c): Json<ConnectMail>) -> ApiResult<Json<MailView>> {
    let address = c.address.trim().to_string();
    if address.parse::<lettre::Address>().is_err() {
        return Err(ApiError::bad_request("That is not an email address."));
    }
    c.imap
        .check("IMAP")
        .map_err(|e| ApiError::bad_request(e.to_string()))?;
    c.smtp
        .check("SMTP")
        .map_err(|e| ApiError::bad_request(e.to_string()))?;
    let username = c.username.trim().to_string();
    if username.is_empty() {
        return Err(ApiError::bad_request("The user name is missing."));
    }
    let stored = account::load(&app.db).await.ok().flatten();
    // A password the user did not type again: the stored one, if it is the
    // same mailbox.
    let same = stored
        .as_ref()
        .filter(|s| s.username == username && s.imap.host == c.imap.host);
    let password = match (
        non_empty(c.password.clone()).or_else(|| c.password.clone().filter(|p| !p.is_empty())),
        same,
    ) {
        (Some(p), _) => p,
        (None, Some(s)) => s.password.clone(),
        (None, None) => return Err(ApiError::bad_request("Enter the password.")),
    };
    let smtp_username = non_empty(c.smtp_username).unwrap_or_else(|| username.clone());
    let smtp_password = match (c.smtp_password.filter(|p| !p.is_empty()), same) {
        (Some(p), _) => p,
        (None, Some(s)) if smtp_username != username => s.smtp_password.clone(),
        (None, _) => password.clone(),
    };

    let (imap, smtp) = tokio::join!(
        client::test_imap(&c.imap, &username, &password),
        client::test_smtp(&c.smtp, &smtp_username, &smtp_password),
    );
    let (sent_folder, drafts_folder) = match imap {
        Ok(f) => f,
        Err(e) => {
            return Err(ApiError::bad_request(format!(
                "Reading mail (IMAP at {}) failed: {e:#}",
                c.imap.host.trim()
            )));
        }
    };
    if let Err(e) = smtp {
        return Err(ApiError::bad_request(format!(
            "Sending mail (SMTP at {}) failed: {e:#}",
            c.smtp.host.trim()
        )));
    }
    let a = account::Account {
        address,
        imap: account::Server {
            host: c.imap.host.trim().to_string(),
            ..c.imap
        },
        smtp: account::Server {
            host: c.smtp.host.trim().to_string(),
            ..c.smtp
        },
        username,
        password,
        smtp_username,
        smtp_password,
        sent_folder,
        drafts_folder,
        provider: non_empty(c.provider),
    };
    // Another mailbox: its first check looks back 30 days again.
    let new_mailbox = stored
        .as_ref()
        .is_none_or(|s| !s.address.eq_ignore_ascii_case(&a.address));
    account::store(&app.db, &a).await?;
    if new_mailbox {
        store_state(&app.db, &MailState::default()).await?;
    }
    if let Err(e) = learn_arrivals(&app.db).await {
        tracing::warn!("mail: cannot look for forwarded mail: {e:#}");
    }
    let mut s = settings::load(&app.db).await?;
    s.mail.enabled = true;
    settings::save(&app.db, &s).await?;
    app.scanner.wake();
    app.events.send(Event::MailChanged);
    Ok(Json(view(&app.db).await?))
}

/// Forgets the mailbox and its login. Saved mail stays.
pub async fn disconnect(State(app): State<AppState>) -> ApiResult<Json<MailView>> {
    account::remove(&app.db).await?;
    let mut s = settings::load(&app.db).await?;
    s.mail.enabled = false;
    settings::save(&app.db, &s).await?;
    app.events.send(Event::MailChanged);
    Ok(Json(view(&app.db).await?))
}

/// A saved mail's full text, read from the mailbox.
#[derive(Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct EmailMessage {
    pub from: String,
    pub to: String,
    pub cc: String,
    pub subject: String,
    pub received_at: i64,
    pub text: String,
    pub attachments: Vec<String>,
}

pub async fn message(State(app): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<EmailMessage>> {
    let message_id: Option<String> = sqlx::query_scalar("SELECT message_id FROM emails WHERE id = ?")
        .bind(id)
        .fetch_optional(&app.db)
        .await?;
    let Some(message_id) = message_id else {
        return Err(ApiError::not_found("No such email."));
    };
    let Some(account) = account::load(&app.db).await? else {
        return Err(ApiError::bad_request("No mailbox is connected."));
    };
    let not_found = || ApiError::not_found("The mail is no longer in a checked mailbox folder.");
    if !message_id.contains('@') {
        return Err(not_found());
    }
    let mut imap = client::imap(&account)
        .await
        .map_err(|e| ApiError::bad_request(format!("The mailbox did not answer: {e:#}")))?;
    let mut found = None;
    let state = load_state(&app.db).await?;
    let mut folders = vec![tools::Folder::Inbox, tools::Folder::Sent];
    folders.extend(state.watched_folders.iter().cloned().map(tools::Folder::Custom));
    if account.supports_gmail_labels() {
        folders.push(tools::Folder::Job);
    }
    for folder in folders {
        let Ok(name) = folder.name(&account) else { continue };
        if let Ok(Some(uid)) = imap.find(&name, &message_id).await {
            found = imap.read(&name, uid).await.ok().flatten();
            if found.is_some() {
                break;
            }
        }
    }
    imap.logout().await;
    let m = found.ok_or_else(not_found)?;
    Ok(Json(EmailMessage {
        from: m.header.from,
        to: m.header.to,
        cc: m.cc,
        subject: m.header.subject,
        received_at: m.header.received_at,
        text: m.text,
        attachments: m.attachments,
    }))
}

pub async fn list_open(State(app): State<AppState>) -> ApiResult<Json<Vec<EmailView>>> {
    Ok(Json(open_emails(&app.db).await?))
}

/// The user dealt with a mail: it leaves the Needs you page.
pub async fn done(State(app): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<Vec<EmailView>>> {
    let job: Option<Option<i64>> = sqlx::query_scalar("SELECT job_id FROM emails WHERE id = ?")
        .bind(id)
        .fetch_optional(&app.db)
        .await?;
    let Some(job) = job else {
        return Err(ApiError::not_found("No such email."));
    };
    sqlx::query("UPDATE emails SET status = 'done', done_at = ? WHERE id = ?")
        .bind(now())
        .bind(id)
        .execute(&app.db)
        .await?;
    if let Some(job) = job {
        app.events.job_changed(job);
    }
    app.events.send(Event::MailChanged);
    Ok(Json(open_emails(&app.db).await?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mail_bodies_have_text_and_html() {
        let (plain, html) = body(
            "Sehr geehrtes Team,\n\nich bewerbe mich\nals Entwickler <TS & .NET>.\n\n\nViele Grüße",
            &["Mit freundlichen Grüßen".into(), "Anna Müller".into(), " ".into()],
        );
        assert_eq!(
            plain,
            "Sehr geehrtes Team,\n\nich bewerbe mich als Entwickler <TS & .NET>.\n\nViele Grüße\n\nMit freundlichen Grüßen\nAnna Müller"
        );
        assert!(
            html.contains("als Entwickler &lt;TS &amp; .NET&gt;.</p>"),
            "{html}"
        );
        assert!(
            html.contains(">Mit freundlichen Grüßen<br>Anna Müller</p>"),
            "{html}"
        );
    }

    fn view_of(host: &str) -> account::AccountView {
        let server = account::Server {
            host: host.into(),
            port: 993,
            security: account::Security::Tls,
        };
        account::AccountView {
            address: "a.b@gmail.com".into(),
            imap: server.clone(),
            smtp: server,
            username: "a.b@gmail.com".into(),
            smtp_username: None,
            sent_folder: None,
            drafts_folder: None,
            provider: None,
        }
    }

    #[test]
    fn gmail_links_find_the_message() {
        assert_eq!(
            gmail_url(&view_of("imap.gmail.com"), "x+1@mail.acme.com").as_deref(),
            Some(
                "https://mail.google.com/mail/u/?authuser=a.b%40gmail.com#search/rfc822msgid%3Ax%252B1%2540mail.acme.com"
            )
        );
        assert_eq!(gmail_url(&view_of("imap.example.org"), "x@y"), None);
    }

    #[test]
    fn senders_compare_addresses() {
        let s = Sender::new("Job@Example.org".into(), Some("job@example.org".into()), &[]);
        assert!(!s.mismatch());
        let s = Sender::new("job@example.org".into(), Some("me@example.net".into()), &[]);
        assert!(s.mismatch() && s.advice().contains("give me@example.net"));
        let s = Sender::new("job@example.org".into(), None, &[]);
        assert!(!s.mismatch());
        // Mail for the profile address is forwarded to the connected mailbox.
        let s = Sender::new(
            "job@example.org".into(),
            Some("me@example.net".into()),
            &["job@example.org".into()],
        );
        assert!(!s.mismatch() && s.profile_email_arrives);
        assert!(s.advice().contains("keep job@example.org"), "{}", s.advice());
    }
}
