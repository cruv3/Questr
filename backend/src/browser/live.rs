//! The live browser view: one WebSocket per viewer. The viewer picks a tab,
//! gets its screencast frames and sends mouse and keyboard input back.
//!
//! Messages to the viewer: `{type: "tabs", tabs}`, `{type: "frame", data,
//! metadata}` (a JPEG as base64), `{type: "error", message}`.
//! Commands from the viewer: `select`, `newTab`, `closeTab`, and for the
//! selected tab `mouse`, `key`, `insertText`, `navigate`, `reload`, `back`.

use std::sync::Arc;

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
                        if let Some(a) = &attached {
                            let params = cmd.get("params").cloned().unwrap_or(json!({}));
                            let _ = input_tx.send((a.session_id.clone(), method, params));
                        }
                        continue;
                    }
                    if let Err(err) = command(&cdp, &mut attached, &cmd).await {
                        tracing::debug!("live view command failed: {err:#}");
                        send(&mut socket, json!({ "type": "error", "message": format!("{err:#}") })).await?;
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

async fn command(cdp: &Arc<Cdp>, attached: &mut Option<Attached>, cmd: &Value) -> anyhow::Result<()> {
    let name = cmd["cmd"].as_str().unwrap_or("");
    match name {
        "select" => {
            let target_id = cmd["targetId"].as_str().unwrap_or("").to_string();
            detach(cdp, attached.take()).await;
            let res = cdp
                .call(
                    "Target.attachToTarget",
                    json!({ "targetId": target_id, "flatten": true }),
                    None,
                )
                .await?;
            let session_id = res["sessionId"].as_str().unwrap_or("").to_string();
            let s = Some(session_id.as_str());
            cdp.call("Page.enable", json!({}), s).await?;
            // Headless tabs never get real focus; without this, carets and
            // focus events do not work.
            cdp.call(
                "Emulation.setFocusEmulationEnabled",
                json!({ "enabled": true }),
                s,
            )
            .await?;
            cdp.call(
                "Page.startScreencast",
                json!({ "format": "jpeg", "quality": 60, "maxWidth": 1280, "maxHeight": 900 }),
                s,
            )
            .await?;
            *attached = Some(Attached {
                target_id,
                session_id,
            });
        }
        "newTab" => {
            let url = cmd["url"].as_str().unwrap_or("about:blank");
            cdp.call("Target.createTarget", json!({ "url": url }), None)
                .await?;
        }
        "closeTab" => {
            cdp.call("Target.closeTarget", json!({ "targetId": cmd["targetId"] }), None)
                .await?;
        }
        // Everything below acts on the selected tab.
        _ => {
            let Some(a) = attached.as_ref() else {
                return Ok(());
            };
            let s = Some(a.session_id.as_str());
            let params = cmd.get("params").cloned().unwrap_or(json!({}));
            match name {
                "mouse" => {
                    cdp.call("Input.dispatchMouseEvent", params, s).await?;
                }
                "key" => {
                    cdp.call("Input.dispatchKeyEvent", params, s).await?;
                }
                "insertText" => {
                    cdp.call("Input.insertText", params, s).await?;
                }
                "navigate" => {
                    cdp.call("Page.navigate", params, s).await?;
                }
                "reload" => {
                    cdp.call("Page.reload", json!({}), s).await?;
                }
                "back" => {
                    cdp.call("Runtime.evaluate", json!({ "expression": "history.back()" }), s)
                        .await?;
                }
                _ => anyhow::bail!("unknown command: {name}"),
            }
        }
    }
    Ok(())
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
