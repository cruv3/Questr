//! A small Chrome DevTools Protocol client over one browser-level
//! WebSocket. Sessions for single tabs use flat mode (`sessionId` on each
//! message).

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message;

type Reply = std::result::Result<Value, Value>;

/// A CDP call that gets no answer in this time failed.
const CALL_TIMEOUT: Duration = Duration::from_secs(30);

pub struct Cdp {
    outgoing: mpsc::UnboundedSender<String>,
    next_id: AtomicU64,
    pending: Mutex<HashMap<u64, oneshot::Sender<Reply>>>,
    events: broadcast::Sender<Arc<Value>>,
    alive: AtomicBool,
}

impl Cdp {
    pub async fn connect(url: &str) -> Result<Arc<Self>> {
        let (ws, _) = tokio_tungstenite::connect_async(url)
            .await
            .context("cannot connect to Chrome DevTools")?;
        let (mut sink, mut stream) = ws.split();
        let (outgoing, mut rx) = mpsc::unbounded_channel::<String>();
        let (events, _) = broadcast::channel(512);

        let cdp = Arc::new(Self {
            outgoing,
            next_id: AtomicU64::new(1),
            pending: Mutex::new(HashMap::new()),
            events,
            alive: AtomicBool::new(true),
        });

        tokio::spawn(async move {
            while let Some(text) = rx.recv().await {
                if sink.send(Message::text(text)).await.is_err() {
                    break;
                }
            }
        });

        let reader = cdp.clone();
        tokio::spawn(async move {
            while let Some(Ok(msg)) = stream.next().await {
                let Message::Text(text) = msg else { continue };
                let Ok(value) = serde_json::from_str::<Value>(&text) else {
                    continue;
                };
                if let Some(id) = value.get("id").and_then(Value::as_u64) {
                    let waiter = reader.pending.lock().unwrap().remove(&id);
                    if let Some(waiter) = waiter {
                        let reply = match value.get("error") {
                            Some(err) => Err(err.clone()),
                            None => Ok(value.get("result").cloned().unwrap_or(Value::Null)),
                        };
                        let _ = waiter.send(reply);
                    }
                } else {
                    let _ = reader.events.send(Arc::new(value));
                }
            }
            reader.alive.store(false, Ordering::SeqCst);
            // Waiting callers get "connection closed".
            reader.pending.lock().unwrap().clear();
            tracing::info!("CDP connection closed");
        });

        Ok(cdp)
    }

    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }

    pub async fn call(&self, method: &str, params: Value, session: Option<&str>) -> Result<Value> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let mut msg = json!({ "id": id, "method": method, "params": params });
        if let Some(session) = session {
            msg["sessionId"] = json!(session);
        }
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(id, tx);
        self.outgoing
            .send(msg.to_string())
            .map_err(|_| anyhow!("CDP connection closed"))?;
        match tokio::time::timeout(CALL_TIMEOUT, rx).await {
            Ok(Ok(Ok(result))) => Ok(result),
            Ok(Ok(Err(err))) => Err(anyhow!("{method} failed: {err}")),
            Ok(Err(_)) => Err(anyhow!("{method}: connection closed")),
            Err(_) => {
                self.pending.lock().unwrap().remove(&id);
                Err(anyhow!("{method}: no answer from Chrome"))
            }
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Arc<Value>> {
        self.events.subscribe()
    }
}
