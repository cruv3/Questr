//! Signing Codex in from the web UI, so nobody needs a terminal.
//!
//! The sign-in runs `codex login --device-auth`: Codex prints a link and a
//! one-time code, the user enters the code on that page with their ChatGPT
//! account, and Codex writes `auth.json`. An OpenAI API key works too
//! (`codex login --with-api-key`). After a sign-in the app-server is
//! restarted so it reads the new login.

use std::process::Stdio;
use std::sync::{Arc, Mutex};

use axum::Json;
use axum::extract::State;
use axum::http::header;
use axum::response::IntoResponse;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::mpsc;
use ts_rs::TS;

use crate::AppState;
use crate::codex::Codex;
use crate::config::Config;
use crate::error::{ApiError, ApiResult};

/// How long the one-time code is valid (Codex says 15 minutes).
const CODE_VALID_SECS: i64 = 15 * 60;

#[derive(Serialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", tag = "state")]
#[ts(export)]
pub enum CodexLoginView {
    /// No sign-in is running.
    Idle,
    /// Waiting for Codex to print the link and the code.
    Starting,
    /// The user has to open `url` and enter `code`.
    #[serde(rename_all = "camelCase")]
    Waiting {
        url: String,
        code: String,
        #[ts(type = "number")]
        expires_at: i64,
    },
    Done,
    Failed {
        error: String,
    },
}

pub struct CodexLogin {
    codex: Arc<Codex>,
    config: Arc<Config>,
    view: Mutex<CodexLoginView>,
    /// The running `codex login` with its number, so it can be cancelled.
    child: tokio::sync::Mutex<Option<(u64, Child)>>,
    next: std::sync::atomic::AtomicU64,
}

impl CodexLogin {
    pub fn new(codex: Arc<Codex>, config: Arc<Config>) -> Arc<Self> {
        Arc::new(Self {
            codex,
            config,
            view: Mutex::new(CodexLoginView::Idle),
            child: tokio::sync::Mutex::new(None),
            next: std::sync::atomic::AtomicU64::new(1),
        })
    }

    fn view(&self) -> CodexLoginView {
        self.view.lock().unwrap().clone()
    }

    fn set(&self, view: CodexLoginView) {
        *self.view.lock().unwrap() = view;
    }

    fn command(&self) -> Command {
        let home = self.config.codex_home();
        std::fs::create_dir_all(&home).ok();
        let mut cmd = Command::new(&self.config.codex_bin);
        cmd.arg("login")
            .env_remove("QUESTR_SECRET_KEY")
            .env("CODEX_HOME", home)
            .env("NO_COLOR", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        cmd
    }

    /// Starts the device sign-in (cancelling one that runs) and waits until
    /// Codex has printed the link and the code.
    async fn start_device(self: &Arc<Self>) -> anyhow::Result<CodexLoginView> {
        self.cancel().await;
        let mut child = self.command().arg("--device-auth").spawn()?;
        let (tx, mut rx) = mpsc::unbounded_channel::<String>();
        forward_lines(child.stdout.take(), tx.clone());
        forward_lines(child.stderr.take(), tx);
        let id = self.next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        *self.child.lock().await = Some((id, child));
        self.set(CodexLoginView::Starting);

        let this = self.clone();
        let (found_tx, found_rx) = tokio::sync::oneshot::channel::<()>();
        tokio::spawn(async move {
            let mut found_tx = Some(found_tx);
            let mut prompt = DevicePrompt::default();
            let mut output = Vec::new();
            while let Some(line) = rx.recv().await {
                let line = strip_ansi(&line);
                prompt.read(&line);
                if !line.trim().is_empty() {
                    output.push(line.trim().to_string());
                }
                if let (Some(url), Some(code)) = (&prompt.url, &prompt.code)
                    && let Some(tx) = found_tx.take()
                {
                    this.set(CodexLoginView::Waiting {
                        url: url.clone(),
                        code: code.clone(),
                        expires_at: crate::db::now() + CODE_VALID_SECS,
                    });
                    let _ = tx.send(());
                }
            }
            // Output closed: the process has ended (or is about to).
            let mine = {
                let mut guard = this.child.lock().await;
                match guard.as_ref() {
                    Some((current, _)) if *current == id => guard.take(),
                    _ => None, // cancelled or replaced by a newer sign-in
                }
            };
            let status = match mine {
                Some((_, mut child)) => child.wait().await.ok(),
                None => None,
            };
            match status {
                Some(s) if s.success() => {
                    this.codex.restart().await;
                    this.set(CodexLoginView::Done);
                    tracing::info!("codex: signed in from the web UI");
                }
                Some(_) => this.set(CodexLoginView::Failed {
                    error: last_error(&output).unwrap_or_else(|| "The sign-in did not finish.".to_string()),
                }),
                None => {}
            }
            drop(found_tx);
        });

        let _ = tokio::time::timeout(std::time::Duration::from_secs(30), found_rx).await;
        Ok(match self.view() {
            CodexLoginView::Starting => CodexLoginView::Failed {
                error: "Codex did not show a sign-in code.".to_string(),
            },
            view => view,
        })
    }

    async fn cancel(&self) {
        if let Some((_, mut child)) = self.child.lock().await.take() {
            let _ = child.kill().await;
        }
        self.set(CodexLoginView::Idle);
    }

    async fn api_key(&self, key: &str) -> anyhow::Result<()> {
        // Codex stores any string; check the key first so a typo does not
        // look like a working sign-in.
        check_api_key(key).await?;
        self.cancel().await;
        let mut child = self
            .command()
            .arg("--with-api-key")
            .stdin(Stdio::piped())
            .spawn()?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(key.as_bytes()).await?;
            stdin.write_all(b"\n").await?;
        }
        let out = child.wait_with_output().await?;
        if !out.status.success() {
            let text = strip_ansi(&format!(
                "{}\n{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            ));
            let lines: Vec<String> = text
                .lines()
                .map(|l| l.trim().to_string())
                .filter(|l| !l.is_empty())
                .collect();
            anyhow::bail!(last_error(&lines).unwrap_or_else(|| "Codex did not accept the key.".to_string()));
        }
        self.codex.restart().await;
        self.set(CodexLoginView::Done);
        Ok(())
    }
}

/// Asks OpenAI whether the key is valid (listing models costs nothing).
async fn check_api_key(key: &str) -> anyhow::Result<()> {
    let response = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .build()?
        .get("https://api.openai.com/v1/models")
        .bearer_auth(key)
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("Cannot reach OpenAI to check the key: {e}"))?;
    match response.status().as_u16() {
        200..=299 => Ok(()),
        401 | 403 => anyhow::bail!("OpenAI does not accept this key. Check that you copied all of it."),
        status => anyhow::bail!("OpenAI answered {status} when checking the key. Try again later."),
    }
}

fn forward_lines<R: AsyncRead + Unpin + Send + 'static>(
    reader: Option<R>,
    tx: mpsc::UnboundedSender<String>,
) {
    let Some(reader) = reader else { return };
    tokio::spawn(async move {
        let mut lines = BufReader::new(reader).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
}

/// The link and the code, read from Codex's output line by line.
#[derive(Default)]
struct DevicePrompt {
    url: Option<String>,
    code: Option<String>,
}

impl DevicePrompt {
    fn read(&mut self, line: &str) {
        let line = line.trim();
        if self.url.is_none()
            && let Some(start) = line.find("https://")
        {
            let url = line[start..].split_whitespace().next().unwrap_or_default();
            self.url = Some(url.to_string());
            return;
        }
        // The code comes after the link, on a line of its own: "ABCD-EFGHI".
        if self.url.is_some() && self.code.is_none() {
            let re = Regex::new(r"^[A-Z0-9]{4,}-[A-Z0-9]{4,}$").expect("valid regex");
            if re.is_match(line) {
                self.code = Some(line.to_string());
            }
        }
    }
}

fn strip_ansi(text: &str) -> String {
    let re = Regex::new(r"\x1b\[[0-9;?]*[A-Za-z]").expect("valid regex");
    re.replace_all(text, "").into_owned()
}

/// The most telling line of a failed `codex login`.
fn last_error(lines: &[String]) -> Option<String> {
    lines
        .iter()
        .rev()
        .find(|l| l.to_lowercase().contains("error") || l.to_lowercase().contains("fail"))
        .or(lines.last())
        .cloned()
}

// ---------------------------------------------------------------- API

#[derive(Default, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CodexUsage {
    five_hour: Option<UsageWindow>,
    weekly: Option<UsageWindow>,
}

#[derive(Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct UsageWindow {
    used_percent: f64,
    // Unix seconds, when supplied by Codex.
    resets_at: Option<i64>,
}

impl CodexUsage {
    /// Keep only the two Codex windows. Other buckets may refer to a different
    /// product, and the full response includes private account information.
    fn from_limits(response: &Value) -> Self {
        let limits = response["rateLimitsByLimitId"]
            .get("codex")
            .unwrap_or(&response["rateLimits"]);
        let mut usage = Self::default();
        if limits["limitId"] != "codex" {
            return usage;
        }
        for window in [&limits["primary"], &limits["secondary"]] {
            let Some(used_percent) = window["usedPercent"]
                .as_f64()
                .filter(|n| (0.0..=100.0).contains(n))
            else {
                continue;
            };
            let value = UsageWindow {
                used_percent,
                resets_at: window["resetsAt"].as_i64().filter(|time| *time > 0),
            };
            match window["windowDurationMins"].as_i64() {
                Some(300) => usage.five_hour = Some(value),
                Some(10080) => usage.weekly = Some(value),
                _ => {}
            }
        }
        usage
    }
}

pub async fn usage(State(app): State<AppState>) -> impl IntoResponse {
    // Not all authentication methods (e.g. API keys) expose subscription limits.
    let mut usage = CodexUsage::default();
    if tokio::fs::try_exists(app.config.codex_home().join("auth.json"))
        .await
        .unwrap_or(false)
    {
        let read = app.codex_login.codex.rate_limits();
        match tokio::time::timeout(std::time::Duration::from_secs(10), read).await {
            Ok(Ok(response)) => usage = CodexUsage::from_limits(&response),
            Ok(Err(_)) => tracing::debug!("Codex usage unavailable"),
            Err(_) => tracing::debug!("Codex usage read timed out"),
        }
    }
    ([(header::CACHE_CONTROL, "no-store")], Json(usage))
}

pub async fn get(State(app): State<AppState>) -> Json<CodexLoginView> {
    Json(app.codex_login.view())
}

pub async fn start(State(app): State<AppState>) -> ApiResult<Json<CodexLoginView>> {
    let view = app
        .codex_login
        .start_device()
        .await
        .map_err(|e| ApiError::bad_request(format!("Cannot start the sign-in: {e}")))?;
    Ok(Json(view))
}

pub async fn cancel(State(app): State<AppState>) -> Json<CodexLoginView> {
    app.codex_login.cancel().await;
    Json(CodexLoginView::Idle)
}

#[derive(Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ApiKeyInput {
    pub key: String,
}

pub async fn api_key(
    State(app): State<AppState>,
    Json(input): Json<ApiKeyInput>,
) -> ApiResult<Json<CodexLoginView>> {
    let key = input.key.trim();
    if key.is_empty() {
        return Err(ApiError::bad_request("Enter an API key."));
    }
    app.codex_login
        .api_key(key)
        .await
        .map_err(|e| ApiError::bad_request(e.to_string()))?;
    Ok(Json(CodexLoginView::Done))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn usage_matches_windows_by_duration_and_omits_account_data() {
        let response = json!({
            "accountId": "private",
            "rateLimits": {"limitId":"premium"},
            "rateLimitsByLimitId": {"codex": {
                "limitId": "codex",
                "primary": {"usedPercent":22,"windowDurationMins":10080},
                "secondary": {"usedPercent":100,"windowDurationMins":300,"resetsAt":1797866145}
            }}
        });
        assert_eq!(
            json!(CodexUsage::from_limits(&response)),
            json!({
                "fiveHour": {"usedPercent":100.0,"resetsAt":1797866145},
                "weekly": {"usedPercent":22.0,"resetsAt":null}
            })
        );
    }

    #[test]
    fn usage_fallback_distinguishes_zero_from_unavailable() {
        let mut response = json!({"rateLimits": {
            "limitId":"codex",
            "primary":{"usedPercent":0,"windowDurationMins":300},
            "secondary":{"usedPercent":25,"windowDurationMins":1440}
        }});
        let usage = CodexUsage::from_limits(&response);
        assert_eq!(usage.five_hour.unwrap().used_percent, 0.0);
        assert!(usage.weekly.is_none());
        response["rateLimits"]["limitId"] = json!("premium");
        assert!(CodexUsage::from_limits(&response).five_hour.is_none());
    }

    #[test]
    fn reads_device_prompt() {
        let output = "Welcome to Codex [v\x1b[90m0.163.0\x1b[0m]\n\
            Follow these steps to sign in with ChatGPT using device code authorization:\n\
            1. Open this link in your browser and sign in to your account\n   \
            \x1b[94mhttps://auth.openai.com/codex/device\x1b[0m\n\
            2. Enter this one-time code \x1b[90m(expires in 15 minutes)\x1b[0m\n   \
            \x1b[94mSBHN-ECQJQ\x1b[0m\n";
        let mut prompt = DevicePrompt::default();
        for line in output.lines() {
            prompt.read(&strip_ansi(line));
        }
        assert_eq!(
            prompt.url.as_deref(),
            Some("https://auth.openai.com/codex/device")
        );
        assert_eq!(prompt.code.as_deref(), Some("SBHN-ECQJQ"));
    }
}
