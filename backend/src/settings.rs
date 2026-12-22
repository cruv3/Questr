//! Settings, stored in SQLite and changed in the web UI.
//!
//! Resource settings (workers, parallel steps, browser slots) are stored as
//! overrides: `None` means "use the recommended value", which the backend
//! derives from the memory available to the container.

use axum::Json;
use axum::extract::State;
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use ts_rs::TS;

use crate::AppState;
use crate::error::{ApiError, ApiResult};
use crate::system;

const KEY: &str = "app";

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ApprovalMode {
    Automatic,
    Ask,
    Never,
}

#[derive(Serialize, Deserialize, TS, Clone, Debug, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
#[ts(export)]
pub struct Approvals {
    pub score_jobs: ApprovalMode,
    pub write_documents: ApprovalMode,
    /// Reply drafts and drafts of applications by email.
    pub mail_drafts: ApprovalMode,
    pub submit_applications: ApprovalMode,
    /// Jobs that scored at least the minimum score: never (the user clicks
    /// Apply or Apply to all) or ask (cover letter and CV are written ahead
    /// and the job waits on Needs you). Questr never applies by itself: an
    /// application often needs the user, so it starts only on a click.
    /// A stored "automatic" (older versions) is read as ask.
    pub applications: ApprovalMode,
}

impl Default for Approvals {
    fn default() -> Self {
        Self {
            score_jobs: ApprovalMode::Automatic,
            write_documents: ApprovalMode::Automatic,
            mail_drafts: ApprovalMode::Automatic,
            submit_applications: ApprovalMode::Ask,
            applications: ApprovalMode::Never,
        }
    }
}

/// How much work runs at once.
#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Resources {
    pub workers: u32,
    pub parallel_steps: u32,
    pub browser_slots: u32,
}

/// Overrides of the recommended resources. `null` = recommended.
#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
#[ts(export)]
pub struct ResourceOverrides {
    pub workers: Option<u32>,
    pub parallel_steps: Option<u32>,
    pub browser_slots: Option<u32>,
}

/// The job search.
#[derive(Serialize, Deserialize, TS, Clone, Debug, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
#[ts(export)]
pub struct SearchSettings {
    /// Hours between scans of each source; 0 = only when asked.
    pub interval_hours: u32,
    /// Scored jobs from this score on are listed as matches.
    pub min_score: u32,
}

impl Default for SearchSettings {
    fn default() -> Self {
        Self {
            interval_hours: 6,
            min_score: 70,
        }
    }
}

/// Email through the user's mailbox (see `crate::mail`).
#[derive(Serialize, Deserialize, TS, Clone, Debug, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
#[ts(export)]
pub struct MailSettings {
    /// Questr may use the mailbox: check the inbox, write drafts and send
    /// applications by email. Works only with a mailbox connected; turned
    /// on when one is.
    pub enabled: bool,
    /// Minutes between two inbox checks; 0 = only when asked.
    pub interval_minutes: u32,
}

impl Default for MailSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            interval_minutes: 60,
        }
    }
}

#[derive(Serialize, Deserialize, TS, Clone, Debug, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
#[ts(export)]
pub struct Settings {
    pub resources: ResourceOverrides,
    /// A tab waiting for the user may be closed after this many minutes, but
    /// only when another step needs its browser slot.
    pub waiting_tab_minutes: u32,
    pub approvals: Approvals,
    pub search: SearchSettings,
    pub mail: MailSettings,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            resources: ResourceOverrides::default(),
            waiting_tab_minutes: 30,
            approvals: Approvals::default(),
            search: SearchSettings::default(),
            mail: MailSettings::default(),
        }
    }
}

/// What the settings page shows.
#[derive(Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SettingsView {
    pub settings: Settings,
    /// The values in use: overrides where set, otherwise recommended.
    pub effective: Resources,
    pub recommended: Resources,
    #[ts(type = "number")]
    pub memory_limit_bytes: u64,
}

/// Recommended resources for the memory available (see the architecture wiki).
pub fn recommended(memory_bytes: u64) -> Resources {
    const GIB: u64 = 1024 * 1024 * 1024;
    let (workers, browser_slots) = match memory_bytes {
        m if m < 2 * GIB => (1, 1),
        m if m < 4 * GIB => (3, 1),
        m if m < 8 * GIB => (4, 2),
        _ => (6, 3),
    };
    Resources {
        workers,
        parallel_steps: 2,
        browser_slots,
    }
}

pub fn effective(overrides: &ResourceOverrides, recommended: Resources) -> Resources {
    Resources {
        workers: overrides.workers.unwrap_or(recommended.workers),
        parallel_steps: overrides.parallel_steps.unwrap_or(recommended.parallel_steps),
        browser_slots: overrides.browser_slots.unwrap_or(recommended.browser_slots),
    }
}

/// The resources in use right now.
pub async fn resources(db: &SqlitePool) -> anyhow::Result<Resources> {
    let settings = load(db).await?;
    Ok(effective(
        &settings.resources,
        recommended(system::memory_limit_bytes().await),
    ))
}

pub async fn load(db: &SqlitePool) -> anyhow::Result<Settings> {
    let value: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
        .bind(KEY)
        .fetch_optional(db)
        .await?;
    let mut settings = match value {
        // Unknown or missing fields fall back to defaults, so old rows keep working.
        // `mailDrafts` was `gmailDrafts` while mail went through Gmail.
        Some(json) => serde_json::from_str(&json.replace("\"gmailDrafts\"", "\"mailDrafts\""))
            .unwrap_or_else(|err| {
                tracing::warn!("stored settings are invalid, using defaults: {err}");
                Settings::default()
            }),
        None => Settings::default(),
    };
    // Applying on its own is gone: it only starts on a click.
    if settings.approvals.applications == ApprovalMode::Automatic {
        settings.approvals.applications = ApprovalMode::Ask;
    }
    Ok(settings)
}

pub async fn save(db: &SqlitePool, settings: &Settings) -> anyhow::Result<()> {
    sqlx::query("INSERT INTO settings (key, value) VALUES (?, ?) ON CONFLICT (key) DO UPDATE SET value = excluded.value")
        .bind(KEY)
        .bind(serde_json::to_string(settings)?)
        .execute(db)
        .await?;
    Ok(())
}

fn validate(s: &Settings) -> ApiResult<()> {
    fn range(name: &str, value: Option<u32>, min: u32, max: u32) -> ApiResult<()> {
        match value {
            Some(v) if v < min || v > max => Err(ApiError::bad_request(format!(
                "{name} must be between {min} and {max}."
            ))),
            _ => Ok(()),
        }
    }
    range("Workers", s.resources.workers, 1, 16)?;
    range("Parallel steps", s.resources.parallel_steps, 1, 4)?;
    range("Browser slots", s.resources.browser_slots, 1, 8)?;
    range("Waiting tab minutes", Some(s.waiting_tab_minutes), 5, 24 * 60)?;
    range("Search interval", Some(s.search.interval_hours), 0, 7 * 24)?;
    range("Minimum score", Some(s.search.min_score), 0, 100)?;
    if s.approvals.applications == ApprovalMode::Automatic {
        return Err(ApiError::bad_request(
            "Questr does not apply by itself. Choose Off or After approval.",
        ));
    }
    if s.mail.interval_minutes != 0 {
        range("Inbox check interval", Some(s.mail.interval_minutes), 15, 24 * 60)?;
    }
    Ok(())
}

async fn view(settings: Settings) -> SettingsView {
    let memory = system::memory_limit_bytes().await;
    let recommended = recommended(memory);
    SettingsView {
        effective: effective(&settings.resources, recommended),
        recommended,
        memory_limit_bytes: memory,
        settings,
    }
}

pub async fn get(State(app): State<AppState>) -> ApiResult<Json<SettingsView>> {
    Ok(Json(view(load(&app.db).await?).await))
}

pub async fn put(
    State(app): State<AppState>,
    Json(settings): Json<Settings>,
) -> ApiResult<Json<SettingsView>> {
    validate(&settings)?;
    save(&app.db, &settings).await?;
    app.scanner.wake();
    Ok(Json(view(settings).await))
}

const PAUSED_KEY: &str = "paused";

/// Keep the reason in the pause row so a restart preserves the queue and
/// a manual stop or resume replaces the entire state in a single write.
#[derive(Debug, PartialEq, Eq)]
pub enum Pause {
    Running,
    Manual,
    UsageLimit(String),
}

pub async fn pause(db: &SqlitePool) -> anyhow::Result<Pause> {
    let value: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
        .bind(PAUSED_KEY)
        .fetch_optional(db)
        .await?;
    Ok(match value.as_deref() {
        Some("true") => Pause::Manual,
        Some(v) if v.starts_with("limit:") => Pause::UsageLimit(v[6..].to_string()),
        _ => Pause::Running,
    })
}

pub async fn paused(db: &SqlitePool) -> anyhow::Result<bool> {
    Ok(pause(db).await? != Pause::Running)
}

/// Concurrent workers can hit the same limit. Keep the first message and
/// never override an explicit stop.
pub async fn pause_for_limit(db: &SqlitePool, message: &str) -> anyhow::Result<bool> {
    let result = sqlx::query(
        "INSERT INTO settings (key, value) VALUES (?, ?)
         ON CONFLICT (key) DO UPDATE SET value = excluded.value WHERE settings.value = 'false'",
    )
    .bind(PAUSED_KEY)
    .bind(format!(
        "limit:{}",
        message.chars().take(1000).collect::<String>()
    ))
    .execute(db)
    .await?;
    Ok(result.rows_affected() > 0)
}

pub async fn set_paused(db: &SqlitePool, paused: bool) -> anyhow::Result<()> {
    sqlx::query(
        "INSERT INTO settings (key, value) VALUES (?, ?) ON CONFLICT (key) DO UPDATE SET value = excluded.value",
    )
    .bind(PAUSED_KEY)
    .bind(if paused { "true" } else { "false" })
    .execute(db)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIB: u64 = 1024 * 1024 * 1024;

    #[test]
    fn recommended_follows_memory() {
        assert_eq!(recommended(GIB).workers, 1);
        assert_eq!(
            recommended(3 * GIB),
            Resources {
                workers: 3,
                parallel_steps: 2,
                browser_slots: 1
            }
        );
        assert_eq!(recommended(6 * GIB).browser_slots, 2);
        assert_eq!(recommended(32 * GIB).workers, 6);
    }

    #[test]
    fn overrides_win_over_recommended() {
        let rec = recommended(3 * GIB);
        let overrides = ResourceOverrides {
            workers: Some(5),
            ..Default::default()
        };
        let eff = effective(&overrides, rec);
        assert_eq!(eff.workers, 5);
        assert_eq!(eff.browser_slots, rec.browser_slots);
    }

    #[test]
    fn missing_fields_use_defaults() {
        let s: Settings = serde_json::from_str(r#"{ "waitingTabMinutes": 45 }"#).unwrap();
        assert_eq!(s.waiting_tab_minutes, 45);
        assert_eq!(s.resources, ResourceOverrides::default());
        assert_eq!(s.approvals.submit_applications, ApprovalMode::Ask);
    }
}
