//! Job search: the search plan (what to look for and where), the sources
//! (job sites), scans, and the agent tasks around them.
//!
//! - A source with a recipe is read by the backend itself (`recipe.rs`).
//!   Questr knows some sites already (`presets.rs`); any other address is
//!   learned by an agent, and the recipe counts only once Questr has run it
//!   and found listings.
//! - The web search source is an agent that searches the web on each scan.
//! - Job alerts by email are read during each inbox check (`alerts.rs`).
//! - New listings wait as status `new` until a triage task sorts them: the
//!   ones worth a closer look go into the pipeline, the rest are skipped.
//!
//! The scheduler is in `scanner.rs`, the agent tasks in `tasks.rs`.

pub mod alerts;
pub mod bundesagentur;
pub mod discover;
pub mod himalayas;
pub mod presets;
pub mod recipe;
pub mod scanner;
pub mod tasks;
pub mod terms;

use axum::Json;
use axum::extract::{Path, State};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{FromRow, SqlitePool};
use ts_rs::TS;

use crate::AppState;
use crate::db::now;
use crate::error::{ApiError, ApiResult};
use crate::events::Event;
use crate::jobs::LogEntry;
use presets::PresetView;
use recipe::{Listing, Recipe};

/// Fill posting text from public source APIs before asking an agent to open a
/// page that may require a login or block automated browsers.
pub async fn fill_known_job_details(db: &SqlitePool, job_id: i64) -> anyhow::Result<()> {
    bundesagentur::fill_details(db, job_id).await?;
    himalayas::fill_details(db, job_id).await?;
    Ok(())
}

pub const MAX_TERMS: usize = 6;
pub const MAX_PLACES: usize = 3;

// ---------------------------------------------------------------- types

/// What to search for, on every source.
#[derive(Serialize, Deserialize, TS, JsonSchema, Clone, Debug, Default, PartialEq, Eq)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
#[ts(export)]
pub struct SearchPlan {
    /// Job titles or short keywords, each its own search, as postings in the
    /// target country write them ("Rust Entwickler", "Backend Engineer").
    /// Specific titles work better than single generic words. Up to 6.
    pub terms: Vec<String>,
    /// Where to search, up to 3: for example a city with a radius and
    /// "remote".
    pub places: Vec<Place>,
    /// Words that drop a listing when its title or company contains them,
    /// for example "Praktikum" or "Werkstudent".
    pub exclude: Vec<String>,
}

#[derive(Serialize, Deserialize, TS, JsonSchema, Clone, Debug, PartialEq, Eq)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
#[ts(export)]
pub struct Place {
    /// A city or region as job sites write it ("Dresden"). Empty for remote.
    pub location: String,
    /// Kilometres around the location.
    pub radius_km: u32,
    /// Remote work from anywhere in the country.
    pub remote: bool,
}

impl Default for Place {
    fn default() -> Self {
        Self {
            location: String::new(),
            radius_km: 30,
            remote: false,
        }
    }
}

impl SearchPlan {
    pub fn validate(&mut self) -> Result<(), String> {
        let clean = |list: &mut Vec<String>| {
            for item in list.iter_mut() {
                *item = item.trim().to_string();
            }
            list.retain(|t| !t.is_empty());
            list.dedup();
        };
        clean(&mut self.terms);
        clean(&mut self.exclude);
        if self.terms.len() > MAX_TERMS {
            return Err(format!("At most {MAX_TERMS} search terms."));
        }
        if self.terms.iter().any(|t| t.chars().count() > 80) {
            return Err("A search term has at most 80 characters.".into());
        }
        for place in &mut self.places {
            place.location = place.location.trim().to_string();
            place.radius_km = place.radius_km.min(200);
        }
        self.places.retain(|p| p.remote || !p.location.is_empty());
        if self.places.len() > MAX_PLACES {
            return Err(format!("At most {MAX_PLACES} places."));
        }
        if self.exclude.len() > 30 {
            return Err("At most 30 exclusions.".into());
        }
        Ok(())
    }

    /// Every search a source with a query runs: each term in each place.
    pub fn searches(&self) -> Vec<recipe::Search> {
        let places = if self.places.is_empty() {
            vec![Place::default()]
        } else {
            self.places.clone()
        };
        let mut out = Vec::new();
        for place in &places {
            for term in &self.terms {
                out.push(recipe::Search {
                    query: term.clone(),
                    location: if place.remote {
                        String::new()
                    } else {
                        place.location.clone()
                    },
                    radius_km: place.radius_km,
                    remote: place.remote,
                });
            }
        }
        out
    }
}

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum SourceKind {
    /// Questr reads the site with a recipe.
    Recipe,
    /// An agent searches the web on every scan.
    WebSearch,
    /// An agent searches the site in Questr's Chrome, with the user's
    /// login (LinkedIn, Xing, or any site that needs a browser).
    Browser,
    /// Job alert mails in the user's mailbox, read during each inbox check
    /// (see `alerts.rs`).
    Email,
}

impl SourceKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Recipe => "recipe",
            Self::WebSearch => "web_search",
            Self::Browser => "browser",
            Self::Email => "email",
        }
    }
    pub fn parse(s: &str) -> Self {
        match s {
            "web_search" => Self::WebSearch,
            "browser" => Self::Browser,
            "email" => Self::Email,
            _ => Self::Recipe,
        }
    }
    /// Sources an agent reads on every scan (no recipe).
    pub fn is_agent(self) -> bool {
        matches!(self, Self::WebSearch | Self::Browser)
    }
}

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum SourceStatus {
    /// An agent is finding out how to read the site.
    Learning,
    Active,
    /// Learning failed; `statusDetail` says why.
    Failed,
}

impl SourceStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Learning => "learning",
            Self::Active => "active",
            Self::Failed => "failed",
        }
    }
    pub fn parse(s: &str) -> Self {
        match s {
            "learning" => Self::Learning,
            "failed" => Self::Failed,
            _ => Self::Active,
        }
    }
}

#[derive(Serialize, TS, FromRow, Clone, Debug)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ScanView {
    pub id: i64,
    pub status: String,
    pub searches: i64,
    pub found: i64,
    pub new: i64,
    pub error: Option<String>,
    pub started_at: i64,
    pub finished_at: Option<i64>,
    /// Of the new jobs, how many triage kept; none while some still wait
    /// for triage.
    #[sqlx(skip)]
    pub kept: Option<i64>,
}

#[derive(Serialize, TS, Clone, Debug)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SourceView {
    pub id: i64,
    pub name: String,
    pub url: String,
    pub kind: SourceKind,
    pub status: SourceStatus,
    pub status_detail: Option<String>,
    /// A page of the site that shows a check (a captcha) only the user can
    /// pass in Questr's browser.
    pub check_url: Option<String>,
    pub enabled: bool,
    /// What the recipe's author noted about the site.
    pub notes: Option<String>,
    /// How the site is read, in a few words ("JSON API", "HTML page").
    pub method: Option<String>,
    pub interval_hours: Option<i64>,
    pub next_scan_at: Option<i64>,
    pub last_scan: Option<ScanView>,
    /// Jobs that came from this source.
    pub jobs: i64,
    /// The newest agent task of this source (learning or web search).
    pub task: Option<tasks::TaskView>,
}

#[derive(Serialize, TS, Clone, Debug)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SourcesView {
    pub plan: SearchPlan,
    pub sources: Vec<SourceView>,
    /// Known sites that are not added yet.
    pub presets: Vec<PresetView>,
    /// Triage tasks, running and recent.
    pub triage: Vec<tasks::TaskView>,
    /// Listings that wait for triage.
    pub waiting: i64,
    /// Hours between scans; 0 = only when asked.
    pub interval_hours: u32,
    pub min_score: u32,
    /// A scan is running right now.
    pub scanning: bool,
    /// Job sites an agent suggested, not added or dismissed yet.
    pub suggestions: Vec<discover::SuggestionView>,
    /// The newest search for new job sites.
    pub discover: Option<tasks::TaskView>,
}

// ---------------------------------------------------------------- rows

#[derive(FromRow, Clone)]
pub struct SourceRow {
    pub id: i64,
    pub name: String,
    pub url: String,
    pub kind: String,
    pub recipe: Option<String>,
    pub status: String,
    pub status_detail: Option<String>,
    pub check_url: Option<String>,
    pub enabled: bool,
    pub interval_hours: Option<i64>,
    pub next_scan_at: Option<i64>,
}

impl SourceRow {
    pub fn kind(&self) -> SourceKind {
        SourceKind::parse(&self.kind)
    }
    pub fn recipe(&self) -> Option<Recipe> {
        self.recipe.as_deref().and_then(|r| serde_json::from_str(r).ok())
    }
}

pub const SOURCE_SELECT: &str =
    "SELECT id, name, url, kind, recipe, status, status_detail, check_url, enabled,
    interval_hours, next_scan_at FROM sources";

pub async fn source(db: &SqlitePool, id: i64) -> anyhow::Result<Option<SourceRow>> {
    Ok(
        sqlx::query_as(sqlx::AssertSqlSafe(format!("{SOURCE_SELECT} WHERE id = ?")))
            .bind(id)
            .fetch_optional(db)
            .await?,
    )
}

pub async fn load_plan(db: &SqlitePool) -> anyhow::Result<SearchPlan> {
    let data: Option<String> = sqlx::query_scalar("SELECT data FROM search_plan WHERE id = 1")
        .fetch_optional(db)
        .await?;
    Ok(data
        .and_then(|json| serde_json::from_str(&json).ok())
        .unwrap_or_default())
}

pub async fn save_plan(db: &SqlitePool, plan: &SearchPlan) -> anyhow::Result<()> {
    sqlx::query(
        "INSERT INTO search_plan (id, data, updated_at) VALUES (1, ?, ?)
         ON CONFLICT (id) DO UPDATE SET data = excluded.data, updated_at = excluded.updated_at",
    )
    .bind(serde_json::to_string(plan)?)
    .bind(now())
    .execute(db)
    .await?;
    Ok(())
}

async fn last_scan(db: &SqlitePool, source_id: i64) -> anyhow::Result<Option<ScanView>> {
    let scan: Option<ScanView> = sqlx::query_as(
        "SELECT id, status, searches, found, new, error, started_at, finished_at FROM scans
         WHERE source_id = ? ORDER BY id DESC LIMIT 1",
    )
    .bind(source_id)
    .fetch_optional(db)
    .await?;
    let Some(mut scan) = scan else {
        return Ok(None);
    };
    if scan.status != "running" && scan.new > 0 {
        // The scan's new jobs: this source's, created while it ran.
        let (waiting, kept): (i64, i64) = sqlx::query_as(
            "SELECT COALESCE(SUM(status IN ('new', 'triaging')), 0), COALESCE(SUM(status NOT IN ('new', 'triaging', 'skipped')), 0)
             FROM jobs WHERE source_id = ? AND created_at >= ? AND created_at <= ?",
        )
        .bind(source_id)
        .bind(scan.started_at)
        .bind(scan.finished_at.unwrap_or_else(now))
        .fetch_one(db)
        .await?;
        scan.kept = (waiting == 0).then_some(kept);
    }
    Ok(Some(scan))
}

pub async fn source_views(db: &SqlitePool) -> anyhow::Result<Vec<SourceView>> {
    let mail_on = crate::mail::is_on(db).await?;
    let rows: Vec<SourceRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!("{SOURCE_SELECT} ORDER BY id")))
        .fetch_all(db)
        .await?;
    let mut out = Vec::new();
    for row in rows {
        let jobs: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM jobs WHERE source_id = ? AND status NOT IN ('new', 'triaging')",
        )
        .bind(row.id)
        .fetch_one(db)
        .await?;
        let recipe = row.recipe();
        out.push(SourceView {
            id: row.id,
            kind: row.kind(),
            status: SourceStatus::parse(&row.status),
            status_detail: if row.kind() == SourceKind::Email && !mail_on {
                Some(
                    "Connect your mailbox below and turn it on: job alerts are read during the inbox check."
                        .into(),
                )
            } else {
                row.status_detail.clone()
            },
            check_url: row.check_url.clone(),
            enabled: row.enabled,
            notes: recipe.as_ref().map(|r| r.notes.clone()).filter(|n| !n.is_empty()),
            method: recipe
                .as_ref()
                .map(|r| {
                    let what = match r.format {
                        recipe::Format::Json => "JSON API",
                        recipe::Format::Html => "HTML page",
                    };
                    if r.is_feed() {
                        format!("{what}, feed")
                    } else {
                        what.to_string()
                    }
                })
                .or_else(|| match row.kind() {
                    SourceKind::Browser => Some("agent in the browser, with your login".to_string()),
                    SourceKind::Email => Some("read during the inbox check".to_string()),
                    _ => None,
                }),
            interval_hours: row.interval_hours,
            next_scan_at: row.next_scan_at,
            last_scan: last_scan(db, row.id).await?,
            jobs,
            task: tasks::latest_for_source(db, row.id).await?,
            name: row.name,
            url: row.url,
        });
    }
    Ok(out)
}

// ---------------------------------------------------------------- listings

/// What happened to one listing a source returned.
#[derive(Debug, PartialEq, Eq)]
pub enum Recorded {
    New(i64),
    Known,
    Excluded,
}

/// Stores a listing as a new job waiting for triage, unless it is known
/// (same link, same id on the same site, or same company, title and place)
/// or excluded by the plan.
pub async fn record_listing(
    db: &SqlitePool,
    source_id: i64,
    listing: &Listing,
    plan: &SearchPlan,
) -> anyhow::Result<Recorded> {
    if excluded(plan, listing) {
        return Ok(Recorded::Excluded);
    }
    if is_known(db, source_id, listing).await? {
        return Ok(Recorded::Known);
    }
    let key = dedup_key(
        listing.company.as_deref(),
        &listing.title,
        listing.location.as_deref(),
    );
    // Triage and the job list see whether remote work is possible.
    let location = match (&listing.location, listing.remote) {
        (Some(place), Some(true)) => Some(format!("{place} (remote possible)")),
        (None, Some(true)) => Some("Remote possible".to_string()),
        (place, _) => place.clone(),
    };
    let t = now();
    let id: Option<i64> = sqlx::query_scalar(
        "INSERT OR IGNORE INTO jobs (url, title, company, location, description, status, source_id,
             external_id, dedup_key, posted_at, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, 'new', ?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(&listing.url)
    .bind(&listing.title)
    .bind(&listing.company)
    .bind(&location)
    .bind(&listing.description)
    .bind(source_id)
    .bind(&listing.external_id)
    .bind(&key)
    .bind(&listing.posted)
    .bind(t)
    .bind(t)
    .fetch_optional(db)
    .await?;
    Ok(id.map_or(Recorded::Known, Recorded::New))
}

/// Whether Questr has this listing already: the same address, the same id
/// on the same source, or the same job (company, title, place) elsewhere.
pub async fn is_known(db: &SqlitePool, source_id: i64, listing: &Listing) -> anyhow::Result<bool> {
    let known: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM jobs WHERE url = ?)")
        .bind(&listing.url)
        .fetch_one(db)
        .await?;
    if known {
        return Ok(true);
    }
    if let Some(id) = &listing.external_id {
        let known: bool =
            sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM jobs WHERE source_id = ? AND external_id = ?)")
                .bind(source_id)
                .bind(id)
                .fetch_one(db)
                .await?;
        if known {
            return Ok(true);
        }
    }
    let Some(key) = dedup_key(
        listing.company.as_deref(),
        &listing.title,
        listing.location.as_deref(),
    ) else {
        return Ok(false);
    };
    Ok(
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM jobs WHERE dedup_key = ?)")
            .bind(key)
            .fetch_one(db)
            .await?,
    )
}

pub fn excluded(plan: &SearchPlan, listing: &Listing) -> bool {
    let text = format!(
        "{} {}",
        listing.title.to_lowercase(),
        listing.company.as_deref().unwrap_or("").to_lowercase()
    );
    plan.exclude
        .iter()
        .any(|word| !word.trim().is_empty() && text.contains(&word.trim().to_lowercase()))
}

/// For a feed without search: whether a listing fits one of the terms. The
/// whole term in the title, or every word of it in the title or text.
pub fn matches_terms(plan: &SearchPlan, listing: &Listing) -> bool {
    if plan.terms.is_empty() {
        return true;
    }
    let title = listing.title.to_lowercase();
    let all = format!(
        "{title} {}",
        listing.description.as_deref().unwrap_or("").to_lowercase()
    );
    plan.terms.iter().any(|term| {
        let term = term.to_lowercase();
        title.contains(&term)
            || term
                .split_whitespace()
                .filter(|w| w.chars().count() >= 2)
                .all(|w| all.contains(w))
    })
}

/// A company name without legal form and punctuation, for comparing.
pub fn company_key(company: &str) -> Option<String> {
    Some(normalize(company, true)).filter(|c| !c.is_empty())
}

/// Company, title and place, normalised: the same job on two sites gives
/// the same key. `None` without company or title.
pub fn dedup_key(company: Option<&str>, title: &str, location: Option<&str>) -> Option<String> {
    let company = normalize(company?, true);
    let title = normalize(title, false);
    if company.is_empty() || title.is_empty() {
        return None;
    }
    let place = location
        .map(|l| normalize(l.split([',', '(', '/']).next().unwrap_or(""), false))
        .unwrap_or_default();
    Some(format!("{company}|{title}|{place}"))
}

fn normalize(text: &str, company: bool) -> String {
    let lower = text.to_lowercase();
    // Gender tags: (m/w/d), (w/m/d), (all genders), m/f/d …
    let mut cleaned = String::new();
    let mut depth = 0;
    for c in lower.chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = (depth - 1).max(0),
            _ if depth == 0 => cleaned.push(if c.is_alphanumeric() { c } else { ' ' }),
            _ => {}
        }
    }
    const NOISE: &[&str] = &[
        "m", "w", "d", "f", "x", "mwd", "wmd", "gn", "divers", "all", "genders",
    ];
    const LEGAL: &[&str] = &[
        "gmbh", "ag", "se", "kg", "co", "mbh", "ug", "e", "v", "ev", "inc", "ltd", "llc", "gbr", "ohg",
    ];
    cleaned
        .split_whitespace()
        .filter(|w| !NOISE.contains(w) && !(company && LEGAL.contains(w)))
        .collect::<Vec<_>>()
        .join(" ")
}

// ---------------------------------------------------------------- API

pub async fn view(app: &AppState) -> anyhow::Result<SourcesView> {
    let db = &app.db;
    let sources = source_views(db).await?;
    let presets = presets::all()
        .iter()
        .filter(|p| !sources.iter().any(|s| s.url == p.url))
        .map(|p| p.view())
        .collect();
    let waiting: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM jobs WHERE status IN ('new', 'triaging')")
        .fetch_one(db)
        .await?;
    let settings = crate::settings::load(db).await?;
    Ok(SourcesView {
        plan: load_plan(db).await?,
        sources,
        presets,
        triage: tasks::triage_views(db).await?,
        waiting,
        interval_hours: settings.search.interval_hours,
        min_score: settings.search.min_score,
        scanning: app.scanner.is_scanning(),
        suggestions: discover::open_suggestions(db).await?,
        discover: discover::latest_task(db).await?,
    })
}

pub async fn get(State(app): State<AppState>) -> ApiResult<Json<SourcesView>> {
    Ok(Json(view(&app).await?))
}

pub async fn put_plan(
    State(app): State<AppState>,
    Json(mut plan): Json<SearchPlan>,
) -> ApiResult<Json<SearchPlan>> {
    plan.validate().map_err(ApiError::bad_request)?;
    let old = load_plan(&app.db).await?;
    save_plan(&app.db, &plan).await?;
    relearn_for_places(&app, &old, &plan).await?;
    app.events.send(Event::SourcesChanged);
    Ok(Json(plan))
}

/// The places a search runs in, as far as a recipe can depend on them:
/// city and radius, lower case, sorted. Remote searches need no place.
fn fixed_places(places: &[Place]) -> Vec<(String, u32)> {
    let mut out: Vec<(String, u32)> = places
        .iter()
        .filter(|p| !p.remote)
        .map(|p| (p.location.trim().to_lowercase(), p.radius_km))
        .collect();
    out.sort();
    out.dedup();
    out
}

/// Whether a learned recipe has to be learned again for `places`: it was
/// made for other places and cannot take a place as a parameter (it holds
/// coordinates or an id of the old city, or no place at all).
fn needs_relearn(url: &str, recipe: &Recipe, learned: Option<&str>, places: &[Place]) -> bool {
    if presets::for_address(url).is_some() {
        return false;
    }
    let takes_place = recipe.url.contains("{location}")
        || recipe
            .remote_url
            .as_deref()
            .is_some_and(|u| u.contains("{location}"));
    if takes_place {
        return false;
    }
    let Some(learned) = learned.and_then(|l| serde_json::from_str::<Vec<Place>>(l).ok()) else {
        return false;
    };
    fixed_places(&learned) != fixed_places(places)
}

/// After the plan's places changed: has an agent learn again every learned
/// site whose recipe was made for the old places.
pub async fn relearn_for_places(app: &AppState, old: &SearchPlan, new: &SearchPlan) -> anyhow::Result<usize> {
    if fixed_places(&old.places) == fixed_places(&new.places) {
        return Ok(0);
    }
    let rows: Vec<(i64, String, String, Option<String>)> = sqlx::query_as(
        "SELECT id, url, recipe, learned_places FROM sources
         WHERE kind = 'recipe' AND recipe IS NOT NULL AND status != 'learning'",
    )
    .fetch_all(&app.db)
    .await?;
    let mut count = 0;
    for (id, url, recipe, learned) in rows {
        let Ok(recipe) = serde_json::from_str::<Recipe>(&recipe) else {
            continue;
        };
        if !needs_relearn(&url, &recipe, learned.as_deref(), &new.places) {
            continue;
        }
        if tasks::active_for_source(&app.db, id).await? {
            continue;
        }
        start_learning(app, id, Some("Learning again: the search places changed.")).await?;
        count += 1;
    }
    Ok(count)
}

/// Sets a source to learning and queues the agent task.
async fn start_learning(app: &AppState, id: i64, why: Option<&str>) -> anyhow::Result<()> {
    sqlx::query("UPDATE sources SET status = 'learning', status_detail = ?, updated_at = ? WHERE id = ?")
        .bind(why)
        .bind(now())
        .bind(id)
        .execute(&app.db)
        .await?;
    tasks::create(&app.db, tasks::TaskKind::Learn, Some(id), None).await?;
    app.events.send(Event::SourcesChanged);
    app.scanner.wake();
    Ok(())
}

#[derive(Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AddSourceRequest {
    /// A known site by key, or …
    #[ts(optional)]
    pub preset: Option<String>,
    /// … any job site's address: an agent learns how to read it.
    #[ts(optional)]
    pub url: Option<String>,
}

/// Adds a source: a known site right away, any other address as a source
/// that an agent learns first. Returns the source id, and whether it existed.
pub async fn add_source(
    app: &AppState,
    preset: Option<&str>,
    url: Option<&str>,
) -> Result<(i64, bool), String> {
    let preset = match (preset, url) {
        (Some(key), _) => Some(presets::find(key).ok_or("Unknown preset.")?),
        (None, Some(url)) => presets::for_address(url.trim()),
        (None, None) => return Err("Give an address.".into()),
    };
    let (name, url, kind, recipe, interval) = match &preset {
        Some(p) => (
            p.name.to_string(),
            p.url.to_string(),
            if p.recipe.is_some() {
                SourceKind::Recipe
            } else if p.url == presets::EMAIL_ALERTS_URL {
                SourceKind::Email
            } else if p.browser {
                SourceKind::Browser
            } else {
                SourceKind::WebSearch
            },
            p.recipe
                .as_ref()
                .map(|r| serde_json::to_string(r).unwrap_or_default()),
            p.interval_hours,
        ),
        None => {
            let url = url.unwrap_or("").trim();
            let parsed = reqwest::Url::parse(url)
                .map_err(|_| "Please give a full address that starts with https://.")?;
            if !matches!(parsed.scheme(), "http" | "https") {
                return Err("Please give a full address that starts with https://.".into());
            }
            let host = parsed
                .host_str()
                .unwrap_or("")
                .trim_start_matches("www.")
                .to_string();
            (host, parsed.to_string(), SourceKind::Recipe, None, None)
        }
    };
    let db = &app.db;
    let existing: Option<i64> = sqlx::query_scalar("SELECT id FROM sources WHERE url = ?")
        .bind(&url)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())?;
    if let Some(id) = existing {
        return Ok((id, true));
    }
    let status = if recipe.is_some() || kind != SourceKind::Recipe {
        SourceStatus::Active
    } else {
        SourceStatus::Learning
    };
    let t = now();
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO sources (name, url, kind, recipe, status, interval_hours, next_scan_at, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(&name)
    .bind(&url)
    .bind(kind.as_str())
    .bind(&recipe)
    .bind(status.as_str())
    .bind(interval)
    // Scan a ready source soon; a learning one is scanned after learning.
    // Job alerts have no schedule: they come with the inbox check.
    .bind((kind != SourceKind::Email).then_some(t))
    .bind(t)
    .bind(t)
    .fetch_one(db)
    .await
    .map_err(|e| e.to_string())?;
    if status == SourceStatus::Learning {
        tasks::create(db, tasks::TaskKind::Learn, Some(id), None)
            .await
            .map_err(|e| e.to_string())?;
    }
    app.events.send(Event::SourcesChanged);
    app.scanner.wake();
    Ok((id, false))
}

pub async fn add(
    State(app): State<AppState>,
    Json(req): Json<AddSourceRequest>,
) -> ApiResult<Json<serde_json::Value>> {
    let (id, duplicate) = add_source(&app, req.preset.as_deref(), req.url.as_deref())
        .await
        .map_err(ApiError::bad_request)?;
    Ok(Json(json!({ "id": id, "duplicate": duplicate })))
}

#[derive(Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct UpdateSourceRequest {
    #[ts(optional)]
    pub enabled: Option<bool>,
    /// Read the site with an agent in the browser from now on (for sites
    /// that need a login or JavaScript).
    #[ts(optional)]
    pub use_browser: Option<bool>,
    #[ts(optional)]
    pub name: Option<String>,
}

pub async fn update(
    State(app): State<AppState>,
    Path(id): Path<i64>,
    Json(req): Json<UpdateSourceRequest>,
) -> ApiResult<Json<serde_json::Value>> {
    if source(&app.db, id).await?.is_none() {
        return Err(ApiError::not_found("No such source."));
    }
    if let Some(enabled) = req.enabled {
        sqlx::query("UPDATE sources SET enabled = ?, updated_at = ? WHERE id = ?")
            .bind(enabled)
            .bind(now())
            .bind(id)
            .execute(&app.db)
            .await?;
    }
    if req.use_browser == Some(true) {
        if tasks::active_for_source(&app.db, id).await? {
            return Err(ApiError::bad_request(
                "An agent is working on this source; wait or stop it first.",
            ));
        }
        sqlx::query(
            "UPDATE sources SET kind = 'browser', status = 'active', status_detail = NULL, check_url = NULL,
                 interval_hours = COALESCE(interval_hours, 24), next_scan_at = ?, updated_at = ? WHERE id = ?",
        )
        .bind(now())
        .bind(now())
        .bind(id)
        .execute(&app.db)
        .await?;
    }
    if let Some(name) = req.name.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
        sqlx::query("UPDATE sources SET name = ?, updated_at = ? WHERE id = ?")
            .bind(name)
            .bind(now())
            .bind(id)
            .execute(&app.db)
            .await?;
    }
    app.events.send(Event::SourcesChanged);
    app.scanner.wake();
    Ok(Json(json!({ "ok": true })))
}

pub async fn delete(State(app): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<serde_json::Value>> {
    app.scanner.stop_source_tasks(id).await?;
    sqlx::query("DELETE FROM sources WHERE id = ?")
        .bind(id)
        .execute(&app.db)
        .await?;
    app.events.send(Event::SourcesChanged);
    Ok(Json(json!({ "ok": true })))
}

/// Has an agent learn the source again, for example after the site changed.
pub async fn learn(State(app): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<serde_json::Value>> {
    let Some(row) = source(&app.db, id).await? else {
        return Err(ApiError::not_found("No such source."));
    };
    if row.kind() != SourceKind::Recipe {
        return Err(ApiError::bad_request(
            "This source is read by an agent; it needs no learning.",
        ));
    }
    if tasks::active_for_source(&app.db, id).await? {
        return Err(ApiError::bad_request(
            "An agent is already working on this source.",
        ));
    }
    start_learning(&app, id, None).await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ScanRequest {
    /// One source; all enabled sources when left out.
    #[ts(optional)]
    pub source_id: Option<i64>,
}

/// Schedules a search now, either for one ready source or every enabled
/// ready source. Shared by the Sources UI and the Assistant tool. It runs
/// even while Questr is paused; the new jobs are then scored after
/// "Resume".
pub async fn trigger_scan(app: &AppState, source_id: Option<i64>) -> Result<usize, String> {
    let plan = load_plan(&app.db)
        .await
        .map_err(|e| format!("Could not read the search plan: {e}"))?;
    if plan.terms.is_empty() {
        return Err("Add search terms first, or ask the Assistant to set up the search.".into());
    }

    // Job alerts come with the inbox check: check it now.
    let alerts = alerts::active_source(&app.db)
        .await
        .map_err(|e| format!("Could not read the sources: {e}"))?;
    let check_mail = alerts.is_some() && (source_id.is_none() || source_id == alerts);
    let mail_queued = if check_mail {
        crate::mail::queue_now(&app.db)
            .await
            .map_err(|e| format!("Could not start the inbox check: {e}"))?
    } else {
        false
    };
    if source_id.is_some() && source_id == alerts {
        if !mail_queued {
            return Err("Connect your mailbox and turn it on first, or wait for the running check.".into());
        }
        app.scanner.wake();
        app.events.send(Event::SourcesChanged);
        app.events.send(Event::MailChanged);
        return Ok(1);
    }

    let changed = match source_id {
        Some(id) => {
            let Some(source) = source(&app.db, id)
                .await
                .map_err(|e| format!("Could not read source: {e}"))?
            else {
                return Err("There is no source with that id.".into());
            };
            if !source.enabled || source.status != "active" {
                return Err(format!("{} is not an active source.", source.name));
            }
            sqlx::query(
                "UPDATE sources SET next_scan_at = 0 WHERE id = ? AND enabled = 1 AND status = 'active'",
            )
            .bind(id)
            .execute(&app.db)
            .await
            .map_err(|e| format!("Could not schedule the search: {e}"))?
            .rows_affected() as usize
        }
        None => sqlx::query(
            "UPDATE sources SET next_scan_at = 0 WHERE enabled = 1 AND status = 'active' AND kind != 'email'",
        )
        .execute(&app.db)
        .await
        .map_err(|e| format!("Could not schedule the search: {e}"))?
        .rows_affected() as usize,
    };
    if changed == 0 && !mail_queued {
        return Err("There are no active sources to search.".into());
    }
    app.scanner.wake();
    app.events.send(Event::SourcesChanged);
    Ok(changed)
}

/// Scans now instead of waiting for the schedule.
pub async fn scan_now(
    State(app): State<AppState>,
    Json(req): Json<ScanRequest>,
) -> ApiResult<Json<serde_json::Value>> {
    trigger_scan(&app, req.source_id)
        .await
        .map_err(ApiError::bad_request)?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn task_log(State(app): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<Vec<LogEntry>>> {
    Ok(Json(tasks::log_entries(&app.db, id).await?))
}

pub async fn stop_task(
    State(app): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Json<serde_json::Value>> {
    if !app.scanner.stop_task(id).await? {
        return Err(ApiError::bad_request("This task is not running."));
    }
    Ok(Json(json!({ "ok": true })))
}

pub async fn steer_task(
    State(app): State<AppState>,
    Path(id): Path<i64>,
    Json(req): Json<crate::jobs::SteerRequest>,
) -> ApiResult<Json<serde_json::Value>> {
    let text = req.text.trim();
    if text.is_empty() {
        return Err(ApiError::bad_request("The message is empty."));
    }
    app.scanner
        .steer(id, text)
        .await
        .map_err(|e| ApiError::bad_request(format!("{e:#}")))?;
    Ok(Json(json!({ "ok": true })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recipes_made_for_other_places_are_learned_again() {
        let place = |city: &str, radius_km: u32| Place {
            location: city.into(),
            radius_km,
            remote: false,
        };
        let remote = Place {
            remote: true,
            ..Default::default()
        };
        let learned = serde_json::to_string(&vec![place("Amberg", 100), remote.clone()]).unwrap();
        let fixed = Recipe {
            url: "https://jobs.example.com/search?q={query}&lat=49.44&lon=11.86".into(),
            remote_url: None,
            headers: Default::default(),
            format: recipe::Format::Json,
            items: String::new(),
            fields: Default::default(),
            link_pattern: None,
            item_pattern: None,
            first_page: 1,
            max_pages: None,
            notes: String::new(),
        };
        let url = "https://jobs.example.com/";
        let moved = [place("Dresden", 30)];
        assert!(needs_relearn(url, &fixed, Some(&learned), &moved));
        // Same places (remote and case do not matter): nothing to learn.
        assert!(!needs_relearn(
            url,
            &fixed,
            Some(&learned),
            &[place("amberg", 100)]
        ));
        // A recipe that takes the place as a parameter fits any place.
        let flexible = Recipe {
            url: "https://jobs.example.com/search?q={query}&where={location}".into(),
            ..fixed.clone()
        };
        assert!(!needs_relearn(url, &flexible, Some(&learned), &moved));
        // Known sites and recipes without a record are left alone.
        assert!(!needs_relearn(
            "https://www.arbeitnow.com/",
            &fixed,
            Some(&learned),
            &moved
        ));
        assert!(!needs_relearn(url, &fixed, None, &moved));
    }

    #[test]
    fn same_job_same_key() {
        let a = dedup_key(
            Some("Acme GmbH"),
            "Rust Entwickler (m/w/d)",
            Some("Dresden, Sachsen"),
        );
        let b = dedup_key(Some("ACME"), "Rust Entwickler m/w/d", Some("Dresden"));
        assert_eq!(a, b);
        assert!(a.unwrap().starts_with("acme|rust entwickler|dresden"));
        assert_eq!(dedup_key(None, "x", None), None);
    }

    #[test]
    fn plan_is_cleaned() {
        let mut plan = SearchPlan {
            terms: vec![" Rust ".into(), "".into()],
            places: vec![
                Place {
                    location: "".into(),
                    radius_km: 500,
                    remote: false,
                },
                Place {
                    remote: true,
                    ..Default::default()
                },
            ],
            exclude: vec![],
        };
        plan.validate().unwrap();
        assert_eq!(plan.terms, vec!["Rust"]);
        assert_eq!(plan.places.len(), 1);
        assert_eq!(plan.searches().len(), 1);
        assert!(plan.searches()[0].remote);
    }

    #[test]
    fn feeds_match_terms() {
        let plan = SearchPlan {
            terms: vec!["Backend Engineer".into()],
            ..Default::default()
        };
        let l = |title: &str| Listing {
            title: title.into(),
            ..Default::default()
        };
        assert!(matches_terms(&plan, &l("Senior Backend Engineer (Rust)")));
        assert!(matches_terms(&plan, &l("Engineer, Backend Platform")));
        assert!(!matches_terms(&plan, &l("Frontend Engineer")));
    }

    #[test]
    fn exclusions_apply() {
        let plan = SearchPlan {
            exclude: vec!["praktikum".into()],
            ..Default::default()
        };
        let l = Listing {
            title: "Praktikum Softwareentwicklung".into(),
            ..Default::default()
        };
        assert!(excluded(&plan, &l));
    }
}
