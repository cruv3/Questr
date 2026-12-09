//! Live events for the web UI, sent as Server-Sent Events on `/api/events`.

use std::convert::Infallible;
use std::time::Duration;

use axum::extract::State;
use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use futures_util::Stream;
use serde::Serialize;
use tokio::sync::{broadcast, watch};
use tokio_stream::StreamExt;
use tokio_stream::wrappers::BroadcastStream;
use ts_rs::TS;

use crate::AppState;
use crate::assistant::ChatEntry;
use crate::jobs::LogEntry;

#[derive(Serialize, TS, Clone, Debug)]
#[serde(tag = "type", rename_all = "camelCase")]
#[ts(export)]
pub enum Event {
    /// A job, its runs or its documents changed. Reload what shows it.
    #[serde(rename_all = "camelCase")]
    JobChanged { job_id: i64 },
    /// A new line in a step's log.
    #[serde(rename_all = "camelCase")]
    StepLog { step_id: i64, entry: LogEntry },
    /// Text the agent is writing right now. Not stored; the full message
    /// follows as a `stepLog` entry.
    #[serde(rename_all = "camelCase")]
    StepDelta {
        step_id: i64,
        item_id: String,
        delta: String,
    },
    /// The profile changed (from the UI or through an agent).
    ProfileChanged,
    /// A new entry in an Assistant chat.
    #[serde(rename_all = "camelCase")]
    ChatLog { chat_id: i64, entry: ChatEntry },
    /// Text the Assistant is writing right now. Not stored.
    #[serde(rename_all = "camelCase")]
    ChatDelta {
        chat_id: i64,
        item_id: String,
        delta: String,
    },
    /// A chat started or stopped working, or an entry changed (undo).
    #[serde(rename_all = "camelCase")]
    ChatChanged { chat_id: i64 },
    /// The search plan, a source, a scan or a source task changed.
    SourcesChanged,
    /// Ideas or the latest review changed.
    IdeasChanged,
    /// Saved mail, the inbox check or the mailbox settings changed.
    MailChanged,
    /// A step asks the user for something, or a request was answered.
    RequestsChanged,
    /// A new line in a source task's log.
    #[serde(rename_all = "camelCase")]
    TaskLog { task_id: i64, entry: LogEntry },
    /// Text a source task's agent is writing right now. Not stored.
    #[serde(rename_all = "camelCase")]
    TaskDelta {
        task_id: i64,
        item_id: String,
        delta: String,
    },
}

#[derive(Clone)]
pub struct Events {
    tx: broadcast::Sender<Event>,
    /// Set on shutdown: open streams end, so the server can stop.
    closing: watch::Sender<bool>,
}

impl Default for Events {
    fn default() -> Self {
        let (tx, _) = broadcast::channel(1024);
        let (closing, _) = watch::channel(false);
        Self { tx, closing }
    }
}

impl Events {
    /// Ends all open event streams.
    pub fn close(&self) {
        // `send_replace` also works when no stream is open.
        self.closing.send_replace(true);
        tracing::debug!("event streams closed");
    }

    pub fn send(&self, event: Event) {
        // No receivers is fine: nobody has the UI open.
        let _ = self.tx.send(event);
    }

    pub fn job_changed(&self, job_id: i64) {
        self.send(Event::JobChanged { job_id });
    }
}

pub async fn stream(State(app): State<AppState>) -> Sse<impl Stream<Item = Result<SseEvent, Infallible>>> {
    let rx = app.events.tx.subscribe();
    let mut closing = app.events.closing.subscribe();
    let closed = async move {
        let _ = closing.wait_for(|closed| *closed).await;
    };
    let stream = BroadcastStream::new(rx).filter_map(|item| {
        let event = match item {
            Ok(event) => event,
            // The client was too slow and missed events: tell it to reload.
            Err(_) => return Some(Ok(SseEvent::default().event("lagged").data("{}"))),
        };
        serde_json::to_string(&event)
            .ok()
            .map(|json| Ok(SseEvent::default().data(json)))
    });
    let stream = futures_util::StreamExt::take_until(stream, Box::pin(closed));
    Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
}
