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
    // A new job is only scored; documents wait until the user applies.
    assert_eq!(kinds, ["score"]);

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

    // Documents need a scored job.
    let (status, _) = call(&app, "POST", &format!("/api/jobs/{job_id}/prepare"), None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Marking a job applied stops its queued run; opening it again clears the mark.
    let (status, job) = call(
        &app,
        "POST",
        &format!("/api/jobs/{job_id}/mark"),
        Some(json!({ "mark": "applied" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(job["status"], "applied");
    assert!(job["appliedAt"].is_i64());
    assert_eq!(job["lastRunStatus"], "cancelled");
    let (_, job) = call(
        &app,
        "POST",
        &format!("/api/jobs/{job_id}/mark"),
        Some(json!({ "mark": "open" })),
    )
    .await;
    assert_eq!(job["status"], "found");
    assert!(job["appliedAt"].is_null());
}

#[tokio::test]
async fn stop_all_pauses_until_resumed() {
    let (app, _) = app().await;
    call(
        &app,
        "POST",
        "/api/jobs",
        Some(json!({ "url": "https://example.com/jobs/9" })),
    )
    .await;
    let (status, _) = call(&app, "POST", "/api/activity/stop", None).await;
    assert_eq!(status, StatusCode::OK);
    let (_, activity) = call(&app, "GET", "/api/activity", None).await;
    assert_eq!(activity["paused"], true);
    assert_eq!(activity["queued"].as_array().unwrap().len(), 0);
    // A search the user starts runs even while paused (here it fails only
    // because there are no search terms yet).
    let (status, body) = call(&app, "POST", "/api/sources/scan", Some(json!({}))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(!body.to_string().contains("paused"), "{body}");
    call(&app, "POST", "/api/activity/resume", None).await;
    let (_, activity) = call(&app, "GET", "/api/activity", None).await;
    assert_eq!(activity["paused"], false);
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

async fn upload_extra(app: &Router, label: &str, content: &[u8]) -> (StatusCode, Value) {
    let boundary = "XBOUNDARY";
    let mut body = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"label\"\r\n\r\n{label}\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"ref.pdf\"\r\nContent-Type: application/pdf\r\n\r\n"
    )
    .into_bytes();
    body.extend_from_slice(content);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    let req = Request::builder()
        .method("POST")
        .uri("/api/profile/extras")
        .header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(Body::from(body))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

#[tokio::test]
async fn extra_documents_upload_list_delete() {
    let (app, _) = app().await;
    let (status, _) = upload_extra(&app, "Not a PDF", b"hello").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, list) = upload_extra(&app, "Reference letter Acme", b"%PDF-1.4 test").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list[0]["label"], "Reference letter Acme");
    assert_eq!(list[0]["fileName"], "ref.pdf");
    let id = list[0]["id"].as_i64().unwrap();
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/profile/extras/{id}/pdf"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let (status, list) = call(&app, "DELETE", &format!("/api/profile/extras/{id}"), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list, json!([]));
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

    let step = start_step(&state, job_id, "score", "tok-score").await;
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
    let profile = json!({"name": "Alex", "masterCv": "Built Rust APIs for order processing. JavaScript."});
    call(&app, "PUT", "/api/profile", Some(profile)).await;
    let score = json!({
        "score": 81, "summary": "Good fit.", "pros": ["Rust"], "cons": ["On-site"],
        "requirements": [
            {"requirement": "Rust APIs", "priority": "core", "fit": "direct", "evidence": "Built Rust APIs", "note": "Applied to order processing."},
            {"requirement": "Kubernetes", "priority": "bonus", "fit": "unknown", "evidence": "", "note": "Have you deployed to Kubernetes?"}
        ]
    });
    let (is_error, _) = tool(&app, "tok-score", "save_score", score.clone()).await;
    assert!(is_error);
    let (is_error, _) = tool(&app, "tok-score", "save_cv", json!({})).await;
    assert!(is_error);

    let details = json!({
        "title": "Backend Engineer", "company": "Example GmbH", "location": "Berlin",
        "language": "DE", "description": format!("Rust APIs und Kubernetes. {}", "Wir suchen ".repeat(30))
    });
    let (is_error, text) = tool(&app, "tok-score", "save_job_details", details).await;
    assert!(!is_error, "{text}");
    for (field, invalid) in [
        ("requirement", "Swift"),
        ("evidence", "Built Rust APIs at scale"),
        ("evidence", "Java"),
        ("evidence", ""),
    ] {
        let mut bad = score.clone();
        bad["requirements"][0][field] = json!(invalid);
        let (is_error, text) = tool(&app, "tok-score", "save_score", bad).await;
        assert!(is_error && text.contains("Requirement 1"), "{text}");
    }
    let saved = || {
        sqlx::query_scalar::<_, bool>("SELECT result_saved FROM steps WHERE id = ?")
            .bind(step)
            .fetch_one(&state.db)
    };
    assert!(!saved().await.unwrap());
    let (is_error, text) = tool(&app, "tok-score", "save_score", score.clone()).await;
    assert!(!is_error, "{text}");
    assert!(saved().await.unwrap());

    let (_, job) = call(&app, "GET", &format!("/api/jobs/{job_id}"), None).await;
    assert_eq!(job["job"]["score"], 81);
    assert_eq!(job["job"]["status"], "scored");
    assert_eq!(job["job"]["title"], "Backend Engineer");
    assert_eq!(job["language"], "de");
    assert_eq!(job["cons"], json!(["On-site"]));
    assert_eq!(job["requirements"], score["requirements"]);
    assert_eq!(job["analysisOutdated"], false);
    let (_, text) = tool(&app, "tok-score", "get_job", json!({})).await;
    assert_eq!(
        serde_json::from_str::<Value>(&text).unwrap()["requirements"],
        score["requirements"]
    );

    call(
        &app,
        "PUT",
        "/api/profile",
        Some(json!({"masterCv":"Now runs Kubernetes."})),
    )
    .await;
    let (_, job) = call(&app, "GET", &format!("/api/jobs/{job_id}"), None).await;
    assert_eq!(job["analysisOutdated"], true);
    assert_eq!(job["requirements"], json!([]));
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
    sqlx::query("INSERT INTO steps (run_id, kind, status) SELECT id, 'cover_letter', 'pending' FROM runs WHERE job_id = ?")
        .bind(job_id)
        .execute(&state.db)
        .await
        .unwrap();
    let step = start_step(&state, job_id, "cover_letter", "tok-letter").await;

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
    assert!(!is_error && text.contains("Draft saved"), "{text}");
    // Reject invalid revisions without replacing the last usable version.
    for body in [json!([" "]), json!(["Built an API. ".repeat(1500)])] {
        let mut bad = letter.clone();
        bad["paragraphs"] = body;
        let (is_error, text) = tool(&app, "tok-letter", "save_cover_letter", bad).await;
        assert!(
            is_error && (text.contains("paragraphs") || text.contains("Shorten")),
            "{text}"
        );
    }
    let (_, text) = tool(&app, "tok-letter", "get_job", json!({})).await;
    assert_eq!(
        serde_json::from_str::<Value>(&text).unwrap()["previousDraft"]["paragraphs"],
        letter["paragraphs"]
    );
    // Saving again only updates a private draft.
    let (_, text) = tool(&app, "tok-letter", "save_cover_letter", letter).await;
    assert!(text.contains("Draft saved"), "{text}");

    let (_, job) = call(&app, "GET", &format!("/api/jobs/{job_id}"), None).await;
    assert_eq!(job["documents"], json!([]));
    let token = questr::review::next_turn(&state.db, step, true).await.unwrap();
    let images = questr::review::previews(&state.db, step).await.unwrap();
    assert!(images[0].starts_with(b"\x89PNG"));
    let (err, _) = tool(&app, &token, "save_cover_letter", json!({})).await;
    assert!(err);
    let (err,text)=tool(&app,&token,"submit_review",json!({
        "approved":false, "assessment":"Too generic", "layout":"Fits on one page", "changes":["Add an example."]
    })).await;
    assert!(!err, "{text}");
    assert!(
        !questr::review::finish(&state.db, step, &token)
            .await
            .unwrap()
            .approved
    );
    let writer = questr::review::next_turn(&state.db, step, false).await.unwrap();
    let (_, job) = call(&app, "GET", &format!("/api/jobs/{job_id}"), None).await;
    assert_eq!(job["documents"], json!([]));
    let (_, data) = tool(&app, &writer, "get_job", json!({})).await;
    let mut revision = serde_json::from_str::<Value>(&data).unwrap()["previousDraft"].clone();
    revision["paragraphs"] = json!(["I built an order API."]);
    assert!(!tool(&app, &writer, "save_cover_letter", revision).await.0);
    let token = questr::review::next_turn(&state.db, step, true).await.unwrap();
    let verdict =
        json!({"approved":true,"assessment":"Specific example.","layout":"Full text visible.","changes":[]});
    assert!(!tool(&app, &token, "submit_review", verdict.clone()).await.0);
    assert!(
        questr::review::finish(&state.db, step, &token)
            .await
            .unwrap()
            .approved
    );
    assert!(questr::review::finish(&state.db, step, &token).await.is_err());
    let (_, job) = call(&app, "GET", &format!("/api/jobs/{job_id}"), None).await;
    assert_eq!(job["documents"][0]["review"], verdict);
    let docs = job["documents"].as_array().unwrap();
    assert_eq!(docs.len(), 1);
    assert_eq!(docs[0]["version"], 1);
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

/// The current chat's id and MCP token.
async fn chat(app: &Router, state: &AppState) -> (i64, String) {
    let (status, view) = call(app, "GET", "/api/assistant", None).await;
    assert_eq!(status, StatusCode::OK);
    let id = view["id"].as_i64().unwrap();
    let token = sqlx::query_scalar("SELECT token FROM chats WHERE id = ?")
        .bind(id)
        .fetch_one(&state.db)
        .await
        .unwrap();
    (id, token)
}

#[tokio::test]
async fn assistant_changes_the_profile_with_undo() {
    let (app, state) = app().await;
    let (chat_id, token) = chat(&app, &state).await;
    let (_, again) = call(&app, "GET", "/api/assistant", None).await;
    assert_eq!(again["id"], chat_id, "the same chat until a new one is started");

    let (_, list) = mcp(&app, &token, "tools/list", json!({})).await;
    let names: Vec<&str> = list["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"update_profile") && names.contains(&"rewrite_documents"));

    // An empty profile is fine for the Assistant: it fills it in.
    let (is_error, text) = tool(&app, &token, "get_profile", json!({})).await;
    assert!(!is_error && text.contains("still empty"), "{text}");

    let (is_error, text) = tool(
        &app,
        &token,
        "update_profile",
        json!({ "summary": "Filled in from the CV", "name": "Alex Example", "masterCv": "Engineer at ACME." }),
    )
    .await;
    assert!(!is_error, "{text}");
    let (is_error, _) = tool(
        &app,
        &token,
        "update_profile",
        json!({ "summary": "Spanish added", "masterCv": "Engineer at ACME.\nSpanish (B2)" }),
    )
    .await;
    assert!(!is_error);
    let (_, text) = tool(
        &app,
        &token,
        "update_profile",
        json!({ "summary": "Same again", "name": "Alex Example" }),
    )
    .await;
    assert!(text.contains("Nothing changed"), "{text}");
    let (is_error, _) = tool(
        &app,
        &token,
        "update_profile",
        json!({ "summary": "x", "age": 3 }),
    )
    .await;
    assert!(is_error, "unknown fields are refused");

    let (_, view) = call(&app, "GET", "/api/assistant", None).await;
    let changes: Vec<&Value> = view["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["kind"] == "change")
        .collect();
    assert_eq!(changes.len(), 2);
    assert!(changes[1]["detail"].as_str().unwrap().contains("+ Spanish (B2)"));
    let first = changes[0]["change"]["id"].as_i64().unwrap();
    let second = changes[1]["change"]["id"].as_i64().unwrap();

    // The first change cannot be undone while a newer one changed its field.
    let (status, body) = call(
        &app,
        "POST",
        &format!("/api/assistant/changes/{first}/undo"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

    let (status, _) = call(
        &app,
        "POST",
        &format!("/api/assistant/changes/{second}/undo"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, profile) = call(&app, "GET", "/api/profile", None).await;
    assert_eq!(profile["masterCv"], "Engineer at ACME.");
    let (status, _) = call(
        &app,
        "POST",
        &format!("/api/assistant/changes/{second}/undo"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "an undo happens once");

    let (status, _) = call(
        &app,
        "POST",
        &format!("/api/assistant/changes/{first}/undo"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, profile) = call(&app, "GET", "/api/profile", None).await;
    assert_eq!(profile["name"], "");
    assert_eq!(profile["masterCv"], "");

    let (_, view) = call(&app, "GET", "/api/assistant", None).await;
    let undone = view["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["change"]["undone"] == true)
        .count();
    assert_eq!(undone, 2);

    // A new chat gets a new id; the old token keeps working for its chat.
    let (_, fresh) = call(&app, "POST", "/api/assistant/chats", None).await;
    assert_ne!(fresh["id"], chat_id);
    let (_, empty_again) = call(&app, "POST", "/api/assistant/chats", None).await;
    assert_eq!(empty_again["id"], fresh["id"], "an empty chat is reused");
}

#[tokio::test]
async fn assistant_rewrites_only_the_chosen_documents() {
    let (app, state) = app().await;
    let (_, token) = chat(&app, &state).await;
    let (_, body) = call(
        &app,
        "POST",
        "/api/jobs",
        Some(json!({ "url": "https://example.com/jobs/9" })),
    )
    .await;
    let job_id = body["jobId"].as_i64().unwrap();

    let args = json!({ "jobId": job_id, "documents": ["cover_letter"], "note": "Less formal." });
    let (is_error, text) = tool(&app, &token, "rewrite_documents", args.clone()).await;
    assert!(is_error && text.contains("not been read"), "{text}");

    sqlx::query("UPDATE jobs SET description = 'Posting' WHERE id = ?")
        .bind(job_id)
        .execute(&state.db)
        .await
        .unwrap();
    let (is_error, text) = tool(&app, &token, "rewrite_documents", args.clone()).await;
    assert!(is_error && text.contains("already working"), "{text}");

    sqlx::query("UPDATE runs SET status = 'done' WHERE job_id = ?")
        .bind(job_id)
        .execute(&state.db)
        .await
        .unwrap();
    let (is_error, text) = tool(&app, &token, "rewrite_documents", args).await;
    assert!(!is_error, "{text}");

    let (_, job) = call(&app, "GET", &format!("/api/jobs/{job_id}"), None).await;
    let newest = &job["runs"][0];
    let kinds: Vec<&str> = newest["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["cover_letter"]);
    let note: Option<String> = sqlx::query_scalar("SELECT note FROM runs WHERE id = ?")
        .bind(newest["id"].as_i64().unwrap())
        .fetch_one(&state.db)
        .await
        .unwrap();
    assert_eq!(note.as_deref(), Some("Less formal."));

    let (_, text) = tool(&app, &token, "get_job", json!({ "jobId": job_id })).await;
    assert!(text.contains("\"pipelineRunning\": true"), "{text}");
    let (is_error, _) = tool(&app, &token, "get_job", json!({ "jobId": 999 })).await;
    assert!(is_error);
}

#[tokio::test]
async fn assistant_messages_need_text_or_a_file() {
    let (app, state) = app().await;
    let (chat_id, _) = chat(&app, &state).await;
    let boundary = "XBOUNDARY";
    let body = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"text\"\r\n\r\n   \r\n--{boundary}--\r\n"
    );
    let req = Request::builder()
        .method("POST")
        .uri(format!("/api/assistant/chats/{chat_id}/messages"))
        .header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(Body::from(body))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    let (status, _) = call(
        &app,
        "POST",
        &format!("/api/assistant/chats/{chat_id}/stop"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "nothing to stop");
}

#[tokio::test]
async fn assistant_saves_a_general_cv() {
    let (app, state) = app().await;
    let (_, token) = chat(&app, &state).await;
    let cv = json!({
        "language": "en",
        "name": "Alex Example",
        "headline": "Backend Engineer",
        "experience": [{ "title": "Engineer", "organization": "ACME", "start": "2020", "end": "today", "bullets": ["Built APIs"] }]
    });
    let (is_error, text) = tool(
        &app,
        &token,
        "save_general_cv",
        json!({"language": "en", "name": "Alex"}),
    )
    .await;
    assert!(is_error && text.contains("experience"), "{text}");
    let (is_error, text) = tool(&app, &token, "save_general_cv", cv.clone()).await;
    assert!(!is_error && text.contains("version 1"), "{text}");
    let (_, text) = tool(&app, &token, "save_general_cv", cv).await;
    assert!(text.contains("version 2"), "{text}");

    let (_, cvs) = call(&app, "GET", "/api/profile/cvs", None).await;
    let cvs = cvs.as_array().unwrap();
    assert_eq!(cvs.len(), 2);
    assert_eq!(cvs[0]["version"], 2);
    let req = Request::builder()
        .uri(cvs[0]["url"].as_str().unwrap())
        .body(Body::empty())
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    assert!(bytes.starts_with(b"%PDF"));

    let (_, view) = call(&app, "GET", "/api/assistant", None).await;
    let doc = view["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["kind"] == "document")
        .unwrap();
    assert_eq!(doc["link"], cvs[1]["url"]);
}

#[tokio::test]
async fn sources_plan_presets_and_learning() {
    let (app, state) = app().await;

    let (_, view) = call(&app, "GET", "/api/sources", None).await;
    assert_eq!(view["sources"], json!([]));
    assert!(view["presets"].as_array().unwrap().len() >= 3);

    // Scanning needs search terms.
    let (status, _) = call(&app, "POST", "/api/sources/scan", Some(json!({}))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let plan = json!({
        "terms": ["Rust Entwickler", " "],
        "places": [{ "location": "Dresden", "radiusKm": 30, "remote": false }, { "location": "", "radiusKm": 0, "remote": true }],
        "exclude": ["Praktikum"],
    });
    let (status, saved) = call(&app, "PUT", "/api/sources/plan", Some(plan)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(saved["terms"], json!(["Rust Entwickler"]));

    // A known site is ready at once; its address finds the preset too.
    let (_, added) = call(
        &app,
        "POST",
        "/api/sources",
        Some(json!({ "preset": "bundesagentur" })),
    )
    .await;
    let (_, again) = call(
        &app,
        "POST",
        "/api/sources",
        Some(json!({ "url": "https://www.arbeitsagentur.de/jobsuche/suche?was=x" })),
    )
    .await;
    assert_eq!(added["id"], again["id"]);
    assert_eq!(again["duplicate"], true);

    // Any other site is learned first, by an agent task.
    let (status, learned) = call(
        &app,
        "POST",
        "/api/sources",
        Some(json!({ "url": "https://jobs.example.com/" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, view) = call(&app, "GET", "/api/sources", None).await;
    let sources = view["sources"].as_array().unwrap();
    assert_eq!(sources.len(), 2);
    assert_eq!(sources[0]["status"], "active");
    assert_eq!(sources[0]["method"], "JSON API");
    let learning = sources.iter().find(|s| s["id"] == learned["id"]).unwrap();
    assert_eq!(learning["status"], "learning");
    assert_eq!(learning["task"]["kind"], "learn");

    // Its task can be stopped while it waits; the source then failed.
    let task_id = learning["task"]["id"].as_i64().unwrap();
    let (status, _) = call(&app, "POST", &format!("/api/tasks/{task_id}/stop"), None).await;
    assert_eq!(status, StatusCode::OK);
    let row = questr::sources::source(&state.db, learned["id"].as_i64().unwrap())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.status, "failed");
}

#[tokio::test]
async fn triage_keeps_and_skips() {
    let (app, state) = app().await;
    let db = &state.db;
    let plan = questr::sources::SearchPlan {
        terms: vec!["Rust".into()],
        ..Default::default()
    };
    let (_, added) = call(
        &app,
        "POST",
        "/api/sources",
        Some(json!({ "preset": "arbeitnow" })),
    )
    .await;
    let source_id = added["id"].as_i64().unwrap();
    let listing = |url: &str, title: &str| questr::sources::recipe::Listing {
        url: url.into(),
        title: title.into(),
        company: Some("Acme GmbH".into()),
        location: Some("Dresden".into()),
        ..Default::default()
    };
    use questr::sources::{Recorded, record_listing};
    let Recorded::New(keep) = record_listing(
        db,
        source_id,
        &listing("https://a.example/1", "Rust Developer"),
        &plan,
    )
    .await
    .unwrap() else {
        panic!()
    };
    let Recorded::New(skip) = record_listing(
        db,
        source_id,
        &listing("https://a.example/2", "Koch (m/w/d)"),
        &plan,
    )
    .await
    .unwrap() else {
        panic!()
    };
    // The same job under another link is known.
    assert_eq!(
        record_listing(
            db,
            source_id,
            &listing("https://b.example/9", "Rust Developer (m/w/d)"),
            &plan
        )
        .await
        .unwrap(),
        Recorded::Known
    );

    sqlx::query("UPDATE jobs SET status = 'triaging'")
        .execute(db)
        .await
        .unwrap();
    let task_id = questr::sources::tasks::create(
        db,
        questr::sources::tasks::TaskKind::Triage,
        None,
        Some(json!({ "jobIds": [keep, skip] })),
    )
    .await
    .unwrap();
    sqlx::query("UPDATE tasks SET status = 'running', token = 'tri' WHERE id = ?")
        .bind(task_id)
        .execute(db)
        .await
        .unwrap();

    let (err, text) = tool(&app, "tri", "get_listings", json!({})).await;
    assert!(!err && text.contains("Rust Developer"), "{text}");
    let (err, text) = tool(
        &app,
        "tri",
        "save_triage",
        json!({ "decisions": [
            { "jobId": keep, "keep": true, "reason": "fits" },
            { "jobId": skip, "keep": false, "reason": "cook" },
        ] }),
    )
    .await;
    assert!(!err && text.contains("1 kept, 1 skipped"), "{text}");

    let status: String = sqlx::query_scalar("SELECT status FROM jobs WHERE id = ?")
        .bind(skip)
        .fetch_one(db)
        .await
        .unwrap();
    assert_eq!(status, "skipped");
    let kinds: Vec<String> =
        sqlx::query_scalar("SELECT s.kind FROM steps s JOIN runs r ON r.id = s.run_id WHERE r.job_id = ?")
            .bind(keep)
            .fetch_all(db)
            .await
            .unwrap();
    assert_eq!(kinds, ["score"]);
}

#[tokio::test]
async fn mail_needs_a_mailbox() {
    let (app, _) = app().await;
    let (status, view) = call(&app, "GET", "/api/mail", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(view["account"], Value::Null);
    assert_eq!(view["sender"]["fromAddress"], Value::Null);

    // Mail cannot be turned on or checked without a mailbox.
    let (status, _) = call(&app, "PATCH", "/api/mail", Some(json!({ "enabled": true }))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = call(&app, "POST", "/api/mail/check", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, _) = call(
        &app,
        "POST",
        "/api/mail/discover",
        Some(json!({ "address": "no address" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let server = json!({ "host": "mail.example.org", "port": 993, "security": "tls" });
    let (status, body) = call(
        &app,
        "PUT",
        "/api/mail/account",
        Some(json!({ "address": "not-an-address", "imap": server, "smtp": server, "username": "x", "password": "y" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let (status, body) = call(
        &app,
        "PUT",
        "/api/mail/account",
        Some(json!({ "address": "anna@example.org", "imap": server, "smtp": server, "username": "anna" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body.to_string().contains("password"), "{body}");

    let (status, _) = call(&app, "GET", "/api/mail/1/message", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn job_alerts_by_email() {
    let (app, state) = app().await;
    let db = &state.db;
    let plan = json!({ "terms": ["Rust Entwickler"], "places": [], "exclude": [] });
    call(&app, "PUT", "/api/sources/plan", Some(plan)).await;
    let (status, added) = call(
        &app,
        "POST",
        "/api/sources",
        Some(json!({ "preset": "email_alerts" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{added}");
    let source_id = added["id"].as_i64().unwrap();

    // Without a mailbox it says what is missing and cannot search.
    let (_, view) = call(&app, "GET", "/api/sources", None).await;
    let source = &view["sources"][0];
    assert_eq!(source["kind"], "email");
    assert_eq!(source["status"], "active");
    assert!(
        source["statusDetail"].as_str().unwrap().contains("mailbox"),
        "{source}"
    );
    assert_eq!(source["nextScanAt"], Value::Null);
    let (status, _) = call(
        &app,
        "POST",
        "/api/sources/scan",
        Some(json!({ "sourceId": source_id })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = call(&app, "POST", "/api/sources/scan", Some(json!({}))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // An inbox check with the source on reports the jobs of alert mails.
    let alerts = questr::sources::alerts::start_scan(db).await.unwrap().unwrap();
    let input = json!({ "since": 0, "until": 1, "first": false, "alerts": alerts });
    let task_id = questr::sources::tasks::create(
        db,
        questr::sources::tasks::TaskKind::Mail,
        None,
        Some(input.clone()),
    )
    .await
    .unwrap();
    sqlx::query("UPDATE tasks SET status = 'running', token = 'mail' WHERE id = ?")
        .bind(task_id)
        .execute(db)
        .await
        .unwrap();
    let known = questr::sources::recipe::Listing {
        url: "https://www.linkedin.com/jobs/view/111/".into(),
        title: "Rust Entwickler".into(),
        company: Some("Acme".into()),
        ..Default::default()
    };
    let plan: questr::sources::SearchPlan =
        serde_json::from_value(json!({ "terms": ["Rust Entwickler"] })).unwrap();
    questr::sources::record_listing(db, source_id, &known, &plan)
        .await
        .unwrap();

    let (err, text) = tool(
        &app,
        "mail",
        "report_alert_jobs",
        json!({ "mails": [{ "id": "inbox/7", "jobs": [
            { "url": "https://www.linkedin.com/comm/jobs/view/111/?trackingId=x", "title": "Rust Entwickler", "company": "Acme" },
            { "url": "https://www.linkedin.com/comm/jobs/view/rust-dev-at-beta-222?refId=y", "title": "Rust Developer", "company": "Beta", "location": "Dresden" },
            { "url": "not a link", "title": "Broken" },
        ] }] }),
    )
    .await;
    assert!(
        !err && text.contains("1 new, 1 known") && text.contains("1 had no title"),
        "{text}"
    );
    let url: String = sqlx::query_scalar("SELECT url FROM jobs WHERE company = 'Beta'")
        .fetch_one(db)
        .await
        .unwrap();
    assert_eq!(url, "https://www.linkedin.com/jobs/view/222/");

    let line = questr::sources::alerts::finish_scan(db, &input, "done", None)
        .await
        .unwrap();
    assert_eq!(line.as_deref(), Some("2 jobs from 1 job alert (1 new)"));
    let (_, view) = call(&app, "GET", "/api/sources", None).await;
    let scan = &view["sources"][0]["lastScan"];
    assert_eq!(
        (
            scan["searches"].as_i64(),
            scan["found"].as_i64(),
            scan["new"].as_i64()
        ),
        (Some(1), Some(2), Some(1))
    );
    // The new job still waits for triage, so nothing is kept yet.
    assert_eq!(scan["kept"], Value::Null);
}

#[tokio::test]
async fn new_job_sites_are_suggested_once() {
    let (app, state) = app().await;
    let db = &state.db;
    let (status, _) = call(&app, "POST", "/api/sources/discover", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "needs search terms");
    call(
        &app,
        "PUT",
        "/api/sources/plan",
        Some(json!({ "terms": ["Rust Entwickler"] })),
    )
    .await;
    let (status, _) = call(&app, "POST", "/api/sources/discover", None).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = call(&app, "POST", "/api/sources/discover", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "one at a time");

    let (_, view) = call(&app, "GET", "/api/sources", None).await;
    let task_id = view["discover"]["id"].as_i64().unwrap();
    sqlx::query("UPDATE tasks SET status = 'running', token = 'disc' WHERE id = ?")
        .bind(task_id)
        .execute(db)
        .await
        .unwrap();
    let (err, text) = tool(
        &app,
        "disc",
        "suggest_sources",
        json!({ "sites": [
            { "name": "StepStone", "url": "https://www.stepstone.de/jobs", "reason": "big" },
            { "name": "Rust Jobs", "url": "https://rustjobs.example/", "reason": "Rust jobs in Germany" },
            { "name": "Again", "url": "https://jobs.rustjobs.example/", "reason": "same site" },
        ] }),
    )
    .await;
    assert!(
        !err && text.contains("Saved 1") && text.contains("stepstone.de/jobs"),
        "{text}"
    );

    let (_, view) = call(&app, "GET", "/api/sources", None).await;
    let suggestions = view["suggestions"].as_array().unwrap();
    assert_eq!(suggestions.len(), 1);
    let id = suggestions[0]["id"].as_i64().unwrap();
    let (status, added) = call(&app, "POST", &format!("/api/sources/suggestions/{id}/add"), None).await;
    assert_eq!(status, StatusCode::OK, "{added}");
    let (_, view) = call(&app, "GET", "/api/sources", None).await;
    assert_eq!(view["suggestions"], json!([]));
    assert_eq!(view["sources"][0]["status"], "learning");

    // Neither added nor dismissed sites come back.
    let (_, text) = tool(
        &app,
        "disc",
        "suggest_sources",
        json!({ "sites": [{ "name": "Rust Jobs", "url": "https://rustjobs.example/de", "reason": "x" }] }),
    )
    .await;
    assert!(text.contains("Saved 0"), "{text}");
}

/// Adds a job whose score run ended with `score`; returns job and run id.
async fn scored_job(app: &Router, state: &AppState, n: u32, score: i64) -> (i64, i64) {
    let (_, body) = call(
        app,
        "POST",
        "/api/jobs",
        Some(json!({ "url": format!("https://example.com/jobs/auto-{n}") })),
    )
    .await;
    let job_id = body["jobId"].as_i64().unwrap();
    sqlx::query("UPDATE jobs SET score = ?, status = 'scored', description = 'x' WHERE id = ?")
        .bind(score)
        .bind(job_id)
        .execute(&state.db)
        .await
        .unwrap();
    let run_id: i64 = sqlx::query_scalar("UPDATE runs SET status = 'done' WHERE job_id = ? RETURNING id")
        .bind(job_id)
        .fetch_one(&state.db)
        .await
        .unwrap();
    sqlx::query("UPDATE steps SET status = 'done' WHERE run_id = ?")
        .bind(run_id)
        .execute(&state.db)
        .await
        .unwrap();
    (job_id, run_id)
}

async fn queued_kinds(state: &AppState, job_id: i64) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT s.kind FROM steps s JOIN runs r ON r.id = s.run_id
         WHERE r.job_id = ? AND r.status = 'queued' ORDER BY s.kind",
    )
    .bind(job_id)
    .fetch_all(&state.db)
    .await
    .unwrap()
}

#[tokio::test]
async fn good_matches_wait_for_approval_and_are_never_applied_to_alone() {
    use questr::automation::after_run;
    use questr::settings::{self, ApprovalMode};
    let (app, state) = app().await;
    let db = &state.db;

    // Off (the default): nothing happens.
    let (job, run) = scored_job(&app, &state, 1, 90).await;
    assert!(!after_run(db, run, job).await.unwrap());

    // After approval: documents are written, the job waits.
    let mut s = settings::load(db).await.unwrap();
    s.approvals.applications = ApprovalMode::Ask;
    settings::save(db, &s).await.unwrap();
    let (low, run) = scored_job(&app, &state, 2, 10).await;
    assert!(!after_run(db, run, low).await.unwrap(), "below the minimum score");
    let (job, run) = scored_job(&app, &state, 3, 90).await;
    assert!(after_run(db, run, job).await.unwrap());
    assert_eq!(queued_kinds(&state, job).await, ["cover_letter", "cv"]);
    let approval: Option<String> = sqlx::query_scalar("SELECT approval FROM jobs WHERE id = ?")
        .bind(job)
        .fetch_one(db)
        .await
        .unwrap();
    assert_eq!(approval.as_deref(), Some("waiting"));
    let (status, _) = call(&app, "POST", &format!("/api/jobs/{job}/decline"), None).await;
    assert_eq!(status, StatusCode::OK);

    // "Automatic" from an older version is read as after approval: Questr
    // writes the documents but never applies by itself.
    s.approvals.applications = ApprovalMode::Automatic;
    settings::save(db, &s).await.unwrap();
    assert_eq!(
        settings::load(db).await.unwrap().approvals.applications,
        ApprovalMode::Ask
    );
    let (job, run) = scored_job(&app, &state, 4, 90).await;
    assert!(after_run(db, run, job).await.unwrap());
    assert_eq!(queued_kinds(&state, job).await, ["cover_letter", "cv"]);

    // And the settings page refuses it.
    let (_, body) = call(&app, "GET", "/api/settings", None).await;
    let mut settings = body["settings"].clone();
    settings["approvals"]["applications"] = json!("automatic");
    let (status, _) = call(&app, "PUT", "/api/settings", Some(settings)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn stopped_scoring_and_open_matches_are_picked_up() {
    use questr::automation::{decide_matches, requeue_unscored};
    use questr::settings::{self, ApprovalMode};
    let (app, state) = app().await;
    let db = &state.db;

    // A kept job whose score run was cancelled by "Stop everything".
    let (_, body) = call(
        &app,
        "POST",
        "/api/jobs",
        Some(json!({ "url": "https://example.com/jobs/cut" })),
    )
    .await;
    let cut = body["jobId"].as_i64().unwrap();
    sqlx::query("UPDATE runs SET status = 'cancelled' WHERE job_id = ?")
        .bind(cut)
        .execute(db)
        .await
        .unwrap();
    sqlx::query("UPDATE jobs SET status = 'found' WHERE id = ?")
        .bind(cut)
        .execute(db)
        .await
        .unwrap();
    assert_eq!(requeue_unscored(db).await.unwrap(), 1);
    assert_eq!(queued_kinds(&state, cut).await, ["score"]);
    assert_eq!(requeue_unscored(db).await.unwrap(), 0, "already queued");

    // "Score all" finds nothing more; "Score again" also takes scored jobs.
    let (old, _) = scored_job(&app, &state, 10, 80).await;
    let (_, body) = call(
        &app,
        "POST",
        "/api/jobs/score",
        Some(json!({ "which": "unscored" })),
    )
    .await;
    assert_eq!(body["queued"], 0);
    let (_, body) = call(&app, "POST", "/api/jobs/score", Some(json!({ "which": "all" }))).await;
    assert_eq!(body["queued"], 1);
    assert_eq!(queued_kinds(&state, old).await, ["score"]);

    // A match scored while applying was off is decided once it is on.
    let (match_, _) = scored_job(&app, &state, 11, 90).await;
    assert_eq!(decide_matches(db).await.unwrap(), 0, "applying is off");
    let mut s = settings::load(db).await.unwrap();
    s.approvals.applications = ApprovalMode::Ask;
    settings::save(db, &s).await.unwrap();
    assert_eq!(decide_matches(db).await.unwrap(), 1);
    assert_eq!(queued_kinds(&state, match_).await, ["cover_letter", "cv"]);

    // "Apply to all" skips jobs that already have work queued.
    let (other, _) = scored_job(&app, &state, 12, 75).await;
    let (_, body) = call(&app, "POST", "/api/jobs/apply-matches", None).await;
    assert_eq!(body["queued"], 1);
    assert_eq!(queued_kinds(&state, other).await, ["apply", "cover_letter", "cv"]);
}

#[tokio::test]
async fn replies_need_an_open_mail_and_a_mailbox() {
    let (app, _) = app().await;
    let (status, _) = call(
        &app,
        "POST",
        "/api/mail/99/reply",
        Some(json!({ "instruction": "Send it" })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // Without an instruction Questr suggests a reply; there is no mail 99.
    let (status, _) = call(&app, "POST", "/api/mail/99/reply", Some(json!({}))).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = call(
        &app,
        "POST",
        "/api/mail/99/reply/send",
        Some(json!({ "subject": "Re: x", "text": "Hi" })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = call(&app, "DELETE", "/api/mail/99/reply", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn score_again_keeps_to_its_tab_and_low_scores_can_be_archived() {
    let (app, state) = app().await;
    let (high, _) = scored_job(&app, &state, 20, 85).await;
    let (low, _) = scored_job(&app, &state, 21, 40).await;
    let (other_low, _) = scored_job(&app, &state, 22, 30).await;

    // "Score again" on Matches leaves the low scores alone.
    let (_, body) = call(
        &app,
        "POST",
        "/api/jobs/score",
        Some(json!({ "which": "matches" })),
    )
    .await;
    assert_eq!(body["queued"], 1);
    assert_eq!(queued_kinds(&state, high).await, ["score"]);
    assert!(queued_kinds(&state, low).await.is_empty());

    // "Archive all" on Below puts the low scores away for good.
    let (_, body) = call(&app, "POST", "/api/jobs/archive-below", None).await;
    assert_eq!(body["queued"], 2);
    for id in [low, other_low] {
        let status: String = sqlx::query_scalar("SELECT status FROM jobs WHERE id = ?")
            .bind(id)
            .fetch_one(&state.db)
            .await
            .unwrap();
        assert_eq!(status, "archived");
    }
    let (_, body) = call(&app, "POST", "/api/jobs/score", Some(json!({ "which": "below" }))).await;
    assert_eq!(body["queued"], 0, "archived jobs are not scored again");

    // Reopen brings one back.
    let (_, body) = call(
        &app,
        "POST",
        &format!("/api/jobs/{low}/mark"),
        Some(json!({ "mark": "open" })),
    )
    .await;
    assert_eq!(body["status"], "scored");
}

#[tokio::test]
async fn search_terms_are_checked_against_the_sources() {
    use axum::extract::Query;
    use axum::routing::get;
    use questr::sources::{SearchPlan, save_plan, terms};
    use std::collections::HashMap;

    // A job site with a search: each term finds its own postings.
    let site = Router::new().route(
        "/jobs",
        get(|Query(q): Query<HashMap<String, String>>| async move {
            let item = |id: &str, title: &str| json!({ "url": format!("https://jobs.example/{id}"), "title": title, "company": "Acme" });
            let items = match q.get("q").map(String::as_str) {
                Some("Informatiker") => vec![
                    item("a1", "Informatiker"),
                    item("a2", "Informatiker Backend"),
                    item("a3", "Informatiker Embedded"),
                    item("a4", "Praktikum Informatiker"),
                ],
                Some("Software Developer") => vec![item("a1", "Informatiker"), item("b1", "Software Developer")],
                _ => vec![],
            };
            axum::Json(json!({ "items": items }))
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, site).await.unwrap() });

    let (_, state) = app().await;
    let db = &state.db;
    let recipe = json!({
        "url": format!("http://127.0.0.1:{port}/jobs?q={{query}}&where={{location}}"),
        "items": "items",
        "fields": { "url": "{url}", "title": "{title}", "company": "{company}" },
    });
    sqlx::query(
        "INSERT INTO sources (name, url, kind, recipe, status, created_at, updated_at)
         VALUES ('Fake', 'https://jobs.example', 'recipe', ?, 'active', 0, 0)",
    )
    .bind(recipe.to_string())
    .execute(db)
    .await
    .unwrap();
    let mut plan = SearchPlan {
        terms: vec!["Software Developer".into()],
        exclude: vec!["Praktikum".into()],
        ..Default::default()
    };
    plan.validate().unwrap();
    save_plan(db, &plan).await.unwrap();
    // Questr knows one posting already.
    sqlx::query("INSERT INTO jobs (url, status, created_at, updated_at) VALUES ('https://jobs.example/a2', 'scored', 0, 0)")
        .execute(db)
        .await
        .unwrap();

    let checks = terms::check(
        db,
        &state.browser,
        &["Software Developer".into(), "Informatiker".into()],
    )
    .await
    .unwrap();
    let info = &checks[1];
    assert_eq!(info.term, "Informatiker");
    assert_eq!(info.found, 3, "the excluded posting is not counted");
    assert_eq!(info.new, 2);
    assert_eq!(info.only_this, 2, "a1 is found by the other term as well");
    assert!(info.examples.iter().all(|e| e.url != "https://jobs.example/a2"));
    assert_eq!(checks[0].found, 2);
    assert_eq!(terms::cached(db, "informatiker").await.unwrap().unwrap().new, 2);
}

#[tokio::test]
async fn signature_round_trip() {
    let (app, _state) = app().await;
    let (_, view) = call(&app, "GET", "/api/profile/signature", None).await;
    assert!(view["url"].is_null(), "{view}");

    let put = |body: Vec<u8>| {
        Request::builder()
            .method("PUT")
            .uri("/api/profile/signature")
            .header(header::CONTENT_TYPE, "image/png")
            .body(Body::from(body))
            .unwrap()
    };
    let res = app.clone().oneshot(put(b"not a png".to_vec())).await.unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);

    // A 2×1 transparent PNG.
    let png: Vec<u8> = vec![
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52, 0x00,
        0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0xf4, 0x22, 0x7f, 0x8a, 0x00,
        0x00, 0x00, 0x0b, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x60, 0x80, 0x02, 0x00, 0x00, 0x09, 0x00,
        0x01, 0xfb, 0x52, 0xb8, 0xa9, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ];
    let res = app.clone().oneshot(put(png.clone())).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let (_, view) = call(&app, "GET", "/api/profile/signature", None).await;
    let url = view["url"].as_str().unwrap().to_string();

    let res = app
        .clone()
        .oneshot(Request::builder().uri(&url).body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(res.headers()[header::CONTENT_TYPE], "image/png");
    assert_eq!(res.into_body().collect().await.unwrap().to_bytes().to_vec(), png);

    let (status, view) = call(&app, "DELETE", "/api/profile/signature", None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(view["url"].is_null(), "{view}");
}

#[tokio::test]
async fn the_same_job_under_another_address_is_not_applied_to_again() {
    use questr::automation::after_run;
    use questr::settings::{self, ApprovalMode};
    let (app, state) = app().await;
    let db = &state.db;
    let mut s = settings::load(db).await.unwrap();
    s.approvals.applications = ApprovalMode::Ask;
    settings::save(db, &s).await.unwrap();
    let name = |id: i64, company: &str, title: &str, place: &str| {
        sqlx::query("UPDATE jobs SET company = ?, title = ?, location = ? WHERE id = ?")
            .bind(company.to_string())
            .bind(title.to_string())
            .bind(place.to_string())
            .bind(id)
            .execute(db)
    };

    // Applied on one job board ...
    let (first, _) = scored_job(&app, &state, 10, 90).await;
    name(first, "ACME GmbH", "Rust Developer (m/w/d)", "Berlin")
        .await
        .unwrap();
    let (status, _) = call(
        &app,
        "POST",
        &format!("/api/jobs/{first}/mark"),
        Some(json!({ "mark": "applied" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // ... the same job on the company's own site: no documents, no approval,
    // and Apply is refused.
    let (dup, run) = scored_job(&app, &state, 11, 90).await;
    name(dup, "ACME", "Rust Developer", "Berlin, Germany")
        .await
        .unwrap();
    assert!(!after_run(db, run, dup).await.unwrap());
    let (_, detail) = call(&app, "GET", &format!("/api/jobs/{dup}"), None).await;
    assert_eq!(detail["earlierApplications"][0]["jobId"], first);
    assert_eq!(detail["earlierApplications"][0]["sameJob"], true);
    let (status, body) = call(
        &app,
        "POST",
        &format!("/api/jobs/{dup}/apply"),
        Some(json!({ "mode": "submit" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body["error"].as_str().unwrap().contains("already applied"));

    // Another job at the same company is fine, with a note on the approval.
    let (other, run) = scored_job(&app, &state, 12, 90).await;
    name(other, "Acme AG", "Platform Engineer", "Berlin")
        .await
        .unwrap();
    assert!(after_run(db, run, other).await.unwrap());
    let (_, detail) = call(&app, "GET", &format!("/api/jobs/{other}"), None).await;
    assert_eq!(detail["earlierApplications"][0]["sameJob"], false);
}

#[tokio::test]
async fn usage_limit_retry_is_scoped_and_keeps_completed_work() {
    use questr::settings;
    let (app, state) = app().await;
    let db = &state.db;
    let message = "You've hit your usage limit. Try again at 3:15 PM.";
    assert!(settings::pause_for_limit(db, message).await.unwrap());
    assert!(!settings::pause_for_limit(db, "another worker").await.unwrap());
    sqlx::query(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<38)
         INSERT INTO jobs(id,url,status,created_at,updated_at)
         SELECT i,'https://example.com/' || i,CASE WHEN i=35 THEN 'archived' ELSE 'found' END,1,1 FROM n",
    )
    .execute(db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO runs(id,job_id,status,created_at,hidden_at)
        SELECT id,id,'failed',1,CASE WHEN id=36 THEN 1 END FROM jobs",
    )
    .execute(db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO steps(run_id,kind,status,error)
        SELECT id,CASE WHEN id=34 THEN 'apply' ELSE 'score' END,'failed',
        CASE WHEN id=37 THEN 'network error' ELSE ? END FROM runs",
    )
    .bind(message)
    .execute(db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO steps(run_id,kind,status) VALUES (1,'cv','done'),(38,'cv','failed')")
        .execute(db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO runs(job_id,status,created_at) VALUES (33,'done',2)")
        .execute(db)
        .await
        .unwrap();

    let (_, activity) = call(&app, "GET", "/api/activity", None).await;
    assert_eq!(activity["usageLimit"], message);
    assert_eq!(activity["limitRunIds"], json!((1..=32).collect::<Vec<_>>()));
    let (status, result) = call(&app, "POST", "/api/runs/retry-limited", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(result["queued"], 32);
    assert!(!settings::paused(db).await.unwrap());
    let (_, activity) = call(&app, "GET", "/api/activity", None).await;
    assert_eq!(activity["queued"].as_array().unwrap().len(), 32);
    let steps = &activity["queued"][0]["run"]["steps"];
    assert_eq!(steps[0]["status"], "pending");
    assert_eq!(steps[0]["error"], Value::Null);
    assert_eq!(steps[1]["status"], "done");

    settings::set_paused(db, true).await.unwrap();
    assert!(!settings::pause_for_limit(db, message).await.unwrap());
    let (_, again) = call(&app, "POST", "/api/runs/retry-limited", None).await;
    assert_eq!(again["queued"], 0);
    assert_eq!(settings::pause(db).await.unwrap(), settings::Pause::Manual);
}
