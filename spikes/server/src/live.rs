//! Live browser view: one WebSocket per viewer. The viewer picks a tab, gets
//! its screencast frames and sends mouse and keyboard input back.

use std::sync::Arc;

use axum::extract::State;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::response::Response;
use serde_json::{Value, json};
use tokio::sync::broadcast::error::RecvError;

use crate::AppState;
use crate::cdp::Cdp;

pub async fn upgrade(ws: WebSocketUpgrade, State(app): State<AppState>) -> Response {
    ws.on_upgrade(move |socket| async move {
        if let Err(err) = viewer(socket, app).await {
            tracing::warn!("viewer ended: {err:#}");
        }
    })
}

struct Attached {
    target_id: String,
    session_id: String,
}

async fn viewer(mut socket: WebSocket, app: AppState) -> anyhow::Result<()> {
    let cdp = app.cdp.clone();
    let mut events = cdp.subscribe();
    let mut tabs = app.tabs.subscribe();
    let mut attached: Option<Attached> = None;

    let initial = tabs.borrow_and_update().clone();
    send(&mut socket, json!({ "type": "tabs", "tabs": initial })).await?;

    let result: anyhow::Result<()> = async {
        loop {
            tokio::select! {
                msg = socket.recv() => {
                    let Some(Ok(msg)) = msg else { break };
                    let Message::Text(text) = msg else { continue };
                    let cmd: Value = serde_json::from_str(&text)?;
                    if let Err(err) = command(&cdp, &mut attached, &cmd).await {
                        tracing::warn!("command failed: {err:#}");
                        send(&mut socket, json!({ "type": "error", "message": format!("{err:#}") })).await?;
                    }
                }
                changed = tabs.changed() => {
                    if changed.is_err() { break; }
                    let list = tabs.borrow_and_update().clone();
                    if let Some(a) = &attached {
                        let still_open = list.iter().any(|t| t["targetId"] == a.target_id.as_str());
                        if !still_open { attached = None; }
                    }
                    send(&mut socket, json!({ "type": "tabs", "tabs": list })).await?;
                }
                event = events.recv() => {
                    let event = match event {
                        Ok(event) => event,
                        Err(RecvError::Lagged(_)) => continue,
                        Err(RecvError::Closed) => break,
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
                .call("Target.attachToTarget", json!({ "targetId": target_id, "flatten": true }), None)
                .await?;
            let session_id = res["sessionId"].as_str().unwrap_or("").to_string();
            let s = Some(session_id.as_str());
            cdp.call("Target.activateTarget", json!({ "targetId": target_id }), None).await?;
            cdp.call("Page.enable", json!({}), s).await?;
            // Headless tabs never get real focus; without this, carets and
            // focus events do not work.
            cdp.call("Emulation.setFocusEmulationEnabled", json!({ "enabled": true }), s).await?;
            cdp.call(
                "Page.startScreencast",
                json!({ "format": "jpeg", "quality": 60, "maxWidth": 1280, "maxHeight": 800 }),
                s,
            )
            .await?;
            *attached = Some(Attached { target_id, session_id });
        }
        "newTab" => {
            let url = cmd["url"].as_str().unwrap_or("about:blank");
            cdp.call("Target.createTarget", json!({ "url": url }), None).await?;
        }
        "closeTab" => {
            cdp.call("Target.closeTarget", json!({ "targetId": cmd["targetId"] }), None).await?;
        }
        // Everything below acts on the attached tab.
        _ => {
            let Some(a) = attached.as_ref() else { return Ok(()) };
            let s = Some(a.session_id.as_str());
            let params = cmd.get("params").cloned().unwrap_or(json!({}));
            match name {
                "mouse" => { cdp.call("Input.dispatchMouseEvent", params, s).await?; }
                "key" => { cdp.call("Input.dispatchKeyEvent", params, s).await?; }
                "insertText" => { cdp.call("Input.insertText", params, s).await?; }
                "navigate" => { cdp.call("Page.navigate", params, s).await?; }
                "reload" => { cdp.call("Page.reload", json!({}), s).await?; }
                "back" => {
                    cdp.call("Runtime.evaluate", json!({ "expression": "history.back()" }), s).await?;
                }
                _ => anyhow::bail!("unknown command: {name}"),
            }
        }
    }
    Ok(())
}

async fn detach(cdp: &Arc<Cdp>, attached: Option<Attached>) {
    let Some(a) = attached else { return };
    let _ = cdp.call("Page.stopScreencast", json!({}), Some(&a.session_id)).await;
    let _ = cdp
        .call("Target.detachFromTarget", json!({ "sessionId": a.session_id }), None)
        .await;
}

async fn send(socket: &mut WebSocket, value: Value) -> anyhow::Result<()> {
    socket.send(Message::Text(value.to_string().into())).await?;
    Ok(())
}
