//! A tiny MCP server over Streamable HTTP (JSON responses only, no SSE).
//! Just enough for the spike: `save_note` and `list_notes`.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};

use crate::AppState;

pub async fn post(State(app): State<AppState>, Json(msg): Json<Value>) -> Response {
    let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
    let Some(id) = msg.get("id").cloned() else {
        // Notifications (for example notifications/initialized) get no body.
        return StatusCode::ACCEPTED.into_response();
    };
    let params = msg.get("params").cloned().unwrap_or(Value::Null);
    tracing::info!(method, "MCP request");

    let result = match method {
        "initialize" => Ok(json!({
            "protocolVersion": params.get("protocolVersion").cloned().unwrap_or(json!("2025-06-18")),
            "capabilities": { "tools": {} },
            "serverInfo": { "name": "questr-spike", "version": "0.0.0" }
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": [
            {
                "name": "save_note",
                "description": "Save a short note in Questr. Use it to report results of a task.",
                "inputSchema": {
                    "type": "object",
                    "properties": { "text": { "type": "string", "description": "The note" } },
                    "required": ["text"]
                }
            },
            {
                "name": "list_notes",
                "description": "List all notes saved in Questr.",
                "inputSchema": { "type": "object", "properties": {} }
            }
        ]})),
        "tools/call" => call_tool(&app, &params),
        _ => Err((-32601, format!("method not found: {method}"))),
    };

    let body = match result {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err((code, message)) => {
            json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
        }
    };
    Json(body).into_response()
}

pub async fn get() -> StatusCode {
    // No server-initiated stream in the spike.
    StatusCode::METHOD_NOT_ALLOWED
}

fn call_tool(app: &AppState, params: &Value) -> Result<Value, (i64, String)> {
    let name = params.get("name").and_then(Value::as_str).unwrap_or("");
    let args = params.get("arguments").cloned().unwrap_or(json!({}));
    let text = match name {
        "save_note" => {
            let Some(note) = args.get("text").and_then(Value::as_str) else {
                return Ok(tool_text("Missing argument: text", true));
            };
            tracing::info!(note, "note saved");
            app.notes.lock().unwrap().push(note.to_string());
            "Saved.".to_string()
        }
        "list_notes" => {
            let notes = app.notes.lock().unwrap();
            if notes.is_empty() {
                "No notes yet.".to_string()
            } else {
                notes.join("\n")
            }
        }
        _ => return Err((-32602, format!("unknown tool: {name}"))),
    };
    Ok(tool_text(&text, false))
}

fn tool_text(text: &str, is_error: bool) -> Value {
    json!({ "content": [{ "type": "text", "text": text }], "isError": is_error })
}
