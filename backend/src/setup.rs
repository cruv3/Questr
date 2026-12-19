//! The guided setup: the user's profile and search, example jobs they rate
//! (like, maybe, dislike), the rules the Assistant learns from those
//! ratings, and a sample CV and cover letter to judge the style.
//!
//! - The page shows the results itself. A chat of its own runs beside it;
//!   the agent there does the work that needs judgment (reading a CV,
//!   building the search, learning rules, rewriting documents) and keeps
//!   its replies short.
//! - Learned rules live in the profile's preferences, below a fixed heading,
//!   so scoring reads them and every change can be undone like any other
//!   profile change.

use axum::Json;
use axum::extract::{Path, State};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sqlx::SqlitePool;
use ts_rs::TS;

use crate::AppState;
use crate::assistant::Message;
use crate::db::now;
use crate::documents::DocumentKind;
use crate::error::{ApiError, ApiResult};
use crate::jobs::{self, JobMark, JobSummary};
use crate::profile;

/// The language of Questr's interface. Rules the user sees on the page are
/// written in it. The interface is English only for now; once it can be
/// switched, this comes from that setting.
pub const UI_LANGUAGE: &str = "English";

/// Where the setup state is kept in the `settings` table.
const KEY: &str = "setup";
/// The heading of the learned rules in the profile's preferences.
const RULES_HEADING: &str = "Learned from my ratings:";
const PREFER: &str = "- Prefer: ";
const AVOID: &str = "- Avoid: ";
const MAX_RULES: usize = 30;
/// Cards the page gets at once.
const DECK_SIZE: usize = 25;
const EXCERPT_CHARS: usize = 700;

// ---------------------------------------------------------------- types

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum SetupStep {
    #[default]
    Profile,
    Jobs,
    Documents,
    Done,
}

/// Something the user wants, or does not want, in a job.
#[derive(Serialize, Deserialize, TS, JsonSchema, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[ts(export)]
pub struct JobRule {
    /// The rule in a few words.
    pub text: String,
    /// True for something the user does not want.
    pub avoid: bool,
}

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum JobRating {
    Like,
    Maybe,
    Dislike,
}

impl JobRating {
    fn as_str(self) -> &'static str {
        match self {
            Self::Like => "like",
            Self::Maybe => "maybe",
            Self::Dislike => "dislike",
        }
    }

    fn parse(s: &str) -> Self {
        match s {
            "like" => Self::Like,
            "dislike" => Self::Dislike,
            _ => Self::Maybe,
        }
    }
}

/// Stored as JSON in `settings`.
#[derive(Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct SetupState {
    step: SetupStep,
    chat_id: Option<i64>,
    sample_job_id: Option<i64>,
    cv_approved: bool,
    letter_approved: bool,
    /// How many ratings there were when the agent last learned from them.
    learned_from: i64,
    finished_at: Option<i64>,
}

/// A job to rate.
#[derive(Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SwipeCard {
    pub job: JobSummary,
    /// The site it was found on.
    pub source: Option<String>,
    pub pros: Vec<String>,
    pub cons: Vec<String>,
    /// The start of the posting.
    pub excerpt: Option<String>,
}

#[derive(Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RatedJob {
    pub job: JobSummary,
    pub rating: JobRating,
    pub reasons: Vec<String>,
}

#[derive(Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SetupView {
    pub step: SetupStep,
    /// The chat beside the page.
    pub chat_id: i64,
    /// The preferences without the learned rules.
    pub preferences: String,
    pub rules: Vec<JobRule>,
    /// Jobs not rated yet, a mix of high and low scores first.
    pub deck: Vec<SwipeCard>,
    /// How many jobs there are to rate, beyond the deck too.
    pub unrated: i64,
    /// Newest first.
    pub rated: Vec<RatedJob>,
    /// Ratings the Assistant has not learned from yet.
    pub new_ratings: i64,
    pub sample_job_id: Option<i64>,
    pub cv_approved: bool,
    pub letter_approved: bool,
    pub finished: bool,
    /// Nothing runs while Questr is paused, not even the sample documents.
    pub paused: bool,
    /// What must be set up before Questr can find jobs; the setup cannot
    /// be finished while this is not empty.
    pub missing: Vec<SetupNeed>,
}

/// Something Questr cannot work without.
#[derive(Serialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum SetupNeed {
    /// A CV (or a profile built in the chat): every application comes from it.
    Cv,
    /// Search terms: without them no search starts.
    SearchTerms,
    /// A job site that is on (a job alert mailbox alone does not count).
    Source,
}

impl SetupNeed {
    fn text(self) -> &'static str {
        match self {
            Self::Cv => "a CV",
            Self::SearchTerms => "search terms",
            Self::Source => "a job site that is on",
        }
    }
}

/// What is still missing before Questr can find jobs.
pub async fn missing(db: &SqlitePool) -> anyhow::Result<Vec<SetupNeed>> {
    let mut out = Vec::new();
    if profile::load(db).await?.master_cv.trim().is_empty() {
        out.push(SetupNeed::Cv);
    }
    if crate::sources::load_plan(db).await?.terms.is_empty() {
        out.push(SetupNeed::SearchTerms);
    }
    let sites: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sources WHERE enabled = 1 AND kind != 'email'")
        .fetch_one(db)
        .await?;
    if sites == 0 {
        out.push(SetupNeed::Source);
    }
    Ok(out)
}

#[derive(Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SetupPatch {
    #[ts(optional)]
    pub step: Option<SetupStep>,
    #[ts(optional)]
    pub sample_job_id: Option<i64>,
    #[ts(optional)]
    pub cv_approved: Option<bool>,
    #[ts(optional)]
    pub letter_approved: Option<bool>,
    /// The preferences without the learned rules; the rules are kept.
    #[ts(optional)]
    pub preferences: Option<String>,
    #[ts(optional)]
    pub finished: Option<bool>,
}

#[derive(Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RateRequest {
    pub job_id: i64,
    pub rating: JobRating,
    #[serde(default)]
    pub reasons: Vec<String>,
}

#[derive(Deserialize, TS)]
#[ts(export)]
pub struct RulesRequest {
    pub rules: Vec<JobRule>,
}

#[derive(Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DocumentFeedback {
    pub job_id: i64,
    pub kind: DocumentKind,
    pub text: String,
}

// ---------------------------------------------------------------- rules in the preferences

/// The preferences before the learned rules, and the rules.
pub fn split_rules(preferences: &str) -> (String, Vec<JobRule>) {
    let mut base = Vec::new();
    let mut rules = Vec::new();
    let mut in_rules = false;
    for line in preferences.lines() {
        if line.trim() == RULES_HEADING {
            in_rules = true;
            continue;
        }
        if !in_rules {
            base.push(line);
            continue;
        }
        let line = line.trim();
        if let Some(text) = line.strip_prefix(PREFER.trim_start()) {
            rules.push(JobRule {
                text: text.trim().to_string(),
                avoid: false,
            });
        } else if let Some(text) = line.strip_prefix(AVOID.trim_start()) {
            rules.push(JobRule {
                text: text.trim().to_string(),
                avoid: true,
            });
        } else if !line.is_empty() {
            // Something the user wrote below the rules: keep it.
            base.push(line);
        }
    }
    (base.join("\n").trim().to_string(), rules)
}

/// The preferences with the learned rules at the end.
pub fn join_rules(base: &str, rules: &[JobRule]) -> String {
    let base = base.trim();
    if rules.is_empty() {
        return base.to_string();
    }
    let mut out = String::new();
    if !base.is_empty() {
        out.push_str(base);
        out.push_str("\n\n");
    }
    out.push_str(RULES_HEADING);
    for rule in rules {
        out.push('\n');
        out.push_str(if rule.avoid { AVOID } else { PREFER });
        out.push_str(&rule.text);
    }
    out
}

fn clean_rules(rules: Vec<JobRule>) -> Result<Vec<JobRule>, String> {
    let mut out: Vec<JobRule> = Vec::new();
    for rule in rules {
        let text = rule.text.split_whitespace().collect::<Vec<_>>().join(" ");
        if text.is_empty() {
            continue;
        }
        if text.chars().count() > 120 {
            return Err("A rule has at most 120 characters; keep each one short.".to_string());
        }
        if !out.iter().any(|r| r.text.eq_ignore_ascii_case(&text)) {
            out.push(JobRule {
                text,
                avoid: rule.avoid,
            });
        }
    }
    if out.len() > MAX_RULES {
        return Err(format!("At most {MAX_RULES} rules."));
    }
    Ok(out)
}

/// Replaces the learned rules. `Ok(false)`: nothing changed. `Err`: a
/// message for whoever sent the rules.
pub async fn save_rules(
    app: &AppState,
    chat_id: Option<i64>,
    rules: Vec<JobRule>,
) -> anyhow::Result<Result<bool, String>> {
    let rules = match clean_rules(rules) {
        Ok(r) => r,
        Err(message) => return Ok(Err(message)),
    };
    let current = profile::load(&app.db).await?;
    let (base, old) = split_rules(&current.preferences);
    if old == rules {
        return Ok(Ok(false));
    }
    let summary = match (old.len(), rules.len()) {
        (0, n) => format!("{n} job rule{} learned", plural(n)),
        (_, 0) => "Job rules removed".to_string(),
        (_, n) => format!("Job rules updated ({n})"),
    };
    let mut fields = Map::new();
    fields.insert("preferences".into(), Value::String(join_rules(&base, &rules)));
    let changed = crate::assistant::change_profile(app, chat_id, &summary, fields).await?;
    Ok(Ok(changed.is_some()))
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

// ---------------------------------------------------------------- state

async fn load(db: &SqlitePool) -> anyhow::Result<SetupState> {
    let value: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
        .bind(KEY)
        .fetch_optional(db)
        .await?;
    Ok(value
        .and_then(|v| serde_json::from_str(&v).ok())
        .unwrap_or_default())
}

async fn store(db: &SqlitePool, state: &SetupState) -> anyhow::Result<()> {
    sqlx::query(
        "INSERT INTO settings (key, value) VALUES (?, ?)
         ON CONFLICT (key) DO UPDATE SET value = excluded.value",
    )
    .bind(KEY)
    .bind(serde_json::to_string(state)?)
    .execute(db)
    .await?;
    Ok(())
}

/// The chat beside the setup page, if there is one yet.
pub async fn setup_chat(db: &SqlitePool) -> anyhow::Result<Option<i64>> {
    Ok(load(db).await?.chat_id)
}

/// Whether the chat is the one beside the setup page.
pub async fn is_setup_chat(db: &SqlitePool, chat_id: i64) -> anyhow::Result<bool> {
    Ok(setup_chat(db).await? == Some(chat_id))
}

/// The setup's chat, created when there is none yet.
async fn chat_id(app: &AppState, state: &mut SetupState) -> anyhow::Result<i64> {
    if let Some(id) = state.chat_id {
        let exists: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM chats WHERE id = ?)")
            .bind(id)
            .fetch_one(&app.db)
            .await?;
        if exists {
            return Ok(id);
        }
    }
    let id = crate::assistant::create_chat(&app.db).await?;
    state.chat_id = Some(id);
    store(&app.db, state).await?;
    Ok(id)
}

async fn rating_count(db: &SqlitePool) -> anyhow::Result<i64> {
    Ok(sqlx::query_scalar("SELECT COUNT(*) FROM job_ratings")
        .fetch_one(db)
        .await?)
}

async fn view(app: &AppState) -> anyhow::Result<SetupView> {
    let mut state = load(&app.db).await?;
    let chat_id = chat_id(app, &mut state).await?;
    let profile = profile::load(&app.db).await?;
    let (preferences, rules) = split_rules(&profile.preferences);
    let count = rating_count(&app.db).await?;
    let cv_only = if let Some(id) = state.sample_job_id {
        let description: Option<String> = sqlx::query_scalar("SELECT description FROM jobs WHERE id=?")
            .bind(id)
            .fetch_optional(&app.db)
            .await?
            .flatten();
        crate::format::detect(description.as_deref().unwrap_or_default())
            == crate::format::ApplicationFormat::CvOnly
    } else {
        false
    };
    Ok(SetupView {
        step: state.step,
        chat_id,
        preferences,
        rules,
        deck: deck(&app.db).await?,
        unrated: sqlx::query_scalar(
            "SELECT COUNT(*) FROM jobs
             WHERE (status = 'scored' OR (status IN ('found', 'new') AND title IS NOT NULL))
               AND id NOT IN (SELECT job_id FROM job_ratings)",
        )
        .fetch_one(&app.db)
        .await?,
        rated: rated(&app.db).await?,
        new_ratings: (count - state.learned_from).max(0),
        sample_job_id: state.sample_job_id,
        cv_approved: state.cv_approved,
        letter_approved: state.letter_approved || cv_only,
        finished: state.finished_at.is_some(),
        paused: crate::settings::paused(&app.db).await?,
        missing: missing(&app.db).await?,
    })
}

/// Unrated open jobs. Scored ones first, alternating between the best and
/// the worst: the contrast teaches the most. Then the newest unscored ones.
async fn deck(db: &SqlitePool) -> anyhow::Result<Vec<SwipeCard>> {
    let scored: Vec<i64> = sqlx::query_scalar(
        "SELECT id FROM jobs
         WHERE status = 'scored' AND id NOT IN (SELECT job_id FROM job_ratings)
         ORDER BY score DESC, id DESC",
    )
    .fetch_all(db)
    .await?;
    let mut ids = Vec::new();
    let (mut lo, mut hi) = (0usize, scored.len());
    while lo < hi && ids.len() < DECK_SIZE {
        ids.push(scored[lo]);
        lo += 1;
        if lo < hi && ids.len() < DECK_SIZE {
            hi -= 1;
            ids.push(scored[hi]);
        }
    }
    if ids.len() < DECK_SIZE {
        let unscored: Vec<i64> = sqlx::query_scalar(
            "SELECT id FROM jobs
             WHERE status IN ('found', 'new') AND title IS NOT NULL
               AND id NOT IN (SELECT job_id FROM job_ratings)
             ORDER BY id DESC LIMIT ?",
        )
        .bind((DECK_SIZE - ids.len()) as i64)
        .fetch_all(db)
        .await?;
        ids.extend(unscored);
    }

    let mut cards = Vec::with_capacity(ids.len());
    for id in ids {
        let Some(job) = jobs::job_summary(db, id).await? else {
            continue;
        };
        let (description, details, source): (Option<String>, Option<String>, Option<String>) =
            sqlx::query_as(
                "SELECT j.description, j.score_details, s.name
             FROM jobs j LEFT JOIN sources s ON s.id = j.source_id WHERE j.id = ?",
            )
            .bind(id)
            .fetch_one(db)
            .await?;
        let details: Value = details
            .and_then(|d| serde_json::from_str(&d).ok())
            .unwrap_or_default();
        let list = |key: &str| -> Vec<String> {
            details
                .get(key)
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default()
        };
        cards.push(SwipeCard {
            job,
            source,
            pros: list("pros"),
            cons: list("cons"),
            excerpt: description.as_deref().map(excerpt).filter(|e| !e.is_empty()),
        });
    }
    Ok(cards)
}

fn excerpt(text: &str) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= EXCERPT_CHARS {
        return flat;
    }
    let cut: String = flat.chars().take(EXCERPT_CHARS).collect();
    match cut.rfind(' ') {
        Some(i) => format!("{}…", &cut[..i]),
        None => format!("{cut}…"),
    }
}

async fn rated(db: &SqlitePool) -> anyhow::Result<Vec<RatedJob>> {
    let rows: Vec<(i64, String, String)> =
        sqlx::query_as("SELECT job_id, rating, reasons FROM job_ratings ORDER BY at DESC, rowid DESC")
            .fetch_all(db)
            .await?;
    let mut out = Vec::with_capacity(rows.len());
    for (job_id, rating, reasons) in rows {
        if let Some(job) = jobs::job_summary(db, job_id).await? {
            out.push(RatedJob {
                job,
                rating: JobRating::parse(&rating),
                reasons: serde_json::from_str(&reasons).unwrap_or_default(),
            });
        }
    }
    Ok(out)
}

/// Gives a disliked job its old status back. A job that waited for its
/// score gets a new run: dismissing it stopped the old one.
async fn restore(app: &AppState, job_id: i64, previous: Option<&str>) -> anyhow::Result<()> {
    let status = previous.unwrap_or("found");
    sqlx::query("UPDATE jobs SET status = ?, applied_at = NULL, updated_at = ? WHERE id = ?")
        .bind(status)
        .bind(now())
        .bind(job_id)
        .execute(&app.db)
        .await?;
    if status == "found" {
        let active: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM runs WHERE job_id = ? AND status IN ('queued', 'running'))",
        )
        .bind(job_id)
        .fetch_one(&app.db)
        .await?;
        if !active {
            jobs::create_run(&app.db, job_id).await?;
            app.pipeline.wake();
        }
    }
    app.events.job_changed(job_id);
    Ok(())
}

/// Sends a message to the setup chat: `text` as the user sees it, and
/// `context` for the agent only.
async fn tell_agent(app: &AppState, text: &str, context: String) -> ApiResult<()> {
    let mut state = load(&app.db).await?;
    let chat_id = chat_id(app, &mut state).await?;
    app.assistant
        .send(
            chat_id,
            Message {
                text: text.to_string(),
                job_id: None,
                attachment: None,
                context: Some(context),
            },
        )
        .await
        .map_err(|e| ApiError::bad_request(format!("{e:#}")))
}

// ---------------------------------------------------------------- API

pub async fn get(State(app): State<AppState>) -> ApiResult<Json<SetupView>> {
    Ok(Json(view(&app).await?))
}

pub async fn patch(State(app): State<AppState>, Json(req): Json<SetupPatch>) -> ApiResult<Json<SetupView>> {
    let mut state = load(&app.db).await?;
    if let Some(step) = req.step {
        state.step = step;
    }
    if let Some(job_id) = req.sample_job_id {
        if jobs::job_summary(&app.db, job_id).await?.is_none() {
            return Err(ApiError::not_found("No such job."));
        }
        if state.sample_job_id != Some(job_id) {
            state.cv_approved = false;
            state.letter_approved = false;
        }
        state.sample_job_id = Some(job_id);
    }
    if let Some(v) = req.cv_approved {
        state.cv_approved = v;
    }
    if let Some(v) = req.letter_approved {
        state.letter_approved = v;
    }
    match req.finished {
        Some(true) => {
            let missing = missing(&app.db).await?;
            if !missing.is_empty() {
                let list: Vec<&str> = missing.iter().map(|m| m.text()).collect();
                return Err(ApiError::bad_request(format!(
                    "Questr cannot find jobs yet. Still missing: {}.",
                    list.join(", ")
                )));
            }
            state.finished_at = Some(now());
            state.step = SetupStep::Done;
        }
        Some(false) => state.finished_at = None,
        None => {}
    }
    store(&app.db, &state).await?;
    if let Some(preferences) = req.preferences {
        let current = profile::load(&app.db).await?;
        let (_, rules) = split_rules(&current.preferences);
        let mut fields = Map::new();
        fields.insert(
            "preferences".into(),
            Value::String(join_rules(&preferences, &rules)),
        );
        crate::assistant::change_profile(&app, state.chat_id, "What you look for", fields).await?;
    }
    Ok(Json(view(&app).await?))
}

pub async fn rate(State(app): State<AppState>, Json(req): Json<RateRequest>) -> ApiResult<Json<Value>> {
    let Some(job) = jobs::job_summary(&app.db, req.job_id).await? else {
        return Err(ApiError::not_found("No such job."));
    };
    let reasons: Vec<String> = req
        .reasons
        .iter()
        .map(|r| r.trim().to_string())
        .filter(|r| !r.is_empty())
        .take(10)
        .collect();
    let old: Option<(String, Option<String>)> =
        sqlx::query_as("SELECT rating, previous_status FROM job_ratings WHERE job_id = ?")
            .bind(req.job_id)
            .fetch_optional(&app.db)
            .await?;
    let previous = match &old {
        Some((_, previous)) => previous.clone(),
        None => Some(job.status.clone()),
    };
    sqlx::query(
        "INSERT INTO job_ratings (job_id, rating, reasons, previous_status, at) VALUES (?, ?, ?, ?, ?)
         ON CONFLICT (job_id) DO UPDATE SET rating = excluded.rating, reasons = excluded.reasons",
    )
    .bind(req.job_id)
    .bind(req.rating.as_str())
    .bind(serde_json::to_string(&reasons)?)
    .bind(&previous)
    .bind(now())
    .execute(&app.db)
    .await?;

    let was_dislike = old.as_ref().is_some_and(|(r, _)| r == "dislike");
    match req.rating {
        // A job the user does not want leaves the lists, as with Dismiss.
        JobRating::Dislike if job.status != "dismissed" => {
            jobs::set_mark(&app, req.job_id, JobMark::Dismissed).await?;
        }
        JobRating::Like | JobRating::Maybe if was_dislike => {
            restore(&app, req.job_id, previous.as_deref()).await?;
        }
        _ => {}
    }
    Ok(Json(json!({ "ok": true })))
}

/// Takes a rating back, for "Undo".
pub async fn unrate(State(app): State<AppState>, Path(job_id): Path<i64>) -> ApiResult<Json<Value>> {
    let old: Option<(String, Option<String>)> =
        sqlx::query_as("SELECT rating, previous_status FROM job_ratings WHERE job_id = ?")
            .bind(job_id)
            .fetch_optional(&app.db)
            .await?;
    let Some((rating, previous)) = old else {
        return Err(ApiError::not_found("This job is not rated."));
    };
    sqlx::query("DELETE FROM job_ratings WHERE job_id = ?")
        .bind(job_id)
        .execute(&app.db)
        .await?;
    if rating == "dislike" {
        restore(&app, job_id, previous.as_deref()).await?;
    }
    let mut state = load(&app.db).await?;
    let count = rating_count(&app.db).await?;
    if state.learned_from > count {
        state.learned_from = count;
        store(&app.db, &state).await?;
    }
    Ok(Json(json!({ "ok": true })))
}

pub async fn put_rules(
    State(app): State<AppState>,
    Json(req): Json<RulesRequest>,
) -> ApiResult<Json<SetupView>> {
    let state = load(&app.db).await?;
    save_rules(&app, state.chat_id, req.rules)
        .await?
        .map_err(ApiError::bad_request)?;
    Ok(Json(view(&app).await?))
}

/// Has the Assistant turn the ratings into rules.
pub async fn learn(State(app): State<AppState>) -> ApiResult<Json<Value>> {
    let rated = rated(&app.db).await?;
    if rated.is_empty() {
        return Err(ApiError::bad_request("Rate a few jobs first."));
    }
    let mut lines = Vec::new();
    for r in &rated {
        let j = &r.job;
        let mut line = format!(
            "- {}: \"{}\"",
            r.rating.as_str(),
            j.title.as_deref().unwrap_or("?")
        );
        if let Some(c) = &j.company {
            line.push_str(&format!(" at {c}"));
        }
        if let Some(l) = &j.location {
            line.push_str(&format!(", {l}"));
        }
        if let Some(s) = j.score {
            line.push_str(&format!(", score {s}"));
        }
        if !r.reasons.is_empty() {
            line.push_str(&format!(" (because: {})", r.reasons.join(", ")));
        }
        line.push_str(&format!(" [job id {}]", j.id));
        lines.push(line);
    }
    let applied: Vec<(Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT title, company FROM jobs WHERE status = 'applied' ORDER BY applied_at DESC LIMIT 15",
    )
    .fetch_all(&app.db)
    .await?;
    let applied: Vec<String> = applied
        .into_iter()
        .filter_map(|(t, c)| {
            t.map(|t| match c {
                Some(c) => format!("- \"{t}\" at {c}"),
                None => format!("- \"{t}\""),
            })
        })
        .collect();
    let applied = if applied.is_empty() {
        String::new()
    } else {
        format!(
            "\n\nJobs the user already applied to (a strong sign of what they want):\n{}",
            applied.join("\n")
        )
    };
    let context = format!(
        "[Questr setup: the user rated example jobs on the setup page. Find the patterns: what they want and what they do not. Use get_job for a job when its title says too little. Then save the complete list of rules with set_job_rules (keep earlier rules that still hold; the profile shows them). Rules are short, concrete and in {UI_LANGUAGE} (the language of Questr's interface, even if the profile or the jobs use another), for example \"Recruitment agencies\" (avoid) or \"React or TypeScript\" (prefer). Rewrite earlier rules you keep in {UI_LANGUAGE} too. Only rules the ratings, the reasons or the profile support; no guesses from a single job unless the user gave a reason. Then reply in one or two sentences, without listing the rules: the page shows them.\n\nRatings, newest first:\n{}{applied}]",
        lines.join("\n")
    );
    tell_agent(&app, "Learn from my ratings.", context).await?;
    let mut state = load(&app.db).await?;
    state.learned_from = rating_count(&app.db).await?;
    store(&app.db, &state).await?;
    Ok(Json(json!({ "ok": true })))
}

/// Has the Assistant build the search plan from the profile.
pub async fn build_search(State(app): State<AppState>) -> ApiResult<Json<Value>> {
    tell_agent(
        &app,
        "Set up the job search from my profile.",
        "[Questr setup: build the search plan from the profile with save_search_plan, as described under \"The job search\". Do not start a search and do not add, enable or disable sources. Reply in one sentence; the page shows the plan.]".to_string(),
    )
    .await?;
    Ok(Json(json!({ "ok": true })))
}

/// Feedback on a sample document: the Assistant adjusts the profile if the
/// wish holds for every job, and writes the document again.
pub async fn feedback(
    State(app): State<AppState>,
    Json(req): Json<DocumentFeedback>,
) -> ApiResult<Json<Value>> {
    let text = req.text.trim();
    if text.is_empty() {
        return Err(ApiError::bad_request("Say what should change."));
    }
    let Some(job) = jobs::job_detail(&app.db, req.job_id).await? else {
        return Err(ApiError::not_found("No such job."));
    };
    let (label, choice) = match req.kind {
        DocumentKind::Cv => ("CV", "cv"),
        DocumentKind::CoverLetter => match job.application_format {
            crate::format::ApplicationFormat::ShortAnswer => ("short answer", "cover_letter"),
            crate::format::ApplicationFormat::CvOnly => {
                return Err(ApiError::bad_request("This posting only requests a CV."));
            }
            crate::format::ApplicationFormat::Letter => ("cover letter", "cover_letter"),
        },
    };
    let context = format!(
        "[Questr setup: this is feedback on the sample {label} for job id {}. The user judges the style that every application will get. If the wish holds for all applications (tone, length, structure, what to stress), update writingStyle first (or masterCv for facts). Then call rewrite_documents for this job with documents [\"{choice}\"] and a note on what to change. Reply in one sentence; the page shows the new version when it is ready.]",
        req.job_id
    );
    let mut state = load(&app.db).await?;
    match req.kind {
        DocumentKind::Cv => state.cv_approved = false,
        DocumentKind::CoverLetter => state.letter_approved = false,
    }
    store(&app.db, &state).await?;
    tell_agent(&app, &format!("About the {label}: {text}"), context).await?;
    Ok(Json(json!({ "ok": true })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_round_trip_through_the_preferences() {
        let rules = vec![
            JobRule {
                text: "React or TypeScript".into(),
                avoid: false,
            },
            JobRule {
                text: "Recruitment agencies".into(),
                avoid: true,
            },
        ];
        let text = join_rules("Backend roles near Amberg.\nRemote is fine.", &rules);
        assert!(text.starts_with("Backend roles near Amberg."), "{text}");
        let (base, parsed) = split_rules(&text);
        assert_eq!(base, "Backend roles near Amberg.\nRemote is fine.");
        assert_eq!(parsed, rules);
        assert_eq!(join_rules(&base, &[]), base);
    }

    #[test]
    fn text_below_the_rules_is_kept() {
        let (base, rules) = split_rules("A\n\nLearned from my ratings:\n- Avoid: X\nNo night shifts");
        assert_eq!(rules.len(), 1);
        assert!(base.contains("No night shifts"), "{base}");
    }

    #[test]
    fn rules_are_cleaned() {
        let rules = clean_rules(vec![
            JobRule {
                text: "  Remote   work ".into(),
                avoid: false,
            },
            JobRule {
                text: "remote work".into(),
                avoid: false,
            },
            JobRule {
                text: " ".into(),
                avoid: true,
            },
        ])
        .unwrap();
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].text, "Remote work");
    }

    #[test]
    fn excerpts_end_at_a_word() {
        let long = "word ".repeat(400);
        let e = excerpt(&long);
        assert!(e.ends_with('…') && e.chars().count() <= EXCERPT_CHARS + 1);
    }
}
