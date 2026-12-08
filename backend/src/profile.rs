//! The user's profile: contact data, master CV, preferences and writing
//! style. Agents read it through Questr's MCP server.

use axum::Json;
use axum::extract::State;
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use ts_rs::TS;

use crate::AppState;
use crate::db::now;
use crate::error::ApiResult;
use crate::events::Event;

#[derive(Serialize, Deserialize, TS, Clone, Debug, Default, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
#[ts(export)]
pub struct Profile {
    pub name: String,
    pub email: String,
    pub phone: String,
    /// City or full postal address.
    pub address: String,
    /// Website, LinkedIn, GitHub, one per line.
    pub links: String,
    /// The master CV as plain text or Markdown: every job, degree and skill.
    pub master_cv: String,
    /// What the user looks for: roles, places, remote, salary, exclusions.
    pub preferences: String,
    /// How documents should sound, for example "short, not too formal".
    pub writing_style: String,
}

impl Profile {
    pub fn is_empty(&self) -> bool {
        self.name.trim().is_empty() && self.master_cv.trim().is_empty()
    }
}

pub async fn load(db: &SqlitePool) -> anyhow::Result<Profile> {
    let data: Option<String> = sqlx::query_scalar("SELECT data FROM profile WHERE id = 1")
        .fetch_optional(db)
        .await?;
    Ok(data
        .and_then(|json| serde_json::from_str(&json).ok())
        .unwrap_or_default())
}

pub async fn save(db: &SqlitePool, profile: &Profile) -> anyhow::Result<()> {
    sqlx::query(
        "INSERT INTO profile (id, data, updated_at) VALUES (1, ?, ?)
         ON CONFLICT (id) DO UPDATE SET data = excluded.data, updated_at = excluded.updated_at",
    )
    .bind(serde_json::to_string(profile)?)
    .bind(now())
    .execute(db)
    .await?;
    Ok(())
}

pub async fn get(State(app): State<AppState>) -> ApiResult<Json<Profile>> {
    Ok(Json(load(&app.db).await?))
}

pub async fn put(State(app): State<AppState>, Json(profile): Json<Profile>) -> ApiResult<Json<Profile>> {
    save(&app.db, &profile).await?;
    app.events.send(Event::ProfileChanged);
    Ok(Json(profile))
}
