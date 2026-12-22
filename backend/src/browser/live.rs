//! The live browser view: one WebSocket per viewer. The viewer picks a tab,
//! gets its screencast frames and sends mouse and keyboard input back.
//!
//! Messages to the viewer: `{type: "tabs", tabs}`, `{type: "tabCreated", targetId}`,
//! `{type: "frame", targetId, data, metadata}` (a JPEG as base64), `{type: "error", message}`.
//! Commands from the viewer: `select`, `newTab`, `closeTab`, and for the
//! selected tab `mouse`, `key`, `insertText`, `navigate`, `reload`, `back`, `forward`.

use std::sync::Arc;

use anyhow::{Context, ensure};
use axum::extract::State;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::response::Response;
use serde_json::{Value, json};
use tokio::sync::broadcast::error::RecvError;

use super::cdp::Cdp;
use crate::AppState;

pub async fn upgrade(ws: WebSocketUpgrade, State(app): State<AppState>) -> Response {
    ws.on_upgrade(move |socket| async move {
        if let Err(err) = viewer(socket, app).await {
            tracing::debug!("live view ended: {err:#}");
        }
    })
}

struct Attached {
    target_id: String,
    session_id: String,
}

impl Attached {
    // Older viewers omit the target. Never deliver a stale command to a new tab.
    fn accepts(&self, cmd: &Value) -> bool {
        cmd.get("targetId").is_none_or(|id| id == &self.target_id)
    }
}

async fn viewer(mut socket: WebSocket, app: AppState) -> anyhow::Result<()> {
    let _viewer = app.browser.viewer();
    let cdp = match app.browser.ensure().await {
        Ok(cdp) => cdp,
        Err(err) => {
            send(
                &mut socket,
                json!({ "type": "error", "message": format!("Chrome did not start: {err:#}") }),
            )
            .await?;
            return Err(err);
        }
    };
    let mut events = cdp.subscribe();
    let mut tabs = app.browser.subscribe_tabs();
    let mut attached: Option<Attached> = None;

    // Mouse, keys and text go to Chrome from their own task, in order: the
    // loop below never waits for Chrome's answer, so frames keep flowing
    // while the user moves the mouse.
    let (input_tx, mut input_rx) = tokio::sync::mpsc::unbounded_channel::<(String, &'static str, Value)>();
    let input_cdp = cdp.clone();
    let input_task = tokio::spawn(async move {
        while let Some((session_id, method, params)) = input_rx.recv().await {
            if let Err(err) = input_cdp.call(method, params, Some(&session_id)).await {
                tracing::debug!("live view input failed: {err:#}");
            }
        }
    });

    let initial = tabs.borrow_and_update().clone();
    send(&mut socket, json!({ "type": "tabs", "tabs": initial })).await?;

    let result: anyhow::Result<()> = async {
        loop {
            tokio::select! {
                msg = socket.recv() => {
                    let Some(Ok(msg)) = msg else { break };
                    let Message::Text(text) = msg else { continue };
                    let cmd: Value = serde_json::from_str(&text)?;
                    let input = match cmd["cmd"].as_str() {
                        Some("mouse") => Some("Input.dispatchMouseEvent"),
                        Some("key") => Some("Input.dispatchKeyEvent"),
                        Some("insertText") => Some("Input.insertText"),
                        _ => None,
                    };
                    if let Some(method) = input {
                        if let Some(a) = attached.as_ref().filter(|a| a.accepts(&cmd)) {
                            let params = cmd.get("params").cloned().unwrap_or(json!({}));
                            let _ = input_tx.send((a.session_id.clone(), method, params));
                        }
                        continue;
                    }
                    match command(&app.browser, &cdp, &mut attached, &cmd).await {
                        Ok(Some(reply)) => send(&mut socket, reply).await?,
                        Ok(None) => {}
                        Err(err) => {
                            tracing::debug!("live view command failed: {err:#}");
                            send(&mut socket, json!({ "type": "error", "message": format!("{err:#}") })).await?;
                        }
                    }
                }
                changed = tabs.changed() => {
                    if changed.is_err() { break; }
                    let list = tabs.borrow_and_update().clone();
                    if let Some(a) = &attached
                        && !list.iter().any(|t| t.target_id == a.target_id)
                    {
                        attached = None;
                    }
                    send(&mut socket, json!({ "type": "tabs", "tabs": list })).await?;
                }
                event = events.recv() => {
                    let event = match event {
                        Ok(event) => event,
                        Err(RecvError::Lagged(_)) => continue,
                        // Chrome stopped or crashed.
                        Err(RecvError::Closed) => {
                            send(&mut socket, json!({ "type": "error", "message": "Chrome stopped." })).await?;
                            break;
                        }
                    };
                    let Some(a) = &attached else { continue };
                    if event.get("sessionId").and_then(Value::as_str) != Some(a.session_id.as_str()) {
                        continue;
                    }
                    if event["method"] == "Page.screencastFrame" {
                        let params = &event["params"];
                        send(&mut socket, json!({
                            "type": "frame",
                            "targetId": a.target_id,
                            "data": params["data"],
                            "metadata": params["metadata"],
                        })).await?;
                        // Ack only after the viewer got the frame: natural flow control.
                        let session_id = a.session_id.clone();
                        let ack = json!({ "sessionId": params["sessionId"] });
                        let cdp = cdp.clone();
                        tokio::spawn(async move {
                            let _ = cdp.call("Page.screencastFrameAck", ack, Some(&session_id)).await;
                        });
                    }
                }
            }
        }
        Ok(())
    }
    .await;

    input_task.abort();
    detach(&cdp, attached.take()).await;
    result
}

fn web_address(url: &str) -> anyhow::Result<&str> {
    let url = url.trim();
    ensure!(
        url == "about:blank"
            || reqwest::Url::parse(url).is_ok_and(|u| matches!(u.scheme(), "http" | "https") && u.has_host()),
        "Only web addresses can be opened."
    );
    Ok(url)
}

async fn start_screencast(cdp: &Cdp, session_id: &str) -> anyhow::Result<()> {
    let s = Some(session_id);
    cdp.call("Page.enable", json!({}), s).await?;
    // Headless tabs never get real focus; without this, carets and focus events do not work.
    cdp.call(
        "Emulation.setFocusEmulationEnabled",
        json!({ "enabled": true }),
        s,
    )
    .await?;
    cdp.call(
        "Page.startScreencast",
        json!({ "format": "jpeg", "quality": 84, "maxWidth": 1280, "maxHeight": 900 }),
        s,
    )
    .await?;
    Ok(())
}

async fn command(
    browser: &Arc<super::Browser>,
    cdp: &Arc<Cdp>,
    attached: &mut Option<Attached>,
    cmd: &Value,
) -> anyhow::Result<Option<Value>> {
    let name = cmd["cmd"].as_str().unwrap_or("");
    match name {
        "select" => {
            let target_id = cmd["targetId"].as_str().context("Missing tab ID")?.to_owned();
            detach(cdp, attached.take()).await;
            let res = cdp
                .call(
                    "Target.attachToTarget",
                    json!({ "targetId": target_id, "flatten": true }),
                    None,
                )
                .await?;
            let tab = Attached {
                target_id,
                session_id: res["sessionId"]
                    .as_str()
                    .context("Missing Chrome session ID")?
                    .to_owned(),
            };
            if let Err(err) = start_screencast(cdp, &tab.session_id).await {
                detach(cdp, Some(tab)).await;
                return Err(err);
            }
            *attached = Some(tab);
        }
        "newTab" => {
            let url = cmd["url"].as_str().unwrap_or("about:blank");
            let target_id = browser.open_tab(web_address(url)?).await?;
            return Ok(Some(json!({ "type": "tabCreated", "targetId": target_id })));
        }
        "closeTab" => {
            cdp.call("Target.closeTarget", json!({ "targetId": cmd["targetId"] }), None)
                .await?;
        }
        // Everything below acts on the selected tab.
        _ => {
            let Some(a) = attached.as_ref().filter(|a| a.accepts(cmd)) else {
                return Ok(None);
            };
            let s = Some(a.session_id.as_str());
            match name {
                "navigate" => {
                    let url = web_address(cmd["params"]["url"].as_str().unwrap_or(""))?;
                    let result = cdp.call("Page.navigate", json!({ "url": url }), s).await?;
                    if let Some(error) = result["errorText"].as_str() {
                        anyhow::bail!("Could not open page: {error}");
                    }
                }
                "reload" => {
                    cdp.call("Page.reload", json!({}), s).await?;
                }
                "back" | "forward" => {
                    let history = cdp.call("Page.getNavigationHistory", json!({}), s).await?;
                    let index = history["currentIndex"]
                        .as_i64()
                        .context("Missing history index")?;
                    let next = if name == "back" { index - 1 } else { index + 1 };
                    if let Ok(i) = usize::try_from(next)
                        && let Some(id) = history["entries"][i]["id"].as_i64()
                    {
                        cdp.call("Page.navigateToHistoryEntry", json!({ "entryId": id }), s)
                            .await?;
                    }
                }
                _ => anyhow::bail!("unknown command: {name}"),
            }
        }
    }
    Ok(None)
}

async fn detach(cdp: &Arc<Cdp>, attached: Option<Attached>) {
    let Some(a) = attached else { return };
    let _ = cdp
        .call("Page.stopScreencast", json!({}), Some(&a.session_id))
        .await;
    let _ = cdp
        .call(
            "Target.detachFromTarget",
            json!({ "sessionId": a.session_id }),
            None,
        )
        .await;
}

async fn send(socket: &mut WebSocket, value: Value) -> anyhow::Result<()> {
    socket.send(Message::Text(value.to_string().into())).await?;
    Ok(())
}
