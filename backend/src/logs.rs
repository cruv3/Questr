//! Questr's own log, so problems are found without digging through `docker logs`.
//!
//! Every warning and error, from any part of the backend or reported by the
//! web UI, plus Questr's own info lines, is kept in two places:
//! - `<data>/logs/questr.log`, one JSON object per line. At 5 MiB it moves to
//!   `questr.log.1` (and that one to `.2`), so the log never grows past ~15 MiB.
//! - the last [`KEEP`] lines in memory, for the Logs page.
//!
//! The console output (`docker logs`) stays as it was.

use std::collections::VecDeque;
use std::fmt::Write as _;
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use axum::Json;
use axum::extract::Query;
use axum::http::header;
use axum::response::IntoResponse;
use serde::{Deserialize, Serialize};
use tracing::field::{Field, Visit};
use tracing::{Level, Metadata, Subscriber};
use tracing_subscriber::Layer;
use tracing_subscriber::layer::Context;
use ts_rs::TS;

use crate::db::civil_from_days;
use crate::error::{ApiError, ApiResult};

/// Lines kept in memory for the Logs page.
const KEEP: usize = 2000;
/// Size at which the log file is rotated.
const ROTATE_AT: u64 = 5 * 1024 * 1024;
/// Rotated files kept next to the current one.
const ROTATED: u32 = 2;
/// The target of problems the web UI reports.
const WEB_TARGET: &str = "web";

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum LogLevel {
    Error,
    Warn,
    Info,
}

#[derive(Serialize, Deserialize, TS, Clone, Debug)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct LogLine {
    pub id: u64,
    /// Milliseconds since the Unix epoch.
    pub time: i64,
    pub level: LogLevel,
    /// Where it came from: a backend module (`questr::mail`), a library, or `web`.
    pub target: String,
    pub message: String,
    /// Other fields of the event, as `key=value` pairs.
    #[serde(default)]
    pub fields: String,
}

pub struct LogStore {
    path: PathBuf,
    inner: Mutex<Inner>,
}

struct Inner {
    file: Option<File>,
    size: u64,
    recent: VecDeque<LogLine>,
    next_id: u64,
}

static STORE: OnceLock<Arc<LogStore>> = OnceLock::new();

/// Opens the log under `<data_dir>/logs`. Call once, before logging starts.
/// Without a writable data directory the log is kept in memory only.
pub fn init(data_dir: &Path) -> Arc<LogStore> {
    let dir = data_dir.join("logs");
    let path = dir.join("questr.log");
    let recent = read_tail(&path);
    let next_id = recent.back().map(|l| l.id + 1).unwrap_or(1);
    let file = std::fs::create_dir_all(&dir)
        .and_then(|_| OpenOptions::new().create(true).append(true).open(&path))
        .map_err(|e| eprintln!("questr: cannot open {}: {e}", path.display()))
        .ok();
    let size = file
        .as_ref()
        .and_then(|f| f.metadata().ok())
        .map(|m| m.len())
        .unwrap_or(0);
    let store = Arc::new(LogStore {
        path,
        inner: Mutex::new(Inner {
            file,
            size,
            recent,
            next_id,
        }),
    });
    STORE.get_or_init(|| store.clone()).clone()
}

/// Which events go into the log: warnings and errors from anywhere, info
/// lines only from Questr itself. Debug and trace lines never.
pub fn wanted(meta: &Metadata<'_>) -> bool {
    let level = *meta.level();
    level <= Level::WARN || (level == Level::INFO && meta.target().starts_with("questr"))
}

/// The `tracing` layer that writes into the store. Add it with
/// `.with_filter(filter_fn(logs::wanted))`.
pub struct LogLayer;

impl<S: Subscriber> Layer<S> for LogLayer {
    fn on_event(&self, event: &tracing::Event<'_>, _ctx: Context<'_, S>) {
        let Some(store) = STORE.get() else { return };
        let meta = event.metadata();
        let level = match *meta.level() {
            Level::ERROR => LogLevel::Error,
            Level::WARN => LogLevel::Warn,
            _ => LogLevel::Info,
        };
        let mut visitor = FieldVisitor::default();
        event.record(&mut visitor);
        store.push(level, meta.target(), visitor.message, visitor.fields);
    }
}

#[derive(Default)]
struct FieldVisitor {
    message: String,
    fields: String,
}

impl Visit for FieldVisitor {
    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "message" {
            self.message = value.to_string();
        } else {
            self.add(field, format_args!("{value}"));
        }
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            self.message = format!("{value:?}");
        } else {
            self.add(field, format_args!("{value:?}"));
        }
    }
}

impl FieldVisitor {
    fn add(&mut self, field: &Field, value: std::fmt::Arguments<'_>) {
        if !self.fields.is_empty() {
            self.fields.push(' ');
        }
        let _ = write!(self.fields, "{}={value}", field.name());
    }
}

impl LogStore {
    fn push(&self, level: LogLevel, target: &str, message: String, fields: String) {
        // Never log from in here: that would come back into this function.
        let mut inner = match self.inner.lock() {
            Ok(inner) => inner,
            Err(poisoned) => poisoned.into_inner(),
        };
        let line = LogLine {
            id: inner.next_id,
            time: now_ms(),
            level,
            target: target.to_string(),
            message,
            fields,
        };
        inner.next_id += 1;
        if let Ok(mut json) = serde_json::to_string(&line) {
            json.push('\n');
            if inner.size + json.len() as u64 > ROTATE_AT {
                self.rotate(&mut inner);
            }
            if let Some(file) = inner.file.as_mut() {
                match file.write_all(json.as_bytes()) {
                    Ok(()) => inner.size += json.len() as u64,
                    Err(e) => eprintln!("questr: cannot write the log: {e}"),
                }
            }
        }
        if inner.recent.len() == KEEP {
            inner.recent.pop_front();
        }
        inner.recent.push_back(line);
    }

    fn rotate(&self, inner: &mut Inner) {
        inner.file = None;
        for n in (1..ROTATED).rev() {
            let _ = std::fs::rename(rotated(&self.path, n), rotated(&self.path, n + 1));
        }
        let _ = std::fs::rename(&self.path, rotated(&self.path, 1));
        inner.file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .map_err(|e| eprintln!("questr: cannot open {}: {e}", self.path.display()))
            .ok();
        inner.size = 0;
    }

    fn lines(&self) -> Vec<LogLine> {
        let inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        inner.recent.iter().cloned().collect()
    }

    fn clear(&self) {
        let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        inner.recent.clear();
        for n in 1..=ROTATED {
            let _ = std::fs::remove_file(rotated(&self.path, n));
        }
        if let Some(file) = inner.file.as_mut() {
            let _ = file.set_len(0);
        }
        inner.size = 0;
    }

    /// The files, oldest first.
    fn files(&self) -> Vec<PathBuf> {
        let mut files: Vec<PathBuf> = (1..=ROTATED).rev().map(|n| rotated(&self.path, n)).collect();
        files.push(self.path.clone());
        files.into_iter().filter(|p| p.exists()).collect()
    }
}

fn rotated(path: &Path, n: u32) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(format!(".{n}"));
    PathBuf::from(name)
}

/// The last [`KEEP`] lines of the log files, so the Logs page survives a restart.
fn read_tail(path: &Path) -> VecDeque<LogLine> {
    let mut lines = VecDeque::with_capacity(KEEP);
    let mut files: Vec<PathBuf> = (1..=ROTATED).rev().map(|n| rotated(path, n)).collect();
    files.push(path.to_path_buf());
    for file in files {
        let Ok(f) = File::open(&file) else { continue };
        for line in BufReader::new(f).lines().map_while(Result::ok) {
            if let Ok(parsed) = serde_json::from_str::<LogLine>(&line) {
                if lines.len() == KEEP {
                    lines.pop_front();
                }
                lines.push_back(parsed);
            }
        }
    }
    lines
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// `2026-12-09 14:03:12` in UTC.
fn format_time(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let (y, m, d) = civil_from_days(secs.div_euclid(86_400));
    let s = secs.rem_euclid(86_400);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}",
        s / 3600,
        s / 60 % 60,
        s % 60
    )
}

/// One line as text, for the download and for "Copy".
fn format_line(line: &LogLine) -> String {
    let level = match line.level {
        LogLevel::Error => "ERROR",
        LogLevel::Warn => "WARN ",
        LogLevel::Info => "INFO ",
    };
    let mut text = format!(
        "{} UTC {level} {}: {}",
        format_time(line.time),
        line.target,
        line.message
    );
    if !line.fields.is_empty() {
        text.push_str("  ");
        text.push_str(&line.fields);
    }
    // Stack traces span lines; indent them so each entry starts at the margin.
    text.replace('\n', "\n    ")
}

/// When the newest warning or error was logged (ms), for the sidebar.
pub fn last_problem_at() -> Option<i64> {
    let store = STORE.get()?;
    let inner = store.inner.lock().unwrap_or_else(|p| p.into_inner());
    inner
        .recent
        .iter()
        .rev()
        .find(|l| l.level != LogLevel::Info)
        .map(|l| l.time)
}

// ---- API ----

#[derive(Deserialize)]
pub struct LogsQuery {
    /// The least severe level to show; default `info` (everything).
    level: Option<LogLevel>,
}

#[derive(Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct LogsView {
    /// Newest first.
    pub lines: Vec<LogLine>,
    /// Where the log file is, inside the container.
    pub path: String,
}

pub async fn list(Query(query): Query<LogsQuery>) -> Json<LogsView> {
    let level = query.level.unwrap_or(LogLevel::Info);
    let Some(store) = STORE.get() else {
        return Json(LogsView {
            lines: Vec::new(),
            path: String::new(),
        });
    };
    let mut lines: Vec<LogLine> = store.lines().into_iter().filter(|l| l.level <= level).collect();
    lines.reverse();
    Json(LogsView {
        lines,
        path: store.path.display().to_string(),
    })
}

/// All log files as readable text, oldest line first.
pub async fn download() -> ApiResult<impl IntoResponse> {
    let store = STORE
        .get()
        .ok_or_else(|| ApiError::not_found("The log is off."))?;
    let files = store.files();
    let text = tokio::task::spawn_blocking(move || {
        let mut text = String::new();
        for file in files {
            let Ok(f) = File::open(&file) else { continue };
            for line in BufReader::new(f).lines().map_while(Result::ok) {
                if let Ok(parsed) = serde_json::from_str::<LogLine>(&line) {
                    text.push_str(&format_line(&parsed));
                    text.push('\n');
                }
            }
        }
        text
    })
    .await?;
    Ok((
        [
            (header::CONTENT_TYPE, "text/plain; charset=utf-8"),
            (header::CONTENT_DISPOSITION, "attachment; filename=\"questr.log\""),
        ],
        text,
    ))
}

pub async fn clear() -> Json<serde_json::Value> {
    if let Some(store) = STORE.get() {
        store.clear();
    }
    tracing::info!("log cleared from the web UI");
    Json(serde_json::json!({ "ok": true }))
}

#[derive(Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ClientReport {
    pub level: LogLevel,
    pub message: String,
    /// A stack trace or the failed request.
    #[serde(default)]
    pub detail: Option<String>,
    /// The page the user was on.
    #[serde(default)]
    pub page: Option<String>,
}

/// Reports from the web UI per minute; a broken page in a loop must not fill the log.
const CLIENT_PER_MINUTE: u64 = 30;
static CLIENT_WINDOW: AtomicU64 = AtomicU64::new(0);
static CLIENT_COUNT: AtomicU64 = AtomicU64::new(0);

/// A problem the web UI ran into: a crash, a script error or a failed request.
pub async fn report(Json(report): Json<ClientReport>) -> Json<serde_json::Value> {
    let minute = (now_ms() / 60_000) as u64;
    if CLIENT_WINDOW.swap(minute, Ordering::Relaxed) != minute {
        CLIENT_COUNT.store(0, Ordering::Relaxed);
    }
    if CLIENT_COUNT.fetch_add(1, Ordering::Relaxed) >= CLIENT_PER_MINUTE {
        return Json(serde_json::json!({ "ok": false }));
    }
    let message = clip(&report.message, 1000);
    let detail = report
        .detail
        .as_deref()
        .map(|d| clip(d, 4000))
        .unwrap_or_default();
    let page = report.page.as_deref().map(|p| clip(p, 300)).unwrap_or_default();
    match report.level {
        LogLevel::Error => tracing::error!(target: WEB_TARGET, page, detail, "{message}"),
        _ => tracing::warn!(target: WEB_TARGET, page, detail, "{message}"),
    }
    Json(serde_json::json!({ "ok": true }))
}

fn clip(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((i, _)) => format!("{}…", &text[..i]),
        None => text.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_time_in_utc() {
        assert_eq!(format_time(0), "1970-01-01 00:00:00");
        assert_eq!(format_time(1_796_828_592_000), "2026-12-09 15:03:12");
    }

    #[test]
    fn formats_a_line() {
        let store = LogStore {
            path: std::env::temp_dir().join(format!("questr-log-test-{}", std::process::id())),
            inner: Mutex::new(Inner {
                file: None,
                size: 0,
                recent: VecDeque::new(),
                next_id: 1,
            }),
        };
        store.push(LogLevel::Error, "questr::mail", "boom".into(), "job_id=3".into());
        let lines = store.lines();
        assert_eq!(lines.len(), 1);
        assert!(format_line(&lines[0]).ends_with("ERROR questr::mail: boom  job_id=3"));
    }

    #[test]
    fn clips_long_text() {
        assert_eq!(clip("abcdef", 3), "abc…");
        assert_eq!(clip("äbc", 3), "äbc");
    }
}
