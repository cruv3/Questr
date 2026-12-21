//! Ideas: Questr looks at the profile, the search and what the user did
//! (ratings, marked jobs) and suggests improvements on its own, like a
//! career coach.
//!
//! - An `ideas` task (skill `review-profile`) writes them through the tools
//!   below. The scanner queues one now and then (see [`queue_if_due`]), and
//!   the user can ask for one on the Ideas page.
//! - An idea may carry a change Questr can make with one click (an edit of
//!   a profile field, search terms to add, or the smaller copy of a large
//!   document to use). Nothing changes without that click, and every
//!   applied idea can be undone.
//! - Everything that needs a conversation goes to the Assistant: "Discuss"
//!   opens a chat with the idea as context.

use axum::Json;
use axum::extract::{Path, State};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::SqlitePool;
use ts_rs::TS;

use crate::AppState;
use crate::assistant::Message;
use crate::db::now;
use crate::error::{ApiError, ApiResult};
use crate::events::Event;
use crate::mcp::{empty_schema, parse_args, schema_of, tool_text};
use crate::profile::{self, Profile};
use crate::sources::tasks::{self, TaskKind, TaskView};
use crate::sources::terms::{self, TermCheck};
use crate::sources::{load_plan, save_plan};

/// Where the latest review's grades are kept in the `settings` table.
const KEY: &str = "ideas";
/// New ideas one review may add.
const MAX_NEW: usize = 8;
/// Open ideas at most; more is a to-do list nobody reads.
const MAX_OPEN: i64 = 12;
/// Search terms the plan holds at most (see `SearchPlan::terms`).
const MAX_TERMS: usize = 6;
const HOUR: i64 = 3600;
const DAY: i64 = 24 * HOUR;

// ---------------------------------------------------------------- types

#[derive(Serialize, Deserialize, TS, JsonSchema, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum IdeaArea {
    /// The master CV: jobs, results, projects, skills, education.
    Cv,
    /// What the user looks for and never wants.
    Preferences,
    /// The search terms, places and exclusions.
    Search,
    /// The writing style of the documents.
    Writing,
}

impl IdeaArea {
    fn as_str(self) -> &'static str {
        match self {
            Self::Cv => "cv",
            Self::Preferences => "preferences",
            Self::Search => "search",
            Self::Writing => "writing",
        }
    }
    fn parse(s: &str) -> Self {
        match s {
            "preferences" => Self::Preferences,
            "search" => Self::Search,
            "writing" => Self::Writing,
            _ => Self::Cv,
        }
    }
}

/// A profile field an idea may edit.
#[derive(Serialize, Deserialize, TS, JsonSchema, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ProfileField {
    MasterCv,
    Preferences,
    WritingStyle,
}

impl ProfileField {
    fn get(self, p: &Profile) -> &str {
        match self {
            Self::MasterCv => &p.master_cv,
            Self::Preferences => &p.preferences,
            Self::WritingStyle => &p.writing_style,
        }
    }
    fn set(self, p: &mut Profile, text: String) {
        match self {
            Self::MasterCv => p.master_cv = text,
            Self::Preferences => p.preferences = text,
            Self::WritingStyle => p.writing_style = text,
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::MasterCv => "master CV",
            Self::Preferences => "preferences",
            Self::WritingStyle => "writing style",
        }
    }
}

/// The change Apply makes.
#[derive(Serialize, Deserialize, TS, JsonSchema, Clone, Debug)]
#[serde(tag = "type", rename_all = "camelCase")]
#[ts(export)]
pub enum IdeaAction {
    /// Replace one passage of a profile field.
    #[serde(rename_all = "camelCase")]
    Edit {
        field: ProfileField,
        /// The exact passage to replace, copied from the field; it must
        /// occur exactly once. Empty: add `replace` at the end of the field.
        find: String,
        /// The new text for that passage.
        replace: String,
    },
    /// Add search terms to the search plan, and take weak ones out to make
    /// room.
    AddSearchTerms {
        /// Job titles as postings write them ("DevOps Engineer").
        terms: Vec<String>,
        /// Terms of the plan to take out, copied exactly.
        #[serde(default)]
        remove: Vec<String>,
    },
    /// Let applications use the smaller copy Questr made of an extra
    /// document above 2 MB, after the user looked at it.
    #[serde(rename_all = "camelCase")]
    UseSmallerCopy {
        /// The extra document's id, from get_applications.
        document_id: i64,
    },
}

/// What Apply changed, to undo it.
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(tag = "type", rename_all = "camelCase")]
enum Undo {
    Edit {
        field: ProfileField,
        before: String,
        after: String,
    },
    AddSearchTerms {
        terms: Vec<String>,
        #[serde(default)]
        removed: Vec<String>,
    },
    #[serde(rename_all = "camelCase")]
    UseSmallerCopy { document_id: i64 },
}

#[derive(Serialize, TS, Clone, Debug)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Idea {
    pub id: i64,
    pub area: IdeaArea,
    /// 1 important, 2 worth doing, 3 nice to have.
    pub priority: i64,
    pub title: String,
    pub reason: String,
    pub question: Option<String>,
    pub action: Option<IdeaAction>,
    /// For a change of search terms: what each term finds now, with
    /// examples.
    pub evidence: Vec<TermCheck>,
    /// For the smaller copy of a document: the document, with both sizes.
    pub document: Option<crate::extras::ExtraDocument>,
    /// open, applied, discussed, dismissed or resolved.
    pub status: String,
    pub can_undo: bool,
    pub created_at: i64,
    pub resolved_at: Option<i64>,
}

/// How good one area is, from the latest review.
#[derive(Serialize, Deserialize, TS, JsonSchema, Clone, Debug)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AreaGrade {
    pub area: IdeaArea,
    /// 1 (weak) to 5 (excellent).
    pub grade: u8,
    /// One sentence: what is good, or what holds it back.
    pub summary: String,
}

/// Stored as JSON in `settings`.
#[derive(Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct ReviewState {
    reviewed_at: Option<i64>,
    summary: Option<String>,
    areas: Vec<AreaGrade>,
}

#[derive(Serialize, TS, Clone, Debug)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct IdeasView {
    /// Open ideas, most important first, then the recently closed ones.
    pub ideas: Vec<Idea>,
    pub areas: Vec<AreaGrade>,
    /// One or two sentences from the latest review.
    pub summary: Option<String>,
    pub reviewed_at: Option<i64>,
    /// The review that waits or runs, or the latest one.
    pub task: Option<TaskView>,
    /// Nothing runs while Questr is paused.
    pub paused: bool,
}

// ---------------------------------------------------------------- storage

type Row = (
    i64,
    String,
    i64,
    String,
    String,
    Option<String>,
    Option<String>,
    String,
    Option<String>,
    i64,
    Option<i64>,
    Option<String>,
);

const SELECT: &str = "SELECT id, area, priority, title, reason, question, action, status, undo, created_at, resolved_at, evidence FROM ideas";

fn idea(r: Row) -> Idea {
    let (
        id,
        area,
        priority,
        title,
        reason,
        question,
        action,
        status,
        undo,
        created_at,
        resolved_at,
        evidence,
    ) = r;
    Idea {
        id,
        area: IdeaArea::parse(&area),
        priority,
        title,
        reason,
        question,
        action: action.and_then(|a| serde_json::from_str(&a).ok()),
        evidence: evidence
            .and_then(|e| serde_json::from_str(&e).ok())
            .unwrap_or_default(),
        document: None,
        can_undo: status == "applied" && undo.is_some(),
        status,
        created_at,
        resolved_at,
    }
}

async fn load_idea(db: &SqlitePool, id: i64) -> anyhow::Result<Option<(Idea, Option<String>)>> {
    let row: Option<Row> = sqlx::query_as(sqlx::AssertSqlSafe(format!("{SELECT} WHERE id = ?")))
        .bind(id)
        .fetch_optional(db)
        .await?;
    Ok(row.map(|r| {
        let undo = r.8.clone();
        (idea(r), undo)
    }))
}

/// Adds the document an idea about a smaller copy is about.
async fn with_document(db: &SqlitePool, mut idea: Idea) -> anyhow::Result<Idea> {
    if let Some(IdeaAction::UseSmallerCopy { document_id }) = &idea.action {
        idea.document = crate::extras::find(db, *document_id).await?;
    }
    Ok(idea)
}

async fn open_ideas(db: &SqlitePool) -> anyhow::Result<Vec<Idea>> {
    let rows: Vec<Row> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} WHERE status = 'open' ORDER BY priority, id"
    )))
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(idea).collect())
}

async fn load_state(db: &SqlitePool) -> anyhow::Result<ReviewState> {
    let value: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
        .bind(KEY)
        .fetch_optional(db)
        .await?;
    Ok(value
        .and_then(|v| serde_json::from_str(&v).ok())
        .unwrap_or_default())
}

async fn store_state(db: &SqlitePool, state: &ReviewState) -> anyhow::Result<()> {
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

async fn active_task(db: &SqlitePool) -> anyhow::Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM tasks WHERE kind = 'ideas' AND status IN ('queued', 'running'))",
    )
    .fetch_one(db)
    .await?)
}

async fn latest_task(db: &SqlitePool) -> anyhow::Result<Option<TaskView>> {
    let row: Option<tasks::TaskRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{} WHERE kind = 'ideas' ORDER BY id DESC LIMIT 1",
        tasks::TASK_SELECT
    )))
    .fetch_optional(db)
    .await?;
    Ok(row.and_then(tasks::TaskRow::view))
}

// ---------------------------------------------------------------- when to review

/// Queues a review when something changed since the last one, at most once
/// a day, and in any case once a week. Only after the setup, so it does not
/// talk over it.
pub async fn queue_if_due(db: &SqlitePool) -> anyhow::Result<bool> {
    let setup_done: bool = sqlx::query_scalar(
        "SELECT COALESCE((SELECT json_extract(value, '$.finishedAt') IS NOT NULL FROM settings WHERE key = 'setup'), 0)",
    )
    .fetch_one(db)
    .await?;
    if !setup_done || active_task(db).await? {
        return Ok(false);
    }
    if profile::load(db).await?.master_cv.trim().is_empty() {
        return Ok(false);
    }
    let t = now();
    let due = match load_state(db).await?.reviewed_at {
        None => true,
        Some(at) if t - at > 7 * DAY => true,
        Some(at) if t - at > DAY => changed_since(db, at).await?,
        Some(_) => false,
    };
    if due {
        tasks::create(db, TaskKind::Ideas, None, None).await?;
    }
    Ok(due)
}

/// Whether the profile or the search changed, or the user rated or marked
/// enough jobs to learn from, since `at`.
async fn changed_since(db: &SqlitePool, at: i64) -> anyhow::Result<bool> {
    let changed: (i64, i64, i64, i64) = sqlx::query_as(
        "SELECT
            (SELECT COUNT(*) FROM profile WHERE updated_at > ?1),
            (SELECT COUNT(*) FROM search_plan WHERE updated_at > ?1),
            (SELECT COUNT(*) FROM job_ratings WHERE at > ?1),
            (SELECT COUNT(*) FROM jobs WHERE status IN ('applied', 'dismissed') AND updated_at > ?1)",
    )
    .bind(at)
    .fetch_one(db)
    .await?;
    Ok(changed.0 > 0 || changed.1 > 0 || changed.2 >= 5 || changed.3 >= 5)
}

// ---------------------------------------------------------------- the task

pub fn prompt() -> String {
    let (y, m, d) = crate::db::today();
    format!(
        "Review the user's profile, search, signals and the applications Questr sent, and save your ideas with save_review.\n\nWrite titles, reasons, questions and grades in {ui}, the language of Questr's interface. Text that goes into the profile (the replace of an edit) is in the language of that field.\n\nToday is {y}-{m:02}-{d:02}.",
        ui = crate::setup::UI_LANGUAGE
    )
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct NewIdea {
    area: IdeaArea,
    /// 1 important (it costs the user interviews now), 2 worth doing, 3 nice
    /// to have.
    priority: u8,
    /// A few words: what to do ("Show the impact of your latest project").
    title: String,
    /// Why it matters, in one to three sentences, with the evidence.
    reason: String,
    /// What you need to know from the user, if anything. The user answers
    /// in a chat with the Assistant.
    #[serde(default)]
    question: Option<String>,
    /// A change Questr makes when the user clicks Apply, only when you can
    /// write it from facts you have.
    #[serde(default)]
    action: Option<IdeaAction>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct CheckTermsArgs {
    /// Search terms as postings write them.
    terms: Vec<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SaveReviewArgs {
    /// One or two sentences for the top of the page: where the user stands
    /// and the one thing that would help most.
    summary: String,
    /// A grade for each of the four areas.
    areas: Vec<AreaGrade>,
    /// New ideas, most important first. At most 8.
    ideas: Vec<NewIdea>,
    /// Ids of open ideas that are done or no longer fit.
    #[serde(default)]
    resolved: Vec<i64>,
}

pub fn tools() -> Vec<Value> {
    vec![
        json!({
            "name": "get_profile",
            "description": "The user's profile: contact data, master CV, preferences (what they look for) and writing style.",
            "inputSchema": empty_schema(),
        }),
        json!({
            "name": "get_search_plan",
            "description": "What Questr searches for: terms, places and words that exclude a listing.",
            "inputSchema": empty_schema(),
        }),
        json!({
            "name": "get_signals",
            "description": "What the user did: jobs they rated (with reasons), jobs they applied to or dismissed, the best and worst scored jobs, and how many jobs Questr found.",
            "inputSchema": empty_schema(),
        }),
        json!({
            "name": "check_search_terms",
            "description": format!("Search the user's sources now with each term, in the plan's places and with its exclusions, and count what it finds: postings, how many Questr does not know yet (new), how many no other term of this call found (onlyThis), and a few examples. Pass the current terms and your candidates together (at most {}); it takes a few seconds per term. Questr attaches these results to ideas that change the terms.", terms::MAX_CHECK),
            "inputSchema": schema_of::<CheckTermsArgs>(),
        }),
        json!({
            "name": "get_applications",
            "description": "What Questr really sent: the newest applications with the cover letter and CV each one used, how it went (submitted or why not) and the employer's replies (confirmation, rejection, interview). Also whether the user has a signature, and their extra documents with sizes.",
            "inputSchema": empty_schema(),
        }),
        json!({
            "name": "get_ideas",
            "description": "Ideas from earlier reviews: the open ones (with ids), and the ones the user applied, discussed or dismissed. Do not suggest a dismissed idea again.",
            "inputSchema": empty_schema(),
        }),
        json!({
            "name": "save_review",
            "description": "Save the review: a summary, a grade per area, new ideas, and open ideas that are done. Call it once. Questr checks every edit against the profile and answers with what it could not take; then fix those and call it again with only them.",
            "inputSchema": schema_of::<SaveReviewArgs>(),
        }),
    ]
}

pub async fn call(app: &AppState, task_id: i64, name: &str, args: Value) -> anyhow::Result<Value> {
    let db = &app.db;
    match name {
        "get_profile" => {
            let p = profile::load(db).await?;
            Ok(tool_text(serde_json::to_string_pretty(&p)?, false))
        }
        "get_search_plan" => Ok(tool_text(
            serde_json::to_string_pretty(&load_plan(db).await?)?,
            false,
        )),
        "get_applications" => Ok(tool_text(
            serde_json::to_string_pretty(&applications(db).await?)?,
            false,
        )),
        "get_signals" => Ok(tool_text(
            serde_json::to_string_pretty(&signals(db).await?)?,
            false,
        )),
        "get_ideas" => {
            let rows: Vec<Row> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
                "{SELECT} WHERE status = 'open' OR resolved_at > ? ORDER BY id DESC LIMIT 60"
            )))
            .bind(now() - 90 * DAY)
            .fetch_all(db)
            .await?;
            let list: Vec<Value> = rows
                .into_iter()
                .map(idea)
                .map(|i| {
                    json!({
                        "id": i.id,
                        "status": i.status,
                        "area": i.area,
                        "title": i.title,
                        "reason": i.reason,
                        "question": i.question,
                    })
                })
                .collect();
            Ok(tool_text(serde_json::to_string_pretty(&list)?, false))
        }
        "check_search_terms" => {
            let a: CheckTermsArgs = match parse_args(args) {
                Ok(a) => a,
                Err(e) => return Ok(e),
            };
            if a.terms.is_empty() || a.terms.len() > terms::MAX_CHECK {
                return Ok(tool_text(format!("Pass 1 to {} terms.", terms::MAX_CHECK), true));
            }
            match terms::check(db, &app.browser, &a.terms).await {
                Ok(checks) => Ok(tool_text(serde_json::to_string_pretty(&checks)?, false)),
                Err(e) => Ok(tool_text(format!("{e:#}"), true)),
            }
        }
        "save_review" => save_review(app, task_id, args).await,
        _ => Ok(tool_text(format!("Unknown tool: {name}"), true)),
    }
}

/// A job the user marked: title, company, status, score.
type MarkedJob = (Option<String>, Option<String>, String, Option<i64>);

async fn signals(db: &SqlitePool) -> anyhow::Result<Value> {
    let ratings: Vec<(Option<String>, Option<String>, String, String)> = sqlx::query_as(
        "SELECT j.title, j.company, r.rating, r.reasons FROM job_ratings r JOIN jobs j ON j.id = r.job_id
         ORDER BY r.at DESC LIMIT 60",
    )
    .fetch_all(db)
    .await?;
    let marked: Vec<MarkedJob> = sqlx::query_as(
        "SELECT title, company, status, score FROM jobs WHERE status IN ('applied', 'dismissed')
         ORDER BY updated_at DESC LIMIT 40",
    )
    .fetch_all(db)
    .await?;
    let scored = |order: &'static str| {
        sqlx::query_as::<_, (Option<String>, Option<String>, Option<i64>, Option<String>)>(
            sqlx::AssertSqlSafe(format!(
                "SELECT title, company, score, score_summary FROM jobs WHERE score IS NOT NULL
                 ORDER BY score {order}, id DESC LIMIT 12"
            )),
        )
        .fetch_all(db)
    };
    let best = scored("DESC").await?;
    let worst = scored("ASC").await?;
    let counts: (i64, i64, i64) = sqlx::query_as(
        "SELECT COUNT(*), COALESCE(SUM(score IS NOT NULL), 0), COALESCE(SUM(score >= 70), 0) FROM jobs",
    )
    .fetch_one(db)
    .await?;
    let job = |t: Option<String>, c: Option<String>| {
        format!(
            "{} at {}",
            t.unwrap_or_else(|| "?".into()),
            c.unwrap_or_else(|| "?".into())
        )
    };
    Ok(json!({
        "jobs": { "found": counts.0, "scored": counts.1, "scoredAtLeast70": counts.2 },
        "ratings": ratings.into_iter().map(|(t, c, rating, reasons)| json!({
            "job": job(t, c),
            "rating": rating,
            "reasons": serde_json::from_str::<Value>(&reasons).unwrap_or(Value::Null),
        })).collect::<Vec<_>>(),
        "marked": marked.into_iter().map(|(t, c, status, score)| json!({
            "job": job(t, c), "status": status, "score": score,
        })).collect::<Vec<_>>(),
        "bestScored": best.into_iter().map(|(t, c, score, summary)| json!({
            "job": job(t, c), "score": score, "summary": summary,
        })).collect::<Vec<_>>(),
        "worstScored": worst.into_iter().map(|(t, c, score, summary)| json!({
            "job": job(t, c), "score": score, "summary": summary,
        })).collect::<Vec<_>>(),
    }))
}

/// An applied job: id, title, company, score.
type AppliedJob = (i64, Option<String>, Option<String>, Option<i64>);

/// The newest applications with the documents they used and how they went,
/// for a review of what employers really see.
async fn applications(db: &SqlitePool) -> anyhow::Result<Value> {
    let jobs: Vec<AppliedJob> = sqlx::query_as(
        "SELECT j.id, j.title, j.company, j.score FROM jobs j
         WHERE EXISTS (SELECT 1 FROM applications a WHERE a.job_id = j.id)
         ORDER BY (SELECT MAX(created_at) FROM applications a WHERE a.job_id = j.id) DESC LIMIT 6",
    )
    .fetch_all(db)
    .await?;
    let mut list = Vec::new();
    for (job_id, title, company, score) in jobs {
        let outcomes: Vec<(String, String)> =
            sqlx::query_as("SELECT outcome, details FROM applications WHERE job_id = ? ORDER BY id")
                .bind(job_id)
                .fetch_all(db)
                .await?;
        let document = |kind: &'static str| {
            sqlx::query_scalar::<_, String>(
                "SELECT data FROM documents WHERE job_id = ? AND kind = ? ORDER BY version DESC LIMIT 1",
            )
            .bind(job_id)
            .bind(kind)
            .fetch_optional(db)
        };
        let parse = |d: Option<String>| d.and_then(|d| serde_json::from_str::<Value>(&d).ok());
        let letter = parse(document("cover_letter").await?);
        let cv = parse(document("cv").await?);
        let replies: Vec<(String, String)> =
            sqlx::query_as("SELECT kind, summary FROM emails WHERE job_id = ? ORDER BY received_at")
                .bind(job_id)
                .fetch_all(db)
                .await?;
        list.push(json!({
            "job": format!("{} at {}", title.unwrap_or_else(|| "?".into()), company.unwrap_or_else(|| "?".into())),
            "score": score,
            "attempts": outcomes.into_iter().map(|(outcome, details)| json!({ "outcome": outcome, "details": details })).collect::<Vec<_>>(),
            "replies": replies.into_iter().map(|(kind, summary)| json!({ "kind": kind, "summary": summary })).collect::<Vec<_>>(),
            "coverLetter": letter,
            "cv": cv,
        }));
    }
    let totals: Vec<(String, i64)> =
        sqlx::query_as("SELECT kind, COUNT(*) FROM emails WHERE job_id IS NOT NULL GROUP BY kind")
            .fetch_all(db)
            .await?;
    let submitted: i64 = sqlx::query_scalar(
        "SELECT COUNT(DISTINCT job_id) FROM applications WHERE outcome IN ('submitted', 'maybe_submitted')",
    )
    .fetch_one(db)
    .await?;
    let extras = crate::extras::list_all(db).await?;
    let signature = crate::signature::load(db).await?.is_some();
    Ok(json!({
        "submitted": submitted,
        "repliesByKind": totals.into_iter().collect::<std::collections::BTreeMap<_, _>>(),
        "hasSignature": signature,
        "extraDocuments": extras.into_iter().map(|d| json!({
            "id": d.id,
            "label": d.label,
            "sizeKb": (d.size + 1023) / 1024,
            "above2Mb": d.too_large,
            "smallCopy": d.small.map(|c| json!({ "sizeKb": (c.size + 1023) / 1024, "approved": c.approved })),
        })).collect::<Vec<_>>(),
        "applications": list,
    }))
}

/// Why an action cannot be applied to the profile and plan as they are, or
/// `None` when it can.
fn check_action(action: &IdeaAction, p: &Profile, terms: &[String]) -> Option<String> {
    match action {
        IdeaAction::Edit { field, find, replace } => {
            if replace.trim().is_empty() {
                return Some(
                    "replace is empty; an idea that removes text needs the user, so ask instead.".into(),
                );
            }
            if find.is_empty() {
                return None;
            }
            match field.get(p).matches(find.as_str()).count() {
                1 => None,
                0 => Some(format!(
                    "find does not occur in the {}; copy the passage exactly.",
                    field.label()
                )),
                n => Some(format!(
                    "find occurs {n} times in the {}; include more text so it is unique.",
                    field.label()
                )),
            }
        }
        IdeaAction::AddSearchTerms { terms: new, remove } => {
            if let Some(gone) = remove
                .iter()
                .find(|r| !terms.iter().any(|o| o.eq_ignore_ascii_case(r.trim())))
            {
                return Some(format!(
                    "the plan has no term \"{gone}\" to remove; copy it exactly."
                ));
            }
            let fresh: Vec<&String> = new
                .iter()
                .filter(|t| !t.trim().is_empty())
                .filter(|t| !terms.iter().any(|o| o.eq_ignore_ascii_case(t.trim())))
                .collect();
            if fresh.is_empty() {
                Some("the plan has these terms already.".into())
            } else if terms.len() - remove.len() + fresh.len() > MAX_TERMS {
                Some(format!(
                    "the search plan holds at most {MAX_TERMS} terms and has {}; remove weaker ones in the same action (remove).",
                    terms.len()
                ))
            } else {
                None
            }
        }
        // Needs the database: see `check_document`.
        IdeaAction::UseSmallerCopy { .. } => None,
    }
}

/// Why Questr cannot offer the smaller copy of a document, or `None` when
/// it can. Makes the copy if there is none yet.
async fn check_document(db: &SqlitePool, document_id: i64) -> anyhow::Result<Option<String>> {
    Ok(match crate::extras::ensure_small(db, document_id).await? {
        None => Some("there is no extra document with this id; take it from get_applications.".into()),
        Some(d) if !d.too_large => Some("this document is not above 2 MB.".into()),
        Some(d) => match d.small {
            None => Some("Questr could not make a smaller copy of it; ask the user for a new scan at 150 to 200 dpi instead, without an action.".into()),
            Some(c) if c.approved => Some("the user approved its smaller copy already.".into()),
            Some(_) => None,
        },
    })
}

async fn save_review(app: &AppState, task_id: i64, args: Value) -> anyhow::Result<Value> {
    let a: SaveReviewArgs = match parse_args(args) {
        Ok(a) => a,
        Err(e) => return Ok(e),
    };
    let db = &app.db;
    let p = profile::load(db).await?;
    let plan = load_plan(db).await?;

    let mut problems = Vec::new();
    let mut evidence: Vec<Vec<TermCheck>> = Vec::new();
    for (i, idea) in a.ideas.iter().enumerate() {
        let mut checks = Vec::new();
        if let Some(IdeaAction::AddSearchTerms { terms: new, remove }) = &idea.action {
            let mut unchecked = Vec::new();
            for t in new.iter().filter(|t| !t.trim().is_empty()) {
                match terms::cached(db, t).await? {
                    Some(c) => checks.push(c),
                    None => unchecked.push(t.as_str()),
                }
            }
            for t in remove {
                checks.extend(terms::cached(db, t).await?);
            }
            if !unchecked.is_empty() {
                problems.push(format!(
                    "idea {} (\"{}\"): check {} with check_search_terms first.",
                    i + 1,
                    idea.title,
                    unchecked.join(", ")
                ));
            }
        }
        evidence.push(checks);
        if !(1..=3).contains(&idea.priority) {
            problems.push(format!(
                "idea {} (\"{}\"): priority is 1, 2 or 3.",
                i + 1,
                idea.title
            ));
        }
        if let Some(why) = idea
            .action
            .as_ref()
            .and_then(|x| check_action(x, &p, &plan.terms))
        {
            problems.push(format!("idea {} (\"{}\"): {why}", i + 1, idea.title));
        }
        if let Some(IdeaAction::UseSmallerCopy { document_id }) = &idea.action
            && let Some(why) = check_document(db, *document_id).await?
        {
            problems.push(format!("idea {} (\"{}\"): {why}", i + 1, idea.title));
        }
    }
    if let Some(g) = a.areas.iter().find(|g| !(1..=5).contains(&g.grade)) {
        problems.push(format!("grade of {:?} is 1 to 5.", g.area));
    }
    if a.ideas.len() > MAX_NEW {
        problems.push(format!("at most {MAX_NEW} new ideas; keep the most useful."));
    }
    let open: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM ideas WHERE status = 'open'")
        .fetch_one(db)
        .await?;
    let still_open = open - a.resolved.len() as i64;
    if still_open + a.ideas.len() as i64 > MAX_OPEN {
        problems.push(format!(
            "there would be {} open ideas, at most {MAX_OPEN}; add fewer or resolve old ones.",
            still_open + a.ideas.len() as i64
        ));
    }
    if !problems.is_empty() {
        return Ok(tool_text(
            format!("Nothing was saved:\n- {}", problems.join("\n- ")),
            true,
        ));
    }

    let t = now();
    for id in &a.resolved {
        sqlx::query("UPDATE ideas SET status = 'resolved', resolved_at = ? WHERE id = ? AND status = 'open'")
            .bind(t)
            .bind(id)
            .execute(db)
            .await?;
    }
    for (idea, checks) in a.ideas.iter().zip(&evidence) {
        sqlx::query(
            "INSERT INTO ideas (task_id, area, priority, title, reason, question, action, evidence, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(task_id)
        .bind(idea.area.as_str())
        .bind(idea.priority as i64)
        .bind(idea.title.trim())
        .bind(idea.reason.trim())
        .bind(idea.question.as_deref().map(str::trim).filter(|q| !q.is_empty()))
        .bind(idea.action.as_ref().map(serde_json::to_string).transpose()?)
        .bind((!checks.is_empty()).then(|| serde_json::to_string(checks)).transpose()?)
        .bind(t)
        .execute(db)
        .await?;
    }
    store_state(
        db,
        &ReviewState {
            reviewed_at: Some(t),
            summary: Some(a.summary.trim().to_string()),
            areas: a.areas,
        },
    )
    .await?;
    let n = a.ideas.len();
    sqlx::query("UPDATE tasks SET result = ? WHERE id = ?")
        .bind(format!("{n} new idea{}", if n == 1 { "" } else { "s" }))
        .bind(task_id)
        .execute(db)
        .await?;
    app.events.send(Event::IdeasChanged);
    Ok(tool_text(
        format!("Saved {n} ideas. End now with a one-line summary."),
        false,
    ))
}

// ---------------------------------------------------------------- API

pub async fn view(db: &SqlitePool) -> anyhow::Result<IdeasView> {
    let state = load_state(db).await?;
    let mut ideas = open_ideas(db).await?;
    let closed: Vec<Row> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} WHERE status != 'open' AND resolved_at > ? ORDER BY resolved_at DESC LIMIT 20"
    )))
    .bind(now() - 30 * DAY)
    .fetch_all(db)
    .await?;
    ideas.extend(closed.into_iter().map(idea));
    let mut with_documents = Vec::with_capacity(ideas.len());
    for i in ideas {
        with_documents.push(with_document(db, i).await?);
    }
    let ideas = with_documents;
    Ok(IdeasView {
        ideas,
        areas: state.areas,
        summary: state.summary,
        reviewed_at: state.reviewed_at,
        task: latest_task(db).await?,
        paused: crate::settings::paused(db).await?,
    })
}

pub async fn get(State(app): State<AppState>) -> ApiResult<Json<IdeasView>> {
    Ok(Json(view(&app.db).await?))
}

/// Asks for a review now.
pub async fn review(State(app): State<AppState>) -> ApiResult<Json<IdeasView>> {
    if !active_task(&app.db).await? {
        tasks::create(&app.db, TaskKind::Ideas, None, None).await?;
        app.scanner.wake();
    }
    app.events.send(Event::IdeasChanged);
    Ok(Json(view(&app.db).await?))
}

async fn open_idea(db: &SqlitePool, id: i64) -> ApiResult<Idea> {
    match load_idea(db, id).await? {
        None => Err(ApiError::not_found("No such idea.")),
        Some((i, _)) if i.status != "open" => Err(ApiError::bad_request("This idea is no longer open.")),
        Some((i, _)) => Ok(i),
    }
}

async fn close(db: &SqlitePool, id: i64, status: &str, undo: Option<&Undo>) -> anyhow::Result<()> {
    sqlx::query("UPDATE ideas SET status = ?, undo = ?, resolved_at = ? WHERE id = ?")
        .bind(status)
        .bind(undo.map(serde_json::to_string).transpose()?)
        .bind(now())
        .bind(id)
        .execute(db)
        .await?;
    Ok(())
}

/// Makes the idea's change.
pub async fn apply(State(app): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<IdeasView>> {
    let db = &app.db;
    let idea = open_idea(db, id).await?;
    let Some(action) = &idea.action else {
        return Err(ApiError::bad_request("This idea has no change to apply."));
    };
    let mut p = profile::load(db).await?;
    let mut plan = load_plan(db).await?;
    if let Some(why) = check_action(action, &p, &plan.terms) {
        return Err(ApiError::bad_request(format!(
            "The profile has changed since this idea was written ({why}) Discuss it with the Assistant instead."
        )));
    }
    let undo = match action {
        IdeaAction::Edit { field, find, replace } => {
            let before = field.get(&p).to_string();
            let after = if find.is_empty() {
                let base = before.trim_end();
                if base.is_empty() {
                    replace.trim().to_string()
                } else {
                    format!("{base}\n\n{}", replace.trim())
                }
            } else {
                before.replacen(find.as_str(), replace, 1)
            };
            field.set(&mut p, after.clone());
            profile::save(db, &p).await?;
            app.events.send(Event::ProfileChanged);
            Undo::Edit {
                field: *field,
                before,
                after,
            }
        }
        IdeaAction::AddSearchTerms { terms, remove } => {
            let mut removed = Vec::new();
            plan.terms.retain(|t| {
                let out = remove.iter().any(|r| r.trim().eq_ignore_ascii_case(t));
                if out {
                    removed.push(t.clone());
                }
                !out
            });
            let mut added = Vec::new();
            for t in terms.iter().map(|t| t.trim()).filter(|t| !t.is_empty()) {
                if !plan.terms.iter().any(|o| o.eq_ignore_ascii_case(t)) {
                    plan.terms.push(t.to_string());
                    added.push(t.to_string());
                }
            }
            save_plan(db, &plan).await?;
            app.events.send(Event::SourcesChanged);
            Undo::AddSearchTerms {
                terms: added,
                removed,
            }
        }
        IdeaAction::UseSmallerCopy { document_id } => {
            if !crate::extras::set_small_approved(db, *document_id, true).await? {
                return Err(ApiError::bad_request(
                    "This document or its smaller copy is gone. Upload it again on the Profile page.",
                ));
            }
            app.events.send(Event::ProfileChanged);
            Undo::UseSmallerCopy {
                document_id: *document_id,
            }
        }
    };
    close(db, id, "applied", Some(&undo)).await?;
    app.events.send(Event::IdeasChanged);
    Ok(Json(view(db).await?))
}

/// Takes an applied change back, if nothing changed the same place since.
pub async fn undo(State(app): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<IdeasView>> {
    let db = &app.db;
    let Some((idea, Some(undo))) = load_idea(db, id).await? else {
        return Err(ApiError::not_found("Nothing to undo."));
    };
    if idea.status != "applied" {
        return Err(ApiError::bad_request("Nothing to undo."));
    }
    match serde_json::from_str::<Undo>(&undo)? {
        Undo::Edit { field, before, after } => {
            let mut p = profile::load(db).await?;
            if field.get(&p) != after {
                return Err(ApiError::bad_request(format!(
                    "The {} has changed since, so this cannot be undone here. The Assistant can help.",
                    field.label()
                )));
            }
            field.set(&mut p, before);
            profile::save(db, &p).await?;
            app.events.send(Event::ProfileChanged);
        }
        Undo::AddSearchTerms { terms, removed } => {
            let mut plan = load_plan(db).await?;
            plan.terms.retain(|t| !terms.contains(t));
            for t in removed {
                if !plan.terms.iter().any(|o| o.eq_ignore_ascii_case(&t)) {
                    plan.terms.push(t);
                }
            }
            if plan.terms.len() > MAX_TERMS {
                return Err(ApiError::bad_request(
                    "The search terms have changed since, so this cannot be undone here. Change them under Job search.",
                ));
            }
            save_plan(db, &plan).await?;
            app.events.send(Event::SourcesChanged);
        }
        Undo::UseSmallerCopy { document_id } => {
            crate::extras::set_small_approved(db, document_id, false).await?;
            app.events.send(Event::ProfileChanged);
        }
    }
    sqlx::query("UPDATE ideas SET status = 'open', undo = NULL, resolved_at = NULL WHERE id = ?")
        .bind(id)
        .execute(db)
        .await?;
    app.events.send(Event::IdeasChanged);
    Ok(Json(view(db).await?))
}

pub async fn dismiss(State(app): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<IdeasView>> {
    open_idea(&app.db, id).await?;
    close(&app.db, id, "dismissed", None).await?;
    app.events.send(Event::IdeasChanged);
    Ok(Json(view(&app.db).await?))
}

#[derive(Deserialize, TS, Default)]
#[serde(default, rename_all = "camelCase")]
#[ts(export)]
pub struct DiscussRequest {
    /// The user's answer to the idea's question, if they wrote one.
    pub answer: Option<String>,
    /// Continue this chat instead of starting a fresh one: the improvement
    /// wizard sends all its answers to one chat.
    #[ts(optional)]
    pub chat_id: Option<i64>,
}

#[derive(Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DiscussResponse {
    pub chat_id: i64,
}

/// Opens a chat with the Assistant about the idea.
pub async fn discuss(
    State(app): State<AppState>,
    Path(id): Path<i64>,
    Json(req): Json<DiscussRequest>,
) -> ApiResult<Json<DiscussResponse>> {
    let idea = open_idea(&app.db, id).await?;
    let wizard = req.chat_id.is_some();
    let chat_id = match req.chat_id {
        Some(id) if crate::assistant::is_page_chat(&app.db, id).await? => id,
        Some(_) => return Err(ApiError::not_found("No such chat.")),
        None => crate::assistant::fresh_chat(&app)
            .await
            .map_err(|e| ApiError::bad_request(format!("{e:#}")))?,
    };
    let answer = req.answer.as_deref().map(str::trim).filter(|a| !a.is_empty());
    let text = match answer {
        Some(a) => a.to_string(),
        None => format!("Let's talk about this idea: {}", idea.title),
    };
    let change = match &idea.action {
        Some(IdeaAction::Edit { field, find, replace }) => format!(
            "\nThe change Questr proposed for the {}: replace \"{find}\" with \"{replace}\".",
            field.label()
        ),
        Some(IdeaAction::AddSearchTerms { terms, remove }) => {
            let out = if remove.is_empty() {
                String::new()
            } else {
                format!(" and take out {}", remove.join(", "))
            };
            let numbers: Vec<String> = idea
                .evidence
                .iter()
                .map(|c| format!("{}: {} postings, {} new", c.term, c.found, c.new))
                .collect();
            format!(
                "\nThe change Questr proposed: add the search terms {}{out}.{}",
                terms.join(", "),
                if numbers.is_empty() {
                    String::new()
                } else {
                    format!(" What they find now: {}.", numbers.join("; "))
                }
            )
        }
        Some(IdeaAction::UseSmallerCopy { .. }) => "\nThe change Questr proposed: let applications use the smaller copy it made of this document (the user can open it on the Ideas or the Profile page and approve it there).".to_string(),
        None => String::new(),
    };
    let source = if wizard {
        "the user goes through the ideas one by one in the improvement wizard and does not watch this chat. They answer this idea"
    } else {
        "the user comes from the Ideas page, about this idea"
    };
    let context = format!(
        "[Questr: {source}.\nIdea: {}\nWhy: {}{}{}\n{} Help them with it: use what they tell you, change the profile or the search the usual way (each change can be undone), and {}. Keep it short.]",
        idea.title,
        idea.reason,
        idea.question
            .as_deref()
            .map(|q| format!("\nQuestion to the user: {q}"))
            .unwrap_or_default(),
        change,
        if answer.is_some() {
            "The message below is their answer."
        } else {
            "They want to talk about it."
        },
        if wizard {
            "use what is there without asking back; reply in one sentence. More answers may follow in this chat"
        } else {
            "ask when facts are missing"
        },
    );
    app.assistant
        .send(
            chat_id,
            Message {
                text,
                job_id: None,
                attachment: None,
                context: Some(context),
            },
        )
        .await
        .map_err(|e| ApiError::bad_request(format!("{e:#}")))?;
    close(&app.db, id, "discussed", None).await?;
    app.events.send(Event::IdeasChanged);
    Ok(Json(DiscussResponse { chat_id }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(cv: &str) -> Profile {
        Profile {
            master_cv: cv.into(),
            ..Default::default()
        }
    }

    fn edit(find: &str, replace: &str) -> IdeaAction {
        IdeaAction::Edit {
            field: ProfileField::MasterCv,
            find: find.into(),
            replace: replace.into(),
        }
    }

    #[test]
    fn edits_must_match_once() {
        let p = profile("Role A: built a tool. Role B: built a tool.");
        assert!(check_action(&edit("Role A: built a tool.", "x"), &p, &[]).is_none());
        assert!(
            check_action(&edit("built a tool.", "x"), &p, &[])
                .unwrap()
                .contains("2 times")
        );
        assert!(
            check_action(&edit("Role C", "x"), &p, &[])
                .unwrap()
                .contains("does not occur")
        );
        assert!(check_action(&edit("", "appended"), &p, &[]).is_none());
        assert!(check_action(&edit("Role A", " "), &p, &[]).is_some());
    }

    #[test]
    fn search_terms_respect_the_limit() {
        let p = Profile::default();
        let five: Vec<String> = (0..5).map(|i| format!("Term {i}")).collect();
        let add = |t: &[&str]| IdeaAction::AddSearchTerms {
            terms: t.iter().map(|s| s.to_string()).collect(),
            remove: Vec::new(),
        };
        assert!(check_action(&add(&["DevOps Engineer"]), &p, &five).is_none());
        assert!(
            check_action(&add(&["A", "B"]), &p, &five)
                .unwrap()
                .contains("at most")
        );
        assert!(
            check_action(&add(&["term 0"]), &p, &five)
                .unwrap()
                .contains("already")
        );
        let swap = |t: &[&str], r: &[&str]| IdeaAction::AddSearchTerms {
            terms: t.iter().map(|s| s.to_string()).collect(),
            remove: r.iter().map(|s| s.to_string()).collect(),
        };
        assert!(check_action(&swap(&["A", "B"], &["Term 1"]), &p, &five).is_none());
        assert!(
            check_action(&swap(&["A"], &["Nope"]), &p, &five)
                .unwrap()
                .contains("no term")
        );
    }
}
