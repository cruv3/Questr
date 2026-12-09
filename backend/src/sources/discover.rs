//! Finding new job sites: a `discover` task (skill `find-sources`) looks
//! for job boards that fit the user's field, places and languages, checks
//! that they list fitting jobs, and suggests them. The Sources page shows
//! the suggestions; the user adds one (Questr learns it like any address,
//! or uses its preset) or dismisses it. A site is suggested only once.

use axum::Json;
use axum::extract::{Path, State};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{FromRow, SqlitePool};
use ts_rs::TS;

use super::tasks::{self, TaskKind, TaskRow, TaskView};
use super::{SOURCE_SELECT, SourceRow, add_source, load_plan, presets};
use crate::AppState;
use crate::db::now;
use crate::error::{ApiError, ApiResult};
use crate::events::Event;
use crate::mcp::{empty_schema, parse_args, schema_of, tool_text};

/// Sites one task may suggest.
const MAX_SUGGESTIONS: usize = 8;

#[derive(Serialize, TS, FromRow, Clone, Debug)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SuggestionView {
    pub id: i64,
    pub name: String,
    pub url: String,
    pub reason: String,
}

pub async fn open_suggestions(db: &SqlitePool) -> anyhow::Result<Vec<SuggestionView>> {
    Ok(sqlx::query_as(
        "SELECT id, name, url, reason FROM source_suggestions WHERE status = 'open' ORDER BY id",
    )
    .fetch_all(db)
    .await?)
}

/// The newest discover task.
pub async fn latest_task(db: &SqlitePool) -> anyhow::Result<Option<TaskView>> {
    let row: Option<TaskRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{} WHERE kind = 'discover' ORDER BY id DESC LIMIT 1",
        tasks::TASK_SELECT
    )))
    .fetch_optional(db)
    .await?;
    Ok(row.and_then(TaskRow::view))
}

/// "stepstone.de" for "https://www.stepstone.de/jobs".
pub fn host_of(url: &str) -> Option<String> {
    let host = reqwest::Url::parse(url.trim())
        .ok()?
        .host_str()?
        .to_ascii_lowercase();
    Some(host.strip_prefix("www.").unwrap_or(&host).to_string())
}

/// Hosts the user has or was offered: sources, presets, suggestions.
async fn known_hosts(db: &SqlitePool) -> anyhow::Result<Vec<String>> {
    let sources: Vec<SourceRow> = sqlx::query_as(sqlx::AssertSqlSafe(SOURCE_SELECT.to_string()))
        .fetch_all(db)
        .await?;
    let mut hosts: Vec<String> = sources.iter().filter_map(|s| host_of(&s.url)).collect();
    for p in presets::all() {
        hosts.extend(host_of(p.url));
        hosts.extend(p.hosts.iter().map(|h| h.to_string()));
    }
    let suggested: Vec<String> = sqlx::query_scalar("SELECT host FROM source_suggestions")
        .fetch_all(db)
        .await?;
    hosts.extend(suggested);
    hosts.sort();
    hosts.dedup();
    Ok(hosts)
}

/// Whether `host` is one of `known` or a subdomain of one.
fn is_known(host: &str, known: &[String]) -> bool {
    known
        .iter()
        .any(|k| host == k || host.ends_with(&format!(".{k}")) || k.ends_with(&format!(".{host}")))
}

// ---------------------------------------------------------------- the task

pub async fn prompt(db: &SqlitePool) -> anyhow::Result<String> {
    let plan = load_plan(db).await?;
    let (y, m, d) = crate::db::today();
    Ok(format!(
        "Find job sites worth adding as sources for this user, check them, and suggest the best with suggest_sources (at most {MAX_SUGGESTIONS}).\n\nThe search plan:\n{}\n\nSites the user has, was offered or dismissed (do not suggest them): {}\n\nToday is {y}-{m:02}-{d:02}.",
        serde_json::to_string_pretty(&plan)?,
        known_hosts(db).await?.join(", ")
    ))
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SuggestedSite {
    /// The site's name as people know it.
    name: String,
    /// The address of its job search (or its job list), https.
    url: String,
    /// Why it fits the user, one short sentence in English: what jobs it
    /// has and what you saw when you checked it.
    reason: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SuggestArgs {
    /// The sites, best first. An empty list when none is worth it.
    sites: Vec<SuggestedSite>,
}

pub fn tools() -> Vec<Value> {
    vec![
        json!({
            "name": "get_profile",
            "description": "The user's profile: master CV and preferences (field, places, languages, what they never want).",
            "inputSchema": empty_schema(),
        }),
        json!({
            "name": "suggest_sources",
            "description": format!("Suggest job sites to the user, best first, at most {MAX_SUGGESTIONS}. Questr drops ones the user has or was offered. Call it once at the end, also with an empty list."),
            "inputSchema": schema_of::<SuggestArgs>(),
        }),
    ]
}

pub async fn call(app: &AppState, task_id: i64, name: &str, args: Value) -> anyhow::Result<Value> {
    match name {
        "get_profile" => {
            let p = crate::profile::load(&app.db).await?;
            Ok(tool_text(
                serde_json::to_string_pretty(&json!({
                    "masterCv": p.master_cv,
                    "preferences": p.preferences,
                    "address": p.address,
                }))?,
                false,
            ))
        }
        "suggest_sources" => suggest(app, task_id, args).await,
        _ => Ok(tool_text(format!("Unknown tool: {name}"), true)),
    }
}

async fn suggest(app: &AppState, task_id: i64, args: Value) -> anyhow::Result<Value> {
    let a: SuggestArgs = match parse_args(args) {
        Ok(a) => a,
        Err(e) => return Ok(e),
    };
    let before: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM source_suggestions WHERE task_id = ?")
        .bind(task_id)
        .fetch_one(&app.db)
        .await?;
    if before as usize + a.sites.len() > MAX_SUGGESTIONS {
        return Ok(tool_text(
            format!("At most {MAX_SUGGESTIONS} sites in all; {before} saved already. Send only the best."),
            true,
        ));
    }
    let mut known = known_hosts(&app.db).await?;
    let (mut saved, mut problems) = (0, Vec::new());
    for site in &a.sites {
        let url = site.url.trim();
        let Some(host) = host_of(url).filter(|_| url.starts_with("https://") || url.starts_with("http://"))
        else {
            problems.push(format!("{}: not a web address", site.url));
            continue;
        };
        if site.name.trim().is_empty() || site.reason.trim().is_empty() {
            problems.push(format!("{url}: name and reason are needed"));
            continue;
        }
        if is_known(&host, &known) {
            problems.push(format!("{url}: the user has or was offered it already"));
            continue;
        }
        sqlx::query(
            "INSERT INTO source_suggestions (task_id, name, url, host, reason, status, created_at)
             VALUES (?, ?, ?, ?, ?, 'open', ?)",
        )
        .bind(task_id)
        .bind(site.name.trim())
        .bind(url)
        .bind(&host)
        .bind(site.reason.trim())
        .bind(now())
        .execute(&app.db)
        .await?;
        known.push(host);
        saved += 1;
    }
    let total = before + saved;
    sqlx::query("UPDATE tasks SET result = ? WHERE id = ?")
        .bind(match total {
            0 => "No new sites".to_string(),
            1 => "1 site suggested".to_string(),
            n => format!("{n} sites suggested"),
        })
        .bind(task_id)
        .execute(&app.db)
        .await?;
    app.events.send(Event::SourcesChanged);
    let mut text = format!("Saved {saved} suggestions.");
    if problems.is_empty() {
        text.push_str(" End now with a one-line summary.");
        Ok(tool_text(text, false))
    } else {
        text.push_str(&format!(" Not saved:\n- {}", problems.join("\n- ")));
        Ok(tool_text(text, false))
    }
}

/// A finished task that never called `suggest_sources` failed.
pub async fn finish(
    db: &SqlitePool,
    row: &TaskRow,
    status: &mut &'static str,
    error: &mut Option<String>,
) -> anyhow::Result<()> {
    let result = tasks::task(db, row.id).await?.and_then(|t| t.result);
    if *status == "done" && result.is_none() {
        *status = "failed";
        *error = Some("The agent ended without suggesting sites.".into());
    }
    Ok(())
}

// ---------------------------------------------------------------- API

/// Starts a search for new job sites.
pub async fn start(State(app): State<AppState>) -> ApiResult<Json<Value>> {
    if crate::settings::paused(&app.db).await? {
        return Err(ApiError::bad_request(
            "Questr is paused. Resume it on the Activity page first.",
        ));
    }
    if load_plan(&app.db).await?.terms.is_empty() {
        return Err(ApiError::bad_request(
            "Add search terms first, so Questr knows what to look for.",
        ));
    }
    if latest_task(&app.db)
        .await?
        .is_some_and(|t| t.status == "queued" || t.status == "running")
    {
        return Err(ApiError::bad_request("Questr is already looking for job sites."));
    }
    tasks::create(&app.db, TaskKind::Discover, None, None).await?;
    app.scanner.wake();
    app.events.send(Event::SourcesChanged);
    Ok(Json(json!({ "ok": true })))
}

async fn suggestion(db: &SqlitePool, id: i64) -> ApiResult<(String, String)> {
    sqlx::query_as("SELECT url, status FROM source_suggestions WHERE id = ?")
        .bind(id)
        .fetch_optional(db)
        .await?
        .ok_or_else(|| ApiError::not_found("No such suggestion."))
}

/// Adds a suggested site as a source.
pub async fn add(State(app): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let (url, _) = suggestion(&app.db, id).await?;
    let (source_id, duplicate) = add_source(&app, None, Some(&url))
        .await
        .map_err(ApiError::bad_request)?;
    sqlx::query("UPDATE source_suggestions SET status = 'added' WHERE id = ?")
        .bind(id)
        .execute(&app.db)
        .await?;
    app.events.send(Event::SourcesChanged);
    Ok(Json(json!({ "id": source_id, "duplicate": duplicate })))
}

pub async fn dismiss(State(app): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    suggestion(&app.db, id).await?;
    sqlx::query("UPDATE source_suggestions SET status = 'dismissed' WHERE id = ?")
        .bind(id)
        .execute(&app.db)
        .await?;
    app.events.send(Event::SourcesChanged);
    Ok(Json(json!({ "ok": true })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_compare_with_subdomains() {
        assert_eq!(
            host_of("https://www.StepStone.de/jobs").as_deref(),
            Some("stepstone.de")
        );
        let known = vec!["stepstone.de".to_string(), "jobs.workable.com".to_string()];
        assert!(is_known("stepstone.de", &known));
        assert!(is_known("karriere.stepstone.de", &known));
        assert!(is_known("workable.com", &known));
        assert!(!is_known("get-in-it.de", &known));
    }
}
