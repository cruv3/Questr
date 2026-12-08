//! Web UI login. There is one user with one password.
//!
//! On first start no password exists. The backend then prints a one-time
//! setup code to its log, and only someone who can read the log can set the
//! password. This stops a stranger who reaches a fresh instance first.

use std::sync::Mutex;
use std::time::Duration;

use argon2::Argon2;
use argon2::password_hash::phc::PasswordHash;
use argon2::password_hash::{PasswordHasher, PasswordVerifier};
use axum::Json;
use axum::extract::{Request, State};
use axum::middleware::Next;
use axum::response::Response;
use axum_extra::extract::CookieJar;
use axum_extra::extract::cookie::{Cookie, SameSite};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;
use ts_rs::TS;

use crate::AppState;
use crate::db::now;
use crate::error::{ApiError, ApiResult};

pub const SESSION_COOKIE: &str = "questr_session";
const SESSION_DAYS: i64 = 30;
const MIN_PASSWORD_LEN: usize = 8;

pub struct AuthState {
    /// Set while no password exists.
    setup_code: Mutex<Option<String>>,
}

impl AuthState {
    pub async fn load(db: &SqlitePool) -> anyhow::Result<Self> {
        let has_password: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM auth)")
            .fetch_one(db)
            .await?;
        let setup_code = if has_password {
            None
        } else {
            let code = new_setup_code();
            tracing::warn!("No web UI password is set yet.");
            tracing::warn!("Open the web UI and enter this setup code: {code}");
            Some(code)
        };
        Ok(Self {
            setup_code: Mutex::new(setup_code),
        })
    }

    pub fn setup_required(&self) -> bool {
        self.setup_code.lock().unwrap().is_some()
    }

    /// The current setup code (used by tests).
    pub fn setup_code(&self) -> Option<String> {
        self.setup_code.lock().unwrap().clone()
    }
}

#[derive(Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AuthStatus {
    pub setup_required: bool,
    pub authenticated: bool,
}

#[derive(Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SetupRequest {
    pub setup_code: String,
    pub password: String,
}

#[derive(Deserialize, TS)]
#[ts(export)]
pub struct LoginRequest {
    pub password: String,
}

pub async fn state(State(app): State<AppState>, jar: CookieJar) -> ApiResult<Json<AuthStatus>> {
    let authenticated = session_valid(&app.db, &jar).await?;
    Ok(Json(AuthStatus {
        setup_required: app.auth.setup_required(),
        authenticated,
    }))
}

pub async fn setup(
    State(app): State<AppState>,
    jar: CookieJar,
    Json(req): Json<SetupRequest>,
) -> ApiResult<(CookieJar, Json<AuthStatus>)> {
    {
        let code = app.auth.setup_code.lock().unwrap();
        let Some(code) = code.as_deref() else {
            return Err(ApiError::bad_request("A password is already set."));
        };
        let normalize = |s: &str| s.to_uppercase().replace([' ', '-'], "");
        if !constant_time_eq(normalize(&req.setup_code).as_bytes(), normalize(code).as_bytes()) {
            return Err(ApiError::unauthorized(
                "Wrong setup code. Find the current code in the server log.",
            ));
        }
    }
    check_password_rules(&req.password)?;
    let hash = hash_password(&req.password)?;
    let inserted = sqlx::query("INSERT OR IGNORE INTO auth (id, password_hash, updated_at) VALUES (1, ?, ?)")
        .bind(hash)
        .bind(now())
        .execute(&app.db)
        .await?;
    if inserted.rows_affected() == 0 {
        return Err(ApiError::bad_request("A password is already set."));
    }
    *app.auth.setup_code.lock().unwrap() = None;
    tracing::info!("Web UI password set.");

    let jar = start_session(&app.db, jar).await?;
    Ok((
        jar,
        Json(AuthStatus {
            setup_required: false,
            authenticated: true,
        }),
    ))
}

pub async fn login(
    State(app): State<AppState>,
    jar: CookieJar,
    Json(req): Json<LoginRequest>,
) -> ApiResult<(CookieJar, Json<AuthStatus>)> {
    let hash: Option<String> = sqlx::query_scalar("SELECT password_hash FROM auth WHERE id = 1")
        .fetch_optional(&app.db)
        .await?;
    let Some(hash) = hash else {
        return Err(ApiError::bad_request(
            "No password is set yet. Run the setup first.",
        ));
    };
    if !verify_password(&req.password, &hash) {
        // Slows down guessing.
        tokio::time::sleep(Duration::from_secs(1)).await;
        return Err(ApiError::unauthorized("Wrong password."));
    }
    let jar = start_session(&app.db, jar).await?;
    Ok((
        jar,
        Json(AuthStatus {
            setup_required: false,
            authenticated: true,
        }),
    ))
}

pub async fn logout(State(app): State<AppState>, jar: CookieJar) -> ApiResult<(CookieJar, Json<AuthStatus>)> {
    if let Some(cookie) = jar.get(SESSION_COOKIE) {
        sqlx::query("DELETE FROM sessions WHERE token_hash = ?")
            .bind(token_hash(cookie.value()))
            .execute(&app.db)
            .await?;
    }
    let jar = jar.remove(Cookie::build(SESSION_COOKIE).path("/"));
    Ok((
        jar,
        Json(AuthStatus {
            setup_required: app.auth.setup_required(),
            authenticated: false,
        }),
    ))
}

/// Middleware for every protected route.
pub async fn require_session(
    State(app): State<AppState>,
    jar: CookieJar,
    request: Request,
    next: Next,
) -> Result<Response, ApiError> {
    if session_valid(&app.db, &jar).await? {
        Ok(next.run(request).await)
    } else {
        Err(ApiError::unauthorized("Please log in."))
    }
}

async fn session_valid(db: &SqlitePool, jar: &CookieJar) -> anyhow::Result<bool> {
    let Some(cookie) = jar.get(SESSION_COOKIE) else {
        return Ok(false);
    };
    let valid: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM sessions WHERE token_hash = ? AND expires_at > ?)")
            .bind(token_hash(cookie.value()))
            .bind(now())
            .fetch_one(db)
            .await?;
    Ok(valid)
}

async fn start_session(db: &SqlitePool, jar: CookieJar) -> anyhow::Result<CookieJar> {
    let token = hex::encode(rand::random::<[u8; 32]>());
    let created = now();
    let expires = created + SESSION_DAYS * 24 * 3600;
    sqlx::query("DELETE FROM sessions WHERE expires_at <= ?")
        .bind(created)
        .execute(db)
        .await?;
    sqlx::query("INSERT INTO sessions (token_hash, created_at, expires_at) VALUES (?, ?, ?)")
        .bind(token_hash(&token))
        .bind(created)
        .bind(expires)
        .execute(db)
        .await?;
    let cookie = Cookie::build((SESSION_COOKIE, token))
        .path("/")
        .http_only(true)
        .same_site(SameSite::Strict)
        .max_age(cookie::time::Duration::days(SESSION_DAYS))
        .build();
    Ok(jar.add(cookie))
}

fn check_password_rules(password: &str) -> ApiResult<()> {
    if password.chars().count() < MIN_PASSWORD_LEN {
        return Err(ApiError::bad_request(format!(
            "The password needs at least {MIN_PASSWORD_LEN} characters."
        )));
    }
    Ok(())
}

fn hash_password(password: &str) -> anyhow::Result<String> {
    let hash = Argon2::default()
        .hash_password(password.as_bytes())
        .map_err(|e| anyhow::anyhow!("hash password: {e}"))?;
    Ok(hash.to_string())
}

fn verify_password(password: &str, hash: &str) -> bool {
    let Ok(parsed) = PasswordHash::new(hash) else {
        return false;
    };
    Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok()
}

fn token_hash(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

/// Eight characters without look-alikes (no 0/O, 1/I/L), shown as XXXX-XXXX.
fn new_setup_code() -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHJKMNPQRSTUVWXYZ23456789";
    let chars: String = (0..8)
        .map(|_| ALPHABET[rand::random_range(0..ALPHABET.len())] as char)
        .collect();
    format!("{}-{}", &chars[..4], &chars[4..])
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}
