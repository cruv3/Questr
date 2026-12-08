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

/// Sends a request and returns status, session cookie (if set) and JSON body.
async fn call(
    app: &Router,
    method: &str,
    uri: &str,
    cookie: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Option<String>, Value) {
    let mut req = Request::builder().method(method).uri(uri);
    if let Some(cookie) = cookie {
        req = req.header(header::COOKIE, cookie);
    }
    let req = match body {
        Some(body) => req
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string())),
        None => req.body(Body::empty()),
    }
    .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let cookie = res
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .find(|v| v.starts_with("questr_session=") && !v.starts_with("questr_session=;"))
        .map(|v| v.split(';').next().unwrap().to_string());
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, cookie, json)
}

async fn set_up(app: &Router, state: &AppState) -> String {
    let code = state.auth.setup_code().unwrap();
    let (status, cookie, _) = call(
        app,
        "POST",
        "/api/auth/setup",
        None,
        Some(json!({ "setupCode": code, "password": "correct horse" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    cookie.unwrap()
}

#[tokio::test]
async fn health_is_public() {
    let (app, _) = app().await;
    let (status, _, body) = call(&app, "GET", "/api/health", None, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["ok"], true);
}

#[tokio::test]
async fn fresh_instance_requires_setup() {
    let (app, _) = app().await;
    let (_, _, body) = call(&app, "GET", "/api/auth/state", None, None).await;
    assert_eq!(body, json!({ "setupRequired": true, "authenticated": false }));
}

#[tokio::test]
async fn setup_needs_the_code_from_the_log() {
    let (app, _) = app().await;
    let (status, _, _) = call(
        &app,
        "POST",
        "/api/auth/setup",
        None,
        Some(json!({ "setupCode": "WRONG-CODE", "password": "correct horse" })),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn setup_rejects_short_passwords() {
    let (app, state) = app().await;
    let code = state.auth.setup_code().unwrap();
    let (status, _, body) = call(
        &app,
        "POST",
        "/api/auth/setup",
        None,
        Some(json!({ "setupCode": code, "password": "short" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body["error"].as_str().unwrap().contains("8"));
}

#[tokio::test]
async fn setup_code_accepts_lowercase_without_dash() {
    let (app, state) = app().await;
    let code = state.auth.setup_code().unwrap().to_lowercase().replace('-', "");
    let (status, _, _) = call(
        &app,
        "POST",
        "/api/auth/setup",
        None,
        Some(json!({ "setupCode": code, "password": "correct horse" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn setup_works_only_once() {
    let (app, state) = app().await;
    let code = state.auth.setup_code().unwrap();
    set_up(&app, &state).await;
    let (status, _, _) = call(
        &app,
        "POST",
        "/api/auth/setup",
        None,
        Some(json!({ "setupCode": code, "password": "another password" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn protected_routes_need_a_session() {
    let (app, state) = app().await;
    let (status, _, _) = call(&app, "GET", "/api/settings", None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let cookie = set_up(&app, &state).await;
    let (status, _, _) = call(&app, "GET", "/api/settings", Some(&cookie), None).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn login_and_logout() {
    let (app, state) = app().await;
    set_up(&app, &state).await;

    let (status, _, _) = call(
        &app,
        "POST",
        "/api/auth/login",
        None,
        Some(json!({ "password": "wrong password" })),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (status, cookie, _) = call(
        &app,
        "POST",
        "/api/auth/login",
        None,
        Some(json!({ "password": "correct horse" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let cookie = cookie.unwrap();

    let (_, _, body) = call(&app, "GET", "/api/auth/state", Some(&cookie), None).await;
    assert_eq!(body["authenticated"], true);

    call(&app, "POST", "/api/auth/logout", Some(&cookie), None).await;
    let (status, _, _) = call(&app, "GET", "/api/status", Some(&cookie), None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn settings_round_trip_and_validation() {
    let (app, state) = app().await;
    let cookie = set_up(&app, &state).await;

    let (_, _, view) = call(&app, "GET", "/api/settings", Some(&cookie), None).await;
    assert_eq!(view["settings"]["resources"]["workers"], Value::Null);
    assert_eq!(view["effective"], view["recommended"]);

    let mut settings = view["settings"].clone();
    settings["resources"]["workers"] = json!(5);
    settings["approvals"]["submitApplications"] = json!("never");
    let (status, _, view) = call(
        &app,
        "PUT",
        "/api/settings",
        Some(&cookie),
        Some(settings.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(view["effective"]["workers"], 5);

    let (_, _, view) = call(&app, "GET", "/api/settings", Some(&cookie), None).await;
    assert_eq!(view["settings"]["approvals"]["submitApplications"], "never");

    settings["resources"]["workers"] = json!(99);
    let (status, _, body) = call(&app, "PUT", "/api/settings", Some(&cookie), Some(settings)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body["error"].as_str().unwrap().contains("Workers"));
}

#[tokio::test]
async fn unknown_api_routes_are_json_404() {
    let (app, _) = app().await;
    let (status, _, body) = call(&app, "GET", "/api/nope", None, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(body["error"].is_string());
}
