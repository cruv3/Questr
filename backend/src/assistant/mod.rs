//! The Assistant: a chat with the agent about the user's profile, jobs and
//! documents.
//!
//! - A chat is one Codex thread. Every message continues it: a new turn, or
//!   a steer if the agent is still working on the last one.
//! - The agent changes data only through Questr's MCP server, with the
//!   chat's own URL (`/mcp/{token}`). Each profile change is stored with the
//!   old values, shown in the chat and can be undone.
//! - Turns are not resumed after a restart; the chat and its thread are.

pub mod tools;

use std::collections::HashMap;
use std::path::Path as FsPath;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use anyhow::{Context, anyhow, bail};
use axum::Json;
use axum::extract::{Multipart, Path, State};
use serde::Serialize;
use serde_json::{Map, Value, json};
use sqlx::SqlitePool;
use tokio::sync::Notify;
use ts_rs::TS;

use crate::AppState;
use crate::agent::interrupt;
use crate::codex::{AppServer, Codex, Notification, text_input};
use crate::config::Config;
use crate::db::now;
use crate::error::{ApiError, ApiResult};
use crate::events::{Event, Events};
use crate::jobs::LogKind;
use crate::pipeline::{activity_of, log_of};
use crate::profile::{self, Profile};

/// Told to the agent with every message in the setup's chat.
const SETUP_NOTE: &str = "[Questr: this chat is the side panel of the Setup page. The page itself shows the profile, the search plan, the sources, the jobs to rate, the learned rules and the sample documents. Keep every reply to one or two short sentences: no lists of numbers, links or job details, and nothing the page already shows. Do not add, enable or disable sources unless the user asks.]";

/// A turn that takes longer than this is stopped.
const TURN_TIMEOUT: Duration = Duration::from_secs(20 * 60);
/// How long a stopped turn may take to wind down.
const INTERRUPT_GRACE: Duration = Duration::from_secs(30);
/// Uploads larger than this are refused.
pub const UPLOAD_MAX_BYTES: usize = 10 * 1024 * 1024;
/// Text of an attachment given to the agent, at most.
const ATTACHMENT_MAX_CHARS: usize = 100_000;

// ---------------------------------------------------------------- types

#[derive(Serialize, TS, Clone, Debug)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ChatEntry {
    pub id: i64,
    pub at: i64,
    pub kind: LogKind,
    pub text: String,
    pub detail: Option<String>,
    /// For a `change` entry: the change it can undo.
    pub change: Option<ChangeState>,
    /// Something to open, for example the PDF of a `document` entry.
    pub link: Option<String>,
}

#[derive(Serialize, TS, Clone, Debug)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ChangeState {
    pub id: i64,
    pub undone: bool,
}

/// One chat in the list of chats.
#[derive(Serialize, TS, Clone, Debug)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ChatSummary {
    pub id: i64,
    /// The user's first message, shortened.
    pub title: String,
    pub messages: i64,
    pub busy: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Serialize, TS, Clone, Debug)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ChatView {
    pub id: i64,
    /// The agent is working on a message.
    pub busy: bool,
    /// What the agent is doing right now.
    pub activity: Option<String>,
    pub entries: Vec<ChatEntry>,
}

/// A message from the user, as the agent gets it.
pub struct Message {
    pub text: String,
    pub job_id: Option<i64>,
    pub attachment: Option<Attachment>,
    /// For the agent only, before the user's text: what the page that sent
    /// the message asks of it.
    pub context: Option<String>,
}

pub struct Attachment {
    pub name: String,
    pub text: String,
}

// ---------------------------------------------------------------- runtime

struct LiveTurn {
    server: Arc<AppServer>,
    thread_id: String,
    turn_id: String,
}

/// A chat whose agent is working.
struct LiveChat {
    /// `None` while the turn is starting.
    turn: Option<LiveTurn>,
    /// Messages that came in while the turn was starting.
    queued: Vec<String>,
    activity: Option<String>,
    stop: Arc<Notify>,
}

pub struct Assistant {
    db: SqlitePool,
    config: Arc<Config>,
    codex: Arc<Codex>,
    events: Events,
    live: Mutex<HashMap<i64, LiveChat>>,
    /// Threads that an app-server has loaded: thread id → that server.
    loaded: Mutex<HashMap<String, Weak<AppServer>>>,
}

impl Assistant {
    pub fn new(db: SqlitePool, config: Arc<Config>, events: Events, codex: Arc<Codex>) -> Arc<Self> {
        Arc::new(Self {
            db,
            config,
            codex,
            events,
            live: Mutex::new(HashMap::new()),
            loaded: Mutex::new(HashMap::new()),
        })
    }

    pub fn is_busy(&self, chat_id: i64) -> bool {
        self.live.lock().unwrap().contains_key(&chat_id)
    }

    fn activity(&self, chat_id: i64) -> Option<String> {
        self.live
            .lock()
            .unwrap()
            .get(&chat_id)
            .and_then(|c| c.activity.clone())
    }

    /// Shows the user's message in the chat and hands it to the agent.
    pub async fn send(self: &Arc<Self>, chat_id: i64, message: Message) -> anyhow::Result<()> {
        if matches!(
            crate::settings::pause(&self.db).await?,
            crate::settings::Pause::UsageLimit(_)
        ) {
            bail!("Codex usage limit reached. Resume Questr before sending your message.");
        }
        if !message.text.trim().is_empty() {
            self.log(chat_id, LogKind::User, message.text.trim(), None, None)
                .await;
        }
        // The chat the user writes in is the current one again.
        let _ = sqlx::query("UPDATE chats SET updated_at = ? WHERE id = ?")
            .bind(now())
            .bind(chat_id)
            .execute(&self.db)
            .await;
        if let Some(a) = &message.attachment {
            self.log(
                chat_id,
                LogKind::Info,
                &format!("Attached {}", a.name),
                None,
                None,
            )
            .await;
        }
        let input = self.agent_input(chat_id, &message).await?;
        self.deliver(chat_id, input).await
    }

    async fn deliver(self: &Arc<Self>, chat_id: i64, input: String) -> anyhow::Result<()> {
        // Two tries: a turn can end between looking it up and steering it.
        for _ in 0..2 {
            let steer = {
                let mut live = self.live.lock().unwrap();
                match live.get_mut(&chat_id) {
                    Some(chat) => match &chat.turn {
                        Some(t) => Some((t.server.clone(), t.thread_id.clone(), t.turn_id.clone())),
                        None => {
                            chat.queued.push(input);
                            return Ok(());
                        }
                    },
                    None => {
                        live.insert(
                            chat_id,
                            LiveChat {
                                turn: None,
                                queued: Vec::new(),
                                activity: Some("Starting".to_string()),
                                stop: Arc::new(Notify::new()),
                            },
                        );
                        None
                    }
                }
            };
            let Some((server, thread_id, turn_id)) = steer else {
                self.events.send(Event::ChatChanged { chat_id });
                let this = self.clone();
                tokio::spawn(async move { this.run_turn(chat_id, input).await });
                return Ok(());
            };
            let steered = server
                .request(
                    "turn/steer",
                    json!({ "threadId": thread_id, "expectedTurnId": turn_id, "input": text_input(&input) }),
                )
                .await;
            match steered {
                Ok(_) => return Ok(()),
                Err(err) if err.is::<crate::codex::UsageLimit>() => return Err(err),
                Err(err) => {
                    tracing::debug!(chat_id, "steer failed, starting a new turn: {err:#}");
                    tokio::time::sleep(Duration::from_millis(500)).await;
                }
            }
        }
        bail!("The Assistant is busy. Try again in a moment.")
    }

    /// Stops the agent's current turn.
    pub fn stop(&self, chat_id: i64) -> bool {
        match self.live.lock().unwrap().get(&chat_id) {
            Some(chat) => {
                // A stored permit also stops a turn that is still starting.
                chat.stop.notify_one();
                true
            }
            None => false,
        }
    }

    async fn run_turn(self: Arc<Self>, chat_id: i64, input: String) {
        let stop = match self.live.lock().unwrap().get(&chat_id) {
            Some(chat) => chat.stop.clone(),
            None => return,
        };
        if let Err(err) = self.drive(chat_id, input, &stop).await {
            if err.is::<crate::codex::UsageLimit>() {
                self.log(
                    chat_id,
                    LogKind::Info,
                    "Codex reached its usage limit. Send your question again after resuming.",
                    None,
                    None,
                )
                .await;
            } else {
                self.log(chat_id, LogKind::Error, &format!("{err:#}"), None, None)
                    .await;
            }
        }
        self.live.lock().unwrap().remove(&chat_id);
        let _ = sqlx::query("UPDATE chats SET updated_at = ? WHERE id = ?")
            .bind(now())
            .bind(chat_id)
            .execute(&self.db)
            .await;
        self.events.send(Event::ChatChanged { chat_id });
    }

    async fn drive(&self, chat_id: i64, input: String, stop: &Notify) -> anyhow::Result<()> {
        let server = self.codex.server().await?;
        let thread_id = self.thread(&server, chat_id).await?;
        let mut events = server.subscribe(&thread_id);
        let result = async {
            let turn = server
                .request(
                    "turn/start",
                    json!({ "threadId": thread_id, "input": text_input(&input) }),
                )
                .await?;
            let turn_id = turn["turn"]["id"]
                .as_str()
                .ok_or_else(|| anyhow!("turn/start returned no turn id"))?
                .to_string();
            let queued = {
                let mut live = self.live.lock().unwrap();
                let chat = live.get_mut(&chat_id).context("chat is gone")?;
                chat.turn = Some(LiveTurn {
                    server: server.clone(),
                    thread_id: thread_id.clone(),
                    turn_id: turn_id.clone(),
                });
                std::mem::take(&mut chat.queued)
            };
            for text in queued {
                server
                    .request(
                        "turn/steer",
                        json!({ "threadId": thread_id, "expectedTurnId": turn_id, "input": text_input(&text) }),
                    )
                    .await?;
            }

            let timeout = tokio::time::sleep(TURN_TIMEOUT);
            tokio::pin!(timeout);
            let mut interrupted_at: Option<tokio::time::Instant> = None;
            let mut timed_out = false;
            loop {
                let grace = async {
                    match interrupted_at {
                        Some(at) => tokio::time::sleep_until(at + INTERRUPT_GRACE).await,
                        None => std::future::pending().await,
                    }
                };
                tokio::select! {
                    n = events.recv() => {
                        let Some(n) = n else { bail!("Codex stopped while answering") };
                        server.check_limit(&n).await?;
                        if let Some(turn) = self.handle(chat_id, n).await {
                            return Ok((turn, timed_out));
                        }
                    }
                    _ = stop.notified(), if interrupted_at.is_none() => {
                        interrupt(&server, &thread_id, &turn_id).await;
                        interrupted_at = Some(tokio::time::Instant::now());
                    }
                    _ = &mut timeout, if interrupted_at.is_none() => {
                        timed_out = true;
                        interrupt(&server, &thread_id, &turn_id).await;
                        interrupted_at = Some(tokio::time::Instant::now());
                    }
                    _ = grace => bail!("Codex did not stop"),
                }
            }
        }
        .await;
        server.unsubscribe(&thread_id);

        let (turn, timed_out) = result?;
        match turn["status"].as_str().unwrap_or("") {
            "completed" => Ok(()),
            "interrupted" if timed_out => bail!(
                "The answer took longer than {} minutes and was stopped",
                TURN_TIMEOUT.as_secs() / 60
            ),
            "interrupted" => {
                self.log(chat_id, LogKind::Info, "Stopped", None, None).await;
                Ok(())
            }
            _ => {
                let message = turn["error"]["message"].as_str().unwrap_or("The agent failed");
                bail!("{message}")
            }
        }
    }

    /// The chat's Codex thread, loaded in `server`: resumed, or started if
    /// the chat has none yet (or it cannot be resumed).
    async fn thread(&self, server: &Arc<AppServer>, chat_id: i64) -> anyhow::Result<String> {
        let (token, thread_id): (String, Option<String>) =
            sqlx::query_as("SELECT token, thread_id FROM chats WHERE id = ?")
                .bind(chat_id)
                .fetch_one(&self.db)
                .await?;
        if let Some(id) = &thread_id {
            let loaded = self
                .loaded
                .lock()
                .unwrap()
                .get(id)
                .and_then(Weak::upgrade)
                .is_some_and(|s| Arc::ptr_eq(&s, server));
            if loaded {
                return Ok(id.clone());
            }
        }

        let cwd = self.config.data_dir.join("work").join(format!("chat-{chat_id}"));
        std::fs::create_dir_all(&cwd).with_context(|| format!("cannot create {}", cwd.display()))?;
        let mut params = json!({
            "cwd": cwd,
            "developerInstructions": self.instructions()?,
            "config": crate::agent::thread_config(
                json!({ "questr": { "url": format!("http://127.0.0.1:{}/mcp/{token}", self.config.port) } }),
            ),
        });

        let mut id = None;
        if let Some(old) = thread_id {
            params["threadId"] = json!(old);
            params["excludeTurns"] = json!(true);
            match server.request("thread/resume", params.clone()).await {
                Ok(_) => id = Some(old),
                Err(err) if err.is::<crate::codex::UsageLimit>() => return Err(err),
                Err(err) => {
                    tracing::warn!(chat_id, "cannot resume the chat's thread: {err:#}");
                    self.log(
                        chat_id,
                        LogKind::Info,
                        "The earlier conversation could not be loaded, so the agent starts fresh. Your profile is unchanged.",
                        None,
                        None,
                    )
                    .await;
                }
            }
            let p = params.as_object_mut().unwrap();
            p.remove("threadId");
            p.remove("excludeTurns");
        }
        let id = match id {
            Some(id) => id,
            None => {
                let thread = server.request("thread/start", params).await?;
                let id = thread["thread"]["id"]
                    .as_str()
                    .ok_or_else(|| anyhow!("thread/start returned no thread id"))?
                    .to_string();
                sqlx::query("UPDATE chats SET thread_id = ? WHERE id = ?")
                    .bind(&id)
                    .bind(chat_id)
                    .execute(&self.db)
                    .await?;
                id
            }
        };
        let mut loaded = self.loaded.lock().unwrap();
        loaded.retain(|_, s| s.strong_count() > 0);
        loaded.insert(id.clone(), Arc::downgrade(server));
        Ok(id)
    }

    /// Handles one Codex event. Returns the turn once it has ended.
    async fn handle(&self, chat_id: i64, n: Notification) -> Option<Value> {
        let p = &n.params;
        match n.method.as_str() {
            "turn/completed" => return Some(p["turn"].clone()),
            "item/started" => {
                if let Some(activity) = activity_of(&p["item"]) {
                    if let Some(chat) = self.live.lock().unwrap().get_mut(&chat_id) {
                        chat.activity = Some(activity);
                    }
                    self.events.send(Event::ChatChanged { chat_id });
                }
            }
            "item/completed" => {
                if let Some((kind, text, detail)) = log_of(&p["item"]) {
                    // A profile change shows as its own entry with Undo.
                    let item = &p["item"];
                    let saved_change = text == "questr.update_profile"
                        && item["error"].is_null()
                        && item["result"]["isError"].as_bool() != Some(true);
                    if text == "questr.read_extra_document" {
                        // Keep the activity entry without copying the PDF into the chat log.
                        self.log(chat_id, kind, &text, None, None).await;
                    } else if !saved_change {
                        self.log(chat_id, kind, &text, detail.as_deref(), None).await;
                    }
                }
            }
            "item/agentMessage/delta" => self.events.send(Event::ChatDelta {
                chat_id,
                item_id: p["itemId"].as_str().unwrap_or("").to_string(),
                delta: p["delta"].as_str().unwrap_or("").to_string(),
            }),
            "error" => {
                let message = p["error"]["message"].as_str().unwrap_or("error");
                let retry = if p["willRetry"].as_bool() == Some(true) {
                    " (retrying)"
                } else {
                    ""
                };
                self.log(chat_id, LogKind::Error, &format!("{message}{retry}"), None, None)
                    .await;
            }
            _ => {}
        }
        None
    }

    /// Adds an entry to the chat and shows it live.
    pub async fn log(
        &self,
        chat_id: i64,
        kind: LogKind,
        text: &str,
        detail: Option<&str>,
        change_id: Option<i64>,
    ) {
        self.log_entry(chat_id, kind, text, detail, change_id, None).await;
    }

    /// Adds an entry that links to something, for example a PDF.
    pub async fn log_link(&self, chat_id: i64, kind: LogKind, text: &str, link: &str) {
        self.log_entry(chat_id, kind, text, None, None, Some(link)).await;
    }

    async fn log_entry(
        &self,
        chat_id: i64,
        kind: LogKind,
        text: &str,
        detail: Option<&str>,
        change_id: Option<i64>,
        link: Option<&str>,
    ) {
        match append(&self.db, chat_id, kind, text, detail, change_id, link).await {
            Ok(entry) => self.events.send(Event::ChatLog { chat_id, entry }),
            Err(err) => tracing::warn!(chat_id, "cannot write chat log: {err:#}"),
        }
    }

    fn instructions(&self) -> anyhow::Result<String> {
        let path = self.config.agent_dir.join("assistant.md");
        std::fs::read_to_string(&path).with_context(|| format!("cannot read {}", path.display()))
    }

    /// The message as the agent gets it: what Questr has to tell it, the
    /// job the user looks at, the attachment, then the user's text.
    async fn agent_input(&self, chat_id: i64, message: &Message) -> anyhow::Result<String> {
        let mut parts = Vec::new();

        if crate::setup::is_setup_chat(&self.db, chat_id).await? {
            parts.push(SETUP_NOTE.to_string());
        }

        let undone: Vec<(i64, String)> = sqlx::query_as(
            "SELECT id, summary FROM profile_changes WHERE undone_at IS NOT NULL AND undo_reported = 0 ORDER BY id",
        )
        .fetch_all(&self.db)
        .await?;
        for (id, summary) in &undone {
            parts.push(format!(
                "[Questr: the user has undone the change \"{summary}\". Those profile fields have their earlier values again.]"
            ));
            sqlx::query("UPDATE profile_changes SET undo_reported = 1 WHERE id = ?")
                .bind(id)
                .execute(&self.db)
                .await?;
        }

        if let Some(job_id) = message.job_id {
            let job: Option<(String, Option<String>, Option<String>)> =
                sqlx::query_as("SELECT url, title, company FROM jobs WHERE id = ?")
                    .bind(job_id)
                    .fetch_optional(&self.db)
                    .await?;
            if let Some((url, title, company)) = job {
                let name = match (title, company) {
                    (Some(t), Some(c)) => format!("\"{t}\" at {c}"),
                    (Some(t), None) => format!("\"{t}\""),
                    _ => "a job".to_string(),
                };
                parts.push(format!(
                    "[Questr: the user writes about {name} (job id {job_id}, {url}). Read it with get_job.]"
                ));
            }
        }

        // Once per chat: mail from Questr does not come from the profile's
        // email. The agent mentions it when it fits and explains the fix.
        let answered: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM chat_log WHERE chat_id = ? AND kind = 'message')",
        )
        .bind(chat_id)
        .fetch_one(&self.db)
        .await?;
        if !answered {
            let sender = crate::mail::sender(&self.db).await?;
            if sender.mismatch() && crate::mail::is_on(&self.db).await? {
                parts.push(format!(
                    "[Questr: applications by email and reply drafts go out from the connected mailbox {}, but the email in the profile is {}. Mention this once, briefly, when it fits the conversation (always when the user talks about email or applying), and explain the choices from \"Sender address\" in your instructions.]",
                    sender.from_address.as_deref().unwrap_or(""),
                    sender.profile_email,
                ));
            }
        }

        if let Some(a) = &message.attachment {
            parts.push(format!(
                "[Questr: the user attached the file \"{}\". Its text follows.]\n<<<\n{}\n>>>",
                a.name,
                a.text.trim()
            ));
        }

        if let Some(context) = &message.context {
            parts.push(context.clone());
        }

        let (y, m, d) = crate::db::today();
        let text = message.text.trim();
        if text.is_empty() {
            parts.push("(No message, only the attachment.)".to_string());
        } else {
            parts.push(text.to_string());
        }
        parts.push(format!("[Today is {y}-{m:02}-{d:02}.]"));
        Ok(parts.join("\n\n"))
    }
}

// ---------------------------------------------------------------- storage

async fn append(
    db: &SqlitePool,
    chat_id: i64,
    kind: LogKind,
    text: &str,
    detail: Option<&str>,
    change_id: Option<i64>,
    link: Option<&str>,
) -> anyhow::Result<ChatEntry> {
    let at = now();
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO chat_log (chat_id, at, kind, text, detail, change_id, link) VALUES (?, ?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(chat_id)
    .bind(at)
    .bind(kind.as_str())
    .bind(text)
    .bind(detail)
    .bind(change_id)
    .bind(link)
    .fetch_one(db)
    .await?;
    Ok(ChatEntry {
        id,
        at,
        kind,
        text: text.to_string(),
        detail: detail.map(str::to_string),
        change: change_id.map(|id| ChangeState { id, undone: false }),
        link: link.map(str::to_string),
    })
}

pub(crate) async fn create_chat(db: &SqlitePool) -> anyhow::Result<i64> {
    let token = uuid::Uuid::new_v4().simple().to_string();
    let t = now();
    Ok(
        sqlx::query_scalar("INSERT INTO chats (token, created_at, updated_at) VALUES (?, ?, ?) RETURNING id")
            .bind(token)
            .bind(t)
            .bind(t)
            .fetch_one(db)
            .await?,
    )
}

/// The chat used last, created if there is none. The setup's chat belongs
/// to the setup page and is never the Assistant page's chat.
async fn current_chat(db: &SqlitePool) -> anyhow::Result<i64> {
    let setup = crate::setup::setup_chat(db).await?;
    let id: Option<i64> = sqlx::query_scalar(
        "SELECT id FROM chats WHERE id IS NOT ? ORDER BY updated_at DESC, id DESC LIMIT 1",
    )
    .bind(setup)
    .fetch_optional(db)
    .await?;
    match id {
        Some(id) => Ok(id),
        None => create_chat(db).await,
    }
}

async fn chat_view(app: &AppState, chat_id: i64) -> anyhow::Result<ChatView> {
    type Row = (
        i64,
        i64,
        String,
        String,
        Option<String>,
        Option<i64>,
        Option<i64>,
        Option<String>,
    );
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT l.id, l.at, l.kind, l.text, l.detail, l.change_id, c.undone_at, l.link
         FROM chat_log l LEFT JOIN profile_changes c ON c.id = l.change_id
         WHERE l.chat_id = ? AND l.kind != 'calibration' ORDER BY l.id",
    )
    .bind(chat_id)
    .fetch_all(&app.db)
    .await?;
    let entries = rows
        .into_iter()
        .map(
            |(id, at, kind, text, detail, change_id, undone_at, link)| ChatEntry {
                id,
                at,
                kind: LogKind::parse(&kind),
                text,
                detail,
                change: change_id.map(|id| ChangeState {
                    id,
                    undone: undone_at.is_some(),
                }),
                link,
            },
        )
        .collect();
    Ok(ChatView {
        id: chat_id,
        busy: app.assistant.is_busy(chat_id),
        activity: app.assistant.activity(chat_id),
        entries,
    })
}

/// A chat of the Assistant page: it exists and is not the setup's chat.
pub async fn is_page_chat(db: &SqlitePool, chat_id: i64) -> anyhow::Result<bool> {
    Ok(chat_exists(db, chat_id).await? && !crate::setup::is_setup_chat(db, chat_id).await?)
}

async fn chat_exists(db: &SqlitePool, chat_id: i64) -> anyhow::Result<bool> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM chats WHERE id = ?)")
            .bind(chat_id)
            .fetch_one(db)
            .await?,
    )
}

// ---------------------------------------------------------------- profile changes

/// Labels of the profile's fields, by their JSON names.
pub const PROFILE_FIELDS: [(&str, &str); 8] = [
    ("name", "Name"),
    ("email", "Email"),
    ("phone", "Phone"),
    ("address", "Address"),
    ("links", "Links"),
    ("masterCv", "Master CV"),
    ("preferences", "Preferences"),
    ("writingStyle", "Writing style"),
];

fn profile_map(profile: &Profile) -> anyhow::Result<Map<String, Value>> {
    match serde_json::to_value(profile)? {
        Value::Object(map) => Ok(map),
        _ => bail!("the profile is not an object"),
    }
}

/// Sets profile fields and stores the change so it can be undone. Returns
/// `None` if nothing changed.
pub async fn change_profile(
    app: &AppState,
    chat_id: Option<i64>,
    summary: &str,
    fields: Map<String, Value>,
) -> anyhow::Result<Option<i64>> {
    let current = profile::load(&app.db).await?;
    let mut map = profile_map(&current)?;
    let mut before = Map::new();
    let mut after = Map::new();
    for (key, value) in fields {
        let old = map.get(&key).cloned().unwrap_or(Value::Null);
        if old != value {
            before.insert(key.clone(), old);
            after.insert(key.clone(), value.clone());
            map.insert(key, value);
        }
    }
    if after.is_empty() {
        return Ok(None);
    }
    let updated: Profile = serde_json::from_value(Value::Object(map))?;

    let mut tx = app.db.begin().await?;
    let change_id: i64 = sqlx::query_scalar(
        "INSERT INTO profile_changes (chat_id, at, summary, before, after) VALUES (?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(chat_id)
    .bind(now())
    .bind(summary)
    .bind(Value::Object(before.clone()).to_string())
    .bind(Value::Object(after.clone()).to_string())
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO profile (id, data, updated_at) VALUES (1, ?, ?)
         ON CONFLICT (id) DO UPDATE SET data = excluded.data, updated_at = excluded.updated_at",
    )
    .bind(serde_json::to_string(&updated)?)
    .bind(now())
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;

    app.events.send(Event::ProfileChanged);
    if let Some(chat_id) = chat_id {
        let detail = describe_change(&before, &after);
        app.assistant
            .log(chat_id, LogKind::Change, summary, Some(&detail), Some(change_id))
            .await;
    }
    Ok(Some(change_id))
}

/// What changed, field by field, for the chat.
fn describe_change(before: &Map<String, Value>, after: &Map<String, Value>) -> String {
    let mut out = Vec::new();
    for (key, label) in PROFILE_FIELDS {
        let (Some(old), Some(new)) = (before.get(key), after.get(key)) else {
            continue;
        };
        let old = old.as_str().unwrap_or("").trim();
        let new = new.as_str().unwrap_or("").trim();
        let single = !old.contains('\n') && !new.contains('\n') && old.len() + new.len() < 240;
        if single {
            let show = |s: &str| {
                if s.is_empty() {
                    "(empty)".to_string()
                } else {
                    s.to_string()
                }
            };
            out.push(format!("{label}: {} → {}", show(old), show(new)));
            continue;
        }
        let old_lines: Vec<&str> = old.lines().map(str::trim_end).collect();
        let new_lines: Vec<&str> = new.lines().map(str::trim_end).collect();
        let mut lines = vec![format!("{label}:")];
        for line in old_lines
            .iter()
            .filter(|l| !l.trim().is_empty() && !new_lines.contains(l))
        {
            lines.push(format!("- {line}"));
        }
        for line in new_lines
            .iter()
            .filter(|l| !l.trim().is_empty() && !old_lines.contains(l))
        {
            lines.push(format!("+ {line}"));
        }
        if lines.len() == 1 {
            lines.push("  (only blank lines or the order changed)".to_string());
        }
        out.push(lines.join("\n"));
    }
    out.join("\n\n")
}

// ---------------------------------------------------------------- API

pub async fn get(State(app): State<AppState>) -> ApiResult<Json<ChatView>> {
    let chat_id = current_chat(&app.db).await?;
    Ok(Json(chat_view(&app, chat_id).await?))
}

pub async fn get_chat(State(app): State<AppState>, Path(chat_id): Path<i64>) -> ApiResult<Json<ChatView>> {
    if !chat_exists(&app.db, chat_id).await? {
        return Err(ApiError::not_found("No such chat."));
    }
    Ok(Json(chat_view(&app, chat_id).await?))
}

/// Every chat with messages, used last first. Not the setup's chat.
pub async fn list_chats(State(app): State<AppState>) -> ApiResult<Json<Vec<ChatSummary>>> {
    let setup = crate::setup::setup_chat(&app.db).await?;
    let rows: Vec<(i64, Option<String>, i64, i64, i64)> = sqlx::query_as(
        "SELECT c.id,
            (SELECT text FROM chat_log WHERE chat_id = c.id AND kind = 'user' ORDER BY id LIMIT 1),
            (SELECT COUNT(*) FROM chat_log WHERE chat_id = c.id AND kind IN ('user', 'message')),
            c.created_at, c.updated_at
         FROM chats c
         WHERE c.id IS NOT ? AND EXISTS (SELECT 1 FROM chat_log WHERE chat_id = c.id)
         ORDER BY c.updated_at DESC, c.id DESC LIMIT 200",
    )
    .bind(setup)
    .fetch_all(&app.db)
    .await?;
    Ok(Json(
        rows.into_iter()
            .map(|(id, first, messages, created_at, updated_at)| ChatSummary {
                id,
                title: chat_title(first.as_deref()),
                messages,
                busy: app.assistant.is_busy(id),
                created_at,
                updated_at,
            })
            .collect(),
    ))
}

/// A chat's name: its first message on one line, shortened.
fn chat_title(first: Option<&str>) -> String {
    let line = first
        .unwrap_or("")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if line.is_empty() {
        return "Chat without a message".to_string();
    }
    if line.chars().count() > 70 {
        let cut: String = line.chars().take(67).collect();
        format!("{}…", cut.trim_end())
    } else {
        line
    }
}

/// Deletes a chat and its log. Profile changes it made stay.
pub async fn delete_chat(State(app): State<AppState>, Path(chat_id): Path<i64>) -> ApiResult<Json<Value>> {
    if !chat_exists(&app.db, chat_id).await? {
        return Err(ApiError::not_found("No such chat."));
    }
    if crate::setup::is_setup_chat(&app.db, chat_id).await? {
        return Err(ApiError::bad_request(
            "The setup's chat belongs to the Setup page.",
        ));
    }
    if app.assistant.is_busy(chat_id) {
        return Err(ApiError::bad_request(
            "The Assistant is still answering in this chat. Stop it first.",
        ));
    }
    sqlx::query("DELETE FROM chats WHERE id = ?")
        .bind(chat_id)
        .execute(&app.db)
        .await?;
    app.events.send(Event::ChatChanged { chat_id });
    Ok(Json(json!({ "ok": true })))
}

/// Starts a new chat. The old one stays in the database.
pub async fn new_chat(State(app): State<AppState>) -> ApiResult<Json<ChatView>> {
    let chat_id = fresh_chat(&app)
        .await
        .map_err(|e| ApiError::bad_request(format!("{e:#}")))?;
    Ok(Json(chat_view(&app, chat_id).await?))
}

/// A chat to start something new in, which the Assistant page then shows:
/// the current chat if it is still empty, otherwise a new one.
pub async fn fresh_chat(app: &AppState) -> anyhow::Result<i64> {
    let current = current_chat(&app.db).await?;
    if app.assistant.is_busy(current) {
        anyhow::bail!("The Assistant is still answering. Stop it first.");
    }
    let empty: bool = sqlx::query_scalar("SELECT NOT EXISTS (SELECT 1 FROM chat_log WHERE chat_id = ?)")
        .bind(current)
        .fetch_one(&app.db)
        .await?;
    if empty {
        Ok(current)
    } else {
        create_chat(&app.db).await
    }
}

/// A message, sent as multipart form data: `text`, and optional `jobId`
/// and `file` (PDF or plain text).
pub async fn send(
    State(app): State<AppState>,
    Path(chat_id): Path<i64>,
    mut form: Multipart,
) -> ApiResult<Json<Value>> {
    if !chat_exists(&app.db, chat_id).await? {
        return Err(ApiError::not_found("No such chat."));
    }
    let bad = |e: axum::extract::multipart::MultipartError| ApiError::bad_request(e.body_text());
    let mut text = String::new();
    let mut job_id = None;
    let mut file: Option<(String, Vec<u8>)> = None;
    while let Some(field) = form.next_field().await.map_err(bad)? {
        match field.name().unwrap_or("") {
            "text" => text = field.text().await.map_err(bad)?,
            "jobId" => job_id = field.text().await.map_err(bad)?.trim().parse().ok(),
            "file" => {
                let name = field.file_name().unwrap_or("upload").to_string();
                let bytes = field.bytes().await.map_err(bad)?;
                if !bytes.is_empty() {
                    file = Some((name, bytes.to_vec()));
                }
            }
            _ => {}
        }
    }
    if text.trim().is_empty() && file.is_none() {
        return Err(ApiError::bad_request("The message is empty."));
    }
    let attachment = match file {
        Some((name, bytes)) => {
            let dir = app
                .config
                .data_dir
                .join("work")
                .join(format!("chat-{chat_id}"))
                .join("uploads");
            Some(
                read_attachment(&dir, &name, bytes)
                    .await
                    .map_err(ApiError::bad_request)?,
            )
        }
        None => None,
    };
    app.assistant
        .send(
            chat_id,
            Message {
                text,
                job_id,
                attachment,
                context: None,
            },
        )
        .await
        .map_err(|e| ApiError::bad_request(format!("{e:#}")))?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn stop(State(app): State<AppState>, Path(chat_id): Path<i64>) -> ApiResult<Json<Value>> {
    if !app.assistant.stop(chat_id) {
        return Err(ApiError::bad_request("The Assistant is not answering."));
    }
    Ok(Json(json!({ "ok": true })))
}

/// Puts the changed profile fields back to their earlier values.
pub async fn undo(State(app): State<AppState>, Path(change_id): Path<i64>) -> ApiResult<Json<Value>> {
    type Row = (Option<i64>, String, String, String, Option<i64>);
    let row: Option<Row> =
        sqlx::query_as("SELECT chat_id, summary, before, after, undone_at FROM profile_changes WHERE id = ?")
            .bind(change_id)
            .fetch_optional(&app.db)
            .await?;
    let Some((chat_id, summary, before, after, undone_at)) = row else {
        return Err(ApiError::not_found("No such change."));
    };
    if undone_at.is_some() {
        return Err(ApiError::bad_request("This change is already undone."));
    }
    let before: Map<String, Value> = serde_json::from_str(&before)?;
    let after: Map<String, Value> = serde_json::from_str(&after)?;
    let mut map = profile_map(&profile::load(&app.db).await?)?;
    for (key, value) in &after {
        if map.get(key) != Some(value) {
            return Err(ApiError::bad_request(
                "This part of the profile has changed again since. Undo the newer change first.",
            ));
        }
    }
    for (key, value) in before {
        map.insert(key, value);
    }
    let restored: Profile = serde_json::from_value(Value::Object(map))?;
    profile::save(&app.db, &restored).await?;
    sqlx::query("UPDATE profile_changes SET undone_at = ? WHERE id = ?")
        .bind(now())
        .bind(change_id)
        .execute(&app.db)
        .await?;
    app.events.send(Event::ProfileChanged);
    if let Some(chat_id) = chat_id {
        app.assistant
            .log(chat_id, LogKind::Info, &format!("Undone: {summary}"), None, None)
            .await;
        app.events.send(Event::ChatChanged { chat_id });
    }
    Ok(Json(json!({ "ok": true })))
}

/// The text of an uploaded file. PDFs are read with `pdftotext`.
async fn read_attachment(dir: &FsPath, name: &str, bytes: Vec<u8>) -> Result<Attachment, String> {
    let name = FsPath::new(name)
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty())
        .unwrap_or("upload")
        .to_string();
    let lower = name.to_lowercase();
    let text = if bytes.starts_with(b"%PDF") || lower.ends_with(".pdf") {
        pdf_text(dir, &name, bytes).await?
    } else if let Ok(text) = String::from_utf8(bytes) {
        text
    } else {
        return Err("Upload a PDF or a text file (.txt, .md).".to_string());
    };
    let text = text.replace('\u{c}', "\n").trim().to_string();
    if text.chars().filter(|c| c.is_alphanumeric()).count() < 20 {
        return Err(format!(
            "{name} has no readable text. If it is a scan, upload a text version instead."
        ));
    }
    let text = if text.chars().count() > ATTACHMENT_MAX_CHARS {
        let cut: String = text.chars().take(ATTACHMENT_MAX_CHARS).collect();
        format!("{cut}\n[… the rest of the file is cut off]")
    } else {
        text
    };
    Ok(Attachment { name, text })
}

async fn pdf_text(dir: &FsPath, name: &str, bytes: Vec<u8>) -> Result<String, String> {
    tokio::fs::create_dir_all(dir)
        .await
        .map_err(|e| format!("Cannot store the upload: {e}"))?;
    let path = dir.join(format!("{}-{name}", now()));
    tokio::fs::write(&path, &bytes)
        .await
        .map_err(|e| format!("Cannot store the upload: {e}"))?;
    let output = tokio::process::Command::new("pdftotext")
        .arg("-layout")
        .arg("-enc")
        .arg("UTF-8")
        .arg(&path)
        .arg("-")
        .output()
        .await
        .map_err(|e| format!("Cannot read PDFs here (pdftotext: {e})."))?;
    if !output.status.success() {
        return Err(format!(
            "Cannot read {name}: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chat_titles_are_one_short_line() {
        assert_eq!(chat_title(Some("  Hello\nthere ")), "Hello there");
        assert_eq!(chat_title(None), "Chat without a message");
        let long = "word ".repeat(30);
        let title = chat_title(Some(&long));
        assert!(title.ends_with('…') && title.chars().count() <= 68, "{title}");
    }

    #[test]
    fn changes_are_described_per_field() {
        let before = json!({ "phone": "", "masterCv": "Line A\nLine B" });
        let after = json!({ "phone": "+49 1", "masterCv": "Line A\nLine C" });
        let text = describe_change(before.as_object().unwrap(), after.as_object().unwrap());
        assert!(text.contains("Phone: (empty) → +49 1"), "{text}");
        assert!(text.contains("- Line B") && text.contains("+ Line C"), "{text}");
        assert!(!text.contains("Line A"), "{text}");
    }

    #[tokio::test]
    async fn text_attachments_are_read() {
        let dir = std::env::temp_dir();
        let a = read_attachment(
            &dir,
            "../cv.txt",
            "Jane Doe, engineer since 2015 in Berlin".into(),
        )
        .await
        .unwrap();
        assert_eq!(a.name, "cv.txt");
        assert!(
            read_attachment(&dir, "x.bin", vec![0xff, 0xfe, 0x00])
                .await
                .is_err()
        );
        assert!(read_attachment(&dir, "empty.txt", b"   ".to_vec()).await.is_err());
    }
}
