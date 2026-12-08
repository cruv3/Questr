//! The MCP tools of the Assistant. `mcp.rs` serves them on the chat's URL.

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::AppState;
use crate::db::now;
use crate::documents::{self, DocumentKind};
use crate::jobs::{self, LogKind, StepKind};
use crate::mcp::{empty_schema, parse_args, schema_of, tool_text};
use crate::profile;
use crate::sources;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct UpdateProfileArgs {
    /// What changed, in a few words, in the language the user writes in.
    /// The user sees it in the chat next to an Undo button.
    summary: String,
    name: Option<String>,
    email: Option<String>,
    phone: Option<String>,
    /// City or full postal address.
    address: Option<String>,
    /// Website, LinkedIn, GitHub, one per line.
    links: Option<String>,
    /// The complete new master CV (Markdown). Replaces the old one.
    master_cv: Option<String>,
    /// The complete new text: roles, places, remote, salary, exclusions.
    preferences: Option<String>,
    /// The complete new text on how documents should sound.
    writing_style: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct JobArgs {
    job_id: i64,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddJobArgs {
    /// The link of the job posting.
    url: String,
}

#[derive(Deserialize, JsonSchema, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DocumentChoice {
    CoverLetter,
    Cv,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct RewriteArgs {
    job_id: i64,
    documents: Vec<DocumentChoice>,
    /// What the writer should do differently this time, in English.
    note: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddSourceArgs {
    /// The address of a job site or a company's career page.
    url: String,
}

pub fn tools() -> Vec<Value> {
    vec![
        json!({
            "name": "get_profile",
            "description": "The user's profile: contact data, master CV, job preferences and writing style.",
            "inputSchema": empty_schema(),
        }),
        json!({
            "name": "update_profile",
            "description": "Change the user's profile. Pass only the fields that change, each as its complete new text (not a diff). One call per change the user asked for; the user can undo each call.",
            "inputSchema": schema_of::<UpdateProfileArgs>(),
        }),
        json!({
            "name": "list_jobs",
            "description": "The user's jobs, newest first: id, title, company, score and status.",
            "inputSchema": empty_schema(),
        }),
        json!({
            "name": "get_job",
            "description": "One job: link, posting text, score with pros and cons, and the text of its newest cover letter and CV.",
            "inputSchema": schema_of::<JobArgs>(),
        }),
        json!({
            "name": "add_job",
            "description": "Add a job posting by its link. Questr reads it, scores it and writes a cover letter and CV in the background.",
            "inputSchema": schema_of::<AddJobArgs>(),
        }),
        json!({
            "name": "save_general_cv",
            "description": "Save a general CV that belongs to no job, for example for recruiters or job fairs, built from the master CV. Questr renders it as a PDF, keeps every version and shows the user a link. It replies with the page count; two pages is the aim, so shorten and save again if it has more.",
            "inputSchema": schema_of::<documents::Cv>(),
        }),
        json!({
            "name": "rewrite_documents",
            "description": "Have Questr write the cover letter and/or CV of a job: the first version when the user wants to apply, or a new version. Update the profile first if the user's wish should hold for all jobs (for example the writing style); use the note for this job only.",
            "inputSchema": schema_of::<RewriteArgs>(),
        }),
        json!({
            "name": "get_search_plan",
            "description": "What Questr's job search looks for: search terms, places and exclusions, plus the sources (job sites) it searches and their state.",
            "inputSchema": empty_schema(),
        }),
        json!({
            "name": "save_search_plan",
            "description": "Replace the search plan. Every source runs each term in each place, on a schedule. The user sees the plan on the Sources page.",
            "inputSchema": schema_of::<sources::SearchPlan>(),
        }),
        json!({
            "name": "add_source",
            "description": "Add a job site to search, by its address. Questr knows some sites (Bundesagentur für Arbeit, Arbeitnow); for any other an agent first learns how to read it, and Questr checks the result before it searches there. The Sources page shows the progress.",
            "inputSchema": schema_of::<AddSourceArgs>(),
        }),
    ]
}

pub async fn call(app: &AppState, chat_id: i64, name: &str, args: Value) -> anyhow::Result<Value> {
    match name {
        "get_profile" => get_profile(app).await,
        "update_profile" => update_profile(app, chat_id, args).await,
        "list_jobs" => list_jobs(app).await,
        "get_job" => get_job(app, args).await,
        "add_job" => add_job(app, args).await,
        "rewrite_documents" => rewrite_documents(app, args).await,
        "save_general_cv" => save_general_cv(app, chat_id, args).await,
        "get_search_plan" => get_search_plan(app).await,
        "save_search_plan" => save_search_plan(app, args).await,
        "add_source" => add_source(app, args).await,
        _ => Ok(tool_text(format!("Unknown tool: {name}"), true)),
    }
}

async fn get_profile(app: &AppState) -> anyhow::Result<Value> {
    let profile = profile::load(&app.db).await?;
    let mut text = serde_json::to_string_pretty(&profile)?;
    if profile.is_empty() {
        text.push_str("\n\nThe profile is still empty.");
    }
    Ok(tool_text(text, false))
}

async fn update_profile(app: &AppState, chat_id: i64, args: Value) -> anyhow::Result<Value> {
    let a: UpdateProfileArgs = match parse_args(args) {
        Ok(a) => a,
        Err(e) => return Ok(e),
    };
    if a.summary.trim().is_empty() {
        return Ok(tool_text("Give a short summary of the change.", true));
    }
    let mut fields = Map::new();
    let pairs = [
        ("name", a.name),
        ("email", a.email),
        ("phone", a.phone),
        ("address", a.address),
        ("links", a.links),
        ("masterCv", a.master_cv),
        ("preferences", a.preferences),
        ("writingStyle", a.writing_style),
    ];
    for (key, value) in pairs {
        if let Some(value) = value {
            fields.insert(key.to_string(), Value::String(value.trim().to_string()));
        }
    }
    if fields.is_empty() {
        return Ok(tool_text("Pass at least one field to change.", true));
    }
    match super::change_profile(app, Some(chat_id), a.summary.trim(), fields).await? {
        Some(_) => Ok(tool_text(
            "Saved. The user sees the change in the chat and can undo it.",
            false,
        )),
        None => Ok(tool_text(
            "Nothing changed: the profile already says this.",
            false,
        )),
    }
}

async fn list_jobs(app: &AppState) -> anyhow::Result<Value> {
    type Row = (
        i64,
        String,
        Option<String>,
        Option<String>,
        Option<String>,
        String,
        Option<i64>,
        Option<String>,
    );
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT id, url, title, company, location, status, score, score_summary
         FROM jobs ORDER BY id DESC LIMIT 100",
    )
    .fetch_all(&app.db)
    .await?;
    if rows.is_empty() {
        return Ok(tool_text("There are no jobs yet.", false));
    }
    let jobs: Vec<Value> = rows
        .into_iter()
        .map(|(id, url, title, company, location, status, score, summary)| {
            json!({
                "id": id, "url": url, "title": title, "company": company, "location": location,
                "status": status, "score": score, "scoreSummary": summary,
            })
        })
        .collect();
    Ok(tool_text(serde_json::to_string_pretty(&jobs)?, false))
}

async fn get_job(app: &AppState, args: Value) -> anyhow::Result<Value> {
    let a: JobArgs = match parse_args(args) {
        Ok(a) => a,
        Err(e) => return Ok(e),
    };
    let Some(detail) = jobs::job_detail(&app.db, a.job_id).await? else {
        return Ok(tool_text("There is no job with this id.", true));
    };
    let mut documents = Map::new();
    for kind in ["cover_letter", "cv"] {
        let doc: Option<(i64, String, i64)> = sqlx::query_as(
            "SELECT version, data, pages FROM documents WHERE job_id = ? AND kind = ? ORDER BY version DESC LIMIT 1",
        )
        .bind(a.job_id)
        .bind(kind)
        .fetch_optional(&app.db)
        .await?;
        if let Some((version, data, pages)) = doc {
            let data: Value = serde_json::from_str(&data).unwrap_or(Value::Null);
            documents.insert(
                kind.to_string(),
                json!({ "version": version, "pages": pages, "content": data }),
            );
        }
    }
    let job = &detail.job;
    let running = detail.runs.iter().any(|r| r.status.is_active());
    let value = json!({
        "id": job.id,
        "url": job.url,
        "title": job.title,
        "company": job.company,
        "location": job.location,
        "status": job.status,
        "language": detail.language,
        "description": detail.description,
        "score": job.score,
        "scoreSummary": job.score_summary,
        "pros": detail.pros,
        "cons": detail.cons,
        "pipelineRunning": running,
        "documents": documents,
    });
    Ok(tool_text(serde_json::to_string_pretty(&value)?, false))
}

async fn add_job(app: &AppState, args: Value) -> anyhow::Result<Value> {
    let a: AddJobArgs = match parse_args(args) {
        Ok(a) => a,
        Err(e) => return Ok(e),
    };
    match jobs::insert_job(app, &a.url).await? {
        Err(message) => Ok(tool_text(message, true)),
        Ok((job_id, true)) => Ok(tool_text(
            format!("This job is already in the list (job id {job_id})."),
            false,
        )),
        Ok((job_id, false)) => Ok(tool_text(
            format!(
                "Added as job id {job_id}. Questr reads and scores it in the background; this takes a few minutes. Cover letter and CV are written when the user wants to apply (rewrite_documents)."
            ),
            false,
        )),
    }
}

async fn rewrite_documents(app: &AppState, args: Value) -> anyhow::Result<Value> {
    let a: RewriteArgs = match parse_args(args) {
        Ok(a) => a,
        Err(e) => return Ok(e),
    };
    let kinds: Vec<StepKind> = [
        (DocumentChoice::CoverLetter, StepKind::CoverLetter),
        (DocumentChoice::Cv, StepKind::Cv),
    ]
    .into_iter()
    .filter(|(choice, _)| a.documents.contains(choice))
    .map(|(_, kind)| kind)
    .collect();
    if kinds.is_empty() {
        return Ok(tool_text("Choose at least one document.", true));
    }
    let row: Option<(bool,)> = sqlx::query_as("SELECT description IS NOT NULL FROM jobs WHERE id = ?")
        .bind(a.job_id)
        .fetch_optional(&app.db)
        .await?;
    match row {
        None => return Ok(tool_text("There is no job with this id.", true)),
        Some((false,)) => {
            return Ok(tool_text(
                "This job has not been read and scored yet, so there is nothing to rewrite.",
                true,
            ));
        }
        Some((true,)) => {}
    }
    let active: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM runs WHERE job_id = ? AND status IN ('queued', 'running'))",
    )
    .bind(a.job_id)
    .fetch_one(&app.db)
    .await?;
    if active {
        return Ok(tool_text(
            "Questr is already working on this job. Try again when it is done.",
            true,
        ));
    }
    let note = a.note.as_deref().map(str::trim).filter(|n| !n.is_empty());
    jobs::create_run_with(&app.db, a.job_id, &kinds, note).await?;
    app.events.job_changed(a.job_id);
    app.pipeline.wake();
    Ok(tool_text(
        "Queued. The new version appears on the job's page in a few minutes; you need not wait for it.",
        false,
    ))
}

async fn save_general_cv(app: &AppState, chat_id: i64, args: Value) -> anyhow::Result<Value> {
    let kind = DocumentKind::Cv;
    let data = match documents::parse(kind, &args) {
        Ok(data) => data,
        Err(message) => return Ok(tool_text(message, true)),
    };
    let render_data = data.clone();
    let rendered = match tokio::task::spawn_blocking(move || documents::render(kind, &render_data)).await? {
        Ok(r) => r,
        Err(message) => return Ok(tool_text(message, true)),
    };
    let (id, version): (i64, i64) = sqlx::query_as(
        "INSERT INTO profile_documents (kind, version, data, pdf, pages, chat_id, created_at)
         VALUES (?, (SELECT COALESCE(MAX(version), 0) + 1 FROM profile_documents WHERE kind = ?), ?, ?, ?, ?, ?)
         RETURNING id, version",
    )
    .bind(kind.as_str())
    .bind(kind.as_str())
    .bind(data.to_string())
    .bind(&rendered.pdf)
    .bind(rendered.pages as i64)
    .bind(chat_id)
    .bind(now())
    .fetch_one(&app.db)
    .await?;
    let pages = rendered.pages;
    app.assistant
        .log_link(
            chat_id,
            LogKind::Document,
            &format!(
                "General CV, version {version} ({pages} page{})",
                if pages == 1 { "" } else { "s" }
            ),
            &crate::profile::cv_pdf_url(id),
        )
        .await;
    app.events.send(crate::events::Event::ProfileChanged);
    let max = kind.max_pages();
    let text = if pages > max {
        format!(
            "Saved as version {version}, but it has {pages} pages; aim for {max}. Shorten it and save again."
        )
    } else {
        format!(
            "Saved as version {version} with {pages} page(s). The user sees a link to the PDF in the chat and on the Profile page."
        )
    };
    Ok(tool_text(text, false))
}

async fn get_search_plan(app: &AppState) -> anyhow::Result<Value> {
    let view = sources::view(app).await?;
    let list: Vec<Value> = view
        .sources
        .iter()
        .map(|s| {
            json!({
                "name": s.name,
                "url": s.url,
                "status": s.status,
                "statusDetail": s.status_detail,
                "enabled": s.enabled,
                "jobsFound": s.jobs,
            })
        })
        .collect();
    let known: Vec<Value> = view
        .presets
        .iter()
        .map(|p| json!({ "name": p.name, "url": p.url, "description": p.description }))
        .collect();
    Ok(tool_text(
        serde_json::to_string_pretty(&json!({
            "plan": view.plan,
            "sources": list,
            "knownSitesNotAdded": known,
            "scanEveryHours": view.interval_hours,
            "documentsFromScore": view.min_score,
        }))?,
        false,
    ))
}

async fn save_search_plan(app: &AppState, args: Value) -> anyhow::Result<Value> {
    let mut plan: sources::SearchPlan = match parse_args(args) {
        Ok(a) => a,
        Err(e) => return Ok(e),
    };
    if let Err(message) = plan.validate() {
        return Ok(tool_text(message, true));
    }
    sources::save_plan(&app.db, &plan).await?;
    app.events.send(crate::events::Event::SourcesChanged);
    app.scanner.wake();
    let searches = plan.terms.len() * plan.places.len().max(1);
    Ok(tool_text(
        format!(
            "Saved: {searches} searches per source. Questr searches on its schedule; the Sources page has a button to search now."
        ),
        false,
    ))
}

async fn add_source(app: &AppState, args: Value) -> anyhow::Result<Value> {
    let a: AddSourceArgs = match parse_args(args) {
        Ok(a) => a,
        Err(e) => return Ok(e),
    };
    match sources::add_source(app, None, Some(&a.url)).await {
        Err(message) => Ok(tool_text(message, true)),
        Ok((_, true)) => Ok(tool_text("This source is already there.", false)),
        Ok((id, false)) => {
            let row = sources::source(&app.db, id).await?;
            let learning = row.is_some_and(|r| r.status == "learning");
            Ok(tool_text(
                if learning {
                    "Added. An agent now learns how to read this site, which takes a few minutes; the Sources page shows the progress. Questr searches it once the check passed."
                } else {
                    "Added. Questr knows this site and searches it right away."
                },
                false,
            ))
        }
    }
}
