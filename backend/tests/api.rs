use std::path::PathBuf;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use http_body_util::BodyExt;
use questr::config::Config;
use questr::{AppState, db, router};
use serde_json::{Value, json};
use tower::ServiceExt;

async fn app() -> (Router, AppState) {
    let pool = db::open_in_memory().await.unwrap();
    let config = Config {
        port: 0,
        data_dir: PathBuf::from("/nonexistent"),
        web_dir: PathBuf::from("/nonexistent"),
        agent_dir: PathBuf::from("../agent"),
        codex_bin: "false".to_string(),
    };
    let state = AppState::new(pool, config).await.unwrap();
    (router(state.clone()), state)
}

/// Sends a request and returns status and JSON body.
async fn call(app: &Router, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
    let req = Request::builder().method(method).uri(uri);
    let req = match body {
        Some(body) => req
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string())),
        None => req.body(Body::empty()),
    }
    .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, json)
}

#[tokio::test]
async fn health_is_public() {
    let (app, _) = app().await;
    let (status, body) = call(&app, "GET", "/api/health", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["ok"], true);
}

#[tokio::test]
async fn status_needs_no_login() {
    let (app, _) = app().await;
    let (status, _) = call(&app, "GET", "/api/status", None).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn settings_round_trip_and_validation() {
    let (app, _) = app().await;

    let (_, view) = call(&app, "GET", "/api/settings", None).await;
    assert_eq!(view["settings"]["resources"]["workers"], Value::Null);
    assert_eq!(view["effective"], view["recommended"]);

    let mut settings = view["settings"].clone();
    settings["resources"]["workers"] = json!(5);
    settings["approvals"]["submitApplications"] = json!("never");
    let (status, view) = call(&app, "PUT", "/api/settings", Some(settings.clone())).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(view["effective"]["workers"], 5);

    let (_, view) = call(&app, "GET", "/api/settings", None).await;
    assert_eq!(view["settings"]["approvals"]["submitApplications"], "never");

    settings["resources"]["workers"] = json!(99);
    let (status, body) = call(&app, "PUT", "/api/settings", Some(settings)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body["error"].as_str().unwrap().contains("Workers"));
}

#[tokio::test]
async fn unknown_api_routes_are_json_404() {
    let (app, _) = app().await;
    let (status, body) = call(&app, "GET", "/api/nope", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(body["error"].is_string());
}

// ------------------------------------------------------------ jobs and MCP
//
// The pipeline is not started in these tests, so runs stay queued. MCP
// calls are made the way Codex makes them, against a step marked running.

#[tokio::test]
async fn adding_a_job_queues_a_run() {
    let (app, _) = app().await;
    let (status, body) = call(
        &app,
        "POST",
        "/api/jobs",
        Some(json!({ "url": "https://example.com/jobs/1" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["duplicate"], false);
    let job_id = body["jobId"].as_i64().unwrap();

    let (_, again) = call(
        &app,
        "POST",
        "/api/jobs",
        Some(json!({ "url": " https://example.com/jobs/1 " })),
    )
    .await;
    assert_eq!(again["duplicate"], true);
    assert_eq!(again["jobId"], job_id);

    let (_, activity) = call(&app, "GET", "/api/activity", None).await;
    let queued = activity["queued"].as_array().unwrap();
    assert_eq!(queued.len(), 1);
    let kinds: Vec<&str> = queued[0]["run"]["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["score", "cover_letter", "cv"]);

    // A queued run can be stopped, and then retried.
    let run_id = queued[0]["run"]["id"].as_i64().unwrap();
    let (status, _) = call(&app, "POST", &format!("/api/runs/{run_id}/stop"), None).await;
    assert_eq!(status, StatusCode::OK);
    let (_, job) = call(&app, "GET", &format!("/api/jobs/{job_id}"), None).await;
    assert_eq!(job["job"]["lastRunStatus"], "cancelled");
    let (status, _) = call(&app, "POST", &format!("/api/runs/{run_id}/retry"), None).await;
    assert_eq!(status, StatusCode::OK);
    let (_, job) = call(&app, "GET", &format!("/api/jobs/{job_id}"), None).await;
    assert_eq!(job["runs"][0]["steps"][0]["status"], "pending");
}

#[tokio::test]
async fn bad_job_urls_are_rejected() {
    let (app, _) = app().await;
    let (status, _) = call(&app, "POST", "/api/jobs", Some(json!({ "url": "not a link" }))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn profile_round_trip() {
    let (app, _) = app().await;
    let (_, empty) = call(&app, "GET", "/api/profile", None).await;
    assert_eq!(empty["name"], "");
    let profile = json!({ "name": "Alex Example", "masterCv": "Engineer at ACME since 2020." });
    let (status, _) = call(&app, "PUT", "/api/profile", Some(profile)).await;
    assert_eq!(status, StatusCode::OK);
    let (_, saved) = call(&app, "GET", "/api/profile", None).await;
    assert_eq!(saved["masterCv"], "Engineer at ACME since 2020.");
    assert_eq!(saved["writingStyle"], "");
}

/// Marks a step of the job's run as running with an MCP token.
async fn start_step(state: &AppState, job_id: i64, kind: &str, token: &str) -> i64 {
    sqlx::query_scalar(
        "UPDATE steps SET status = 'running', token = ?
         WHERE kind = ? AND run_id = (SELECT id FROM runs WHERE job_id = ?) RETURNING id",
    )
    .bind(token)
    .bind(kind)
    .bind(job_id)
    .fetch_one(&state.db)
    .await
    .unwrap()
}

async fn mcp(app: &Router, token: &str, method: &str, params: Value) -> (StatusCode, Value) {
    call(
        app,
        "POST",
        &format!("/mcp/{token}"),
        Some(json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params })),
    )
    .await
}

async fn tool(app: &Router, token: &str, name: &str, args: Value) -> (bool, String) {
    let (status, body) = mcp(
        app,
        token,
        "tools/call",
        json!({ "name": name, "arguments": args }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let result = &body["result"];
    (
        result["isError"].as_bool().unwrap(),
        result["content"][0]["text"].as_str().unwrap().to_string(),
    )
}

#[tokio::test]
async fn mcp_score_step() {
    let (app, state) = app().await;
    let (_, body) = call(
        &app,
        "POST",
        "/api/jobs",
        Some(json!({ "url": "https://example.com/jobs/2" })),
    )
    .await;
    let job_id = body["jobId"].as_i64().unwrap();

    // Unknown tokens are refused.
    let (status, _) = mcp(&app, "nope", "tools/list", json!({})).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    start_step(&state, job_id, "score", "tok-score").await;
    let (_, list) = mcp(&app, "tok-score", "tools/list", json!({})).await;
    let names: Vec<&str> = list["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        ["get_profile", "get_job", "save_job_details", "save_score"]
    );

    // An empty profile tells the agent to stop.
    let (is_error, text) = tool(&app, "tok-score", "get_profile", json!({})).await;
    assert!(is_error && text.contains("empty"), "{text}");

    // Score before details is refused, and so is a tool of another step.
    let score = json!({ "score": 81, "summary": "Good fit.", "pros": ["Rust"], "cons": ["On-site"] });
    let (is_error, _) = tool(&app, "tok-score", "save_score", score.clone()).await;
    assert!(is_error);
    let (is_error, _) = tool(&app, "tok-score", "save_cv", json!({})).await;
    assert!(is_error);

    let details = json!({
        "title": "Backend Engineer", "company": "Example GmbH", "location": "Berlin",
        "language": "DE", "description": "Wir suchen ".repeat(30)
    });
    let (is_error, text) = tool(&app, "tok-score", "save_job_details", details).await;
    assert!(!is_error, "{text}");
    let (is_error, _) = tool(&app, "tok-score", "save_score", score).await;
    assert!(!is_error);

    let (_, job) = call(&app, "GET", &format!("/api/jobs/{job_id}"), None).await;
    assert_eq!(job["job"]["score"], 81);
    assert_eq!(job["job"]["status"], "scored");
    assert_eq!(job["job"]["title"], "Backend Engineer");
    assert_eq!(job["language"], "de");
    assert_eq!(job["cons"], json!(["On-site"]));
}

#[tokio::test]
async fn mcp_document_step_renders_a_pdf() {
    let (app, state) = app().await;
    let (_, body) = call(
        &app,
        "POST",
        "/api/jobs",
        Some(json!({ "url": "https://example.com/jobs/3" })),
    )
    .await;
    let job_id = body["jobId"].as_i64().unwrap();
    start_step(&state, job_id, "cover_letter", "tok-letter").await;

    let (is_error, text) = tool(
        &app,
        "tok-letter",
        "save_cover_letter",
        json!({ "language": "en" }),
    )
    .await;
    assert!(is_error && text.contains("missing field"), "{text}");

    let letter = json!({
        "language": "en",
        "sender_name": "Alex Example",
        "recipient": { "company": "Example GmbH" },
        "date_line": "Berlin, 8 December 2026",
        "subject": "Application as Backend Engineer",
        "salutation": "Dear hiring team,",
        "paragraphs": ["I would like to join you."],
        "closing": "Kind regards"
    });
    let (is_error, text) = tool(&app, "tok-letter", "save_cover_letter", letter.clone()).await;
    assert!(!is_error && text.contains("version 1"), "{text}");
    let (_, text) = tool(&app, "tok-letter", "save_cover_letter", letter).await;
    assert!(text.contains("version 2"), "{text}");

    let (_, job) = call(&app, "GET", &format!("/api/jobs/{job_id}"), None).await;
    let docs = job["documents"].as_array().unwrap();
    assert_eq!(docs.len(), 2);
    assert_eq!(docs[0]["version"], 2);
    assert_eq!(docs[0]["pages"], 1);

    let req = Request::builder()
        .uri(format!("/api/documents/{}/pdf", docs[0]["id"]))
        .body(Body::empty())
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.headers()[header::CONTENT_TYPE], "application/pdf");
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    assert!(bytes.starts_with(b"%PDF"));
}

#[tokio::test]
async fn event_streams_end_on_close() {
    let (app, state) = app().await;
    let req = Request::builder().uri("/api/events").body(Body::empty()).unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    // Close while the stream is already waiting for events.
    let reader = tokio::spawn(res.into_body().collect());
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    state.events.close();
    let body = tokio::time::timeout(std::time::Duration::from_secs(2), reader).await;
    assert!(body.is_ok(), "the event stream did not end");
}
