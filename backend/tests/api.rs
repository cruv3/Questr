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
