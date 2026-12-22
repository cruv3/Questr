//! Questr's own MCP server for the agent (Streamable HTTP, JSON responses
//! only). Every step and every Assistant chat gets its own URL,
//! `/mcp/{token}`, so each tool call is tied to one step (and its job) or one
//! chat. Each sees only the tools it needs.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use schemars::JsonSchema;
use schemars::generate::SchemaSettings;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::AppState;
use crate::apply;
use crate::assessment::{self, RequirementMatch};
use crate::assistant;
use crate::db::now;
use crate::documents::{self, DocumentKind};
use crate::format::ApplicationFormat;
use crate::jobs::{self, StepKind};
use crate::mail::{self, MailAccess, tools::Scope as MailScope};
use crate::profile;
use crate::review::DocumentReview;
use crate::sources::{self, tasks};

/// The step a request belongs to.
struct StepContext {
    reviewing: bool,
    format: ApplicationFormat,
    token: String,
    step_id: i64,
    job_id: i64,
    kind: StepKind,
}

/// Who calls: a running pipeline step, a source task or an Assistant chat.
enum Caller {
    Step(StepContext),
    Task(tasks::TaskContext),
    Chat { chat_id: i64 },
}

async fn caller(app: &AppState, token: &str) -> anyhow::Result<Option<Caller>> {
    let row: Option<(i64, i64, String, bool, Option<String>)> = sqlx::query_as(
        "SELECT s.id, r.job_id, s.kind, COALESCE(d.reviewing,0),
            CASE WHEN s.kind='cover_letter' THEN j.description END
         FROM steps s JOIN runs r ON r.id = s.run_id JOIN jobs j ON j.id=r.job_id
         LEFT JOIN writing_drafts d ON d.step_id=s.id
         WHERE s.token = ? AND s.status = 'running'",
    )
    .bind(token)
    .fetch_optional(&app.db)
    .await?;
    if let Some((step_id, job_id, kind, reviewing, description)) = row {
        return Ok(StepKind::parse(&kind).map(|kind| {
            Caller::Step(StepContext {
                token: token.to_owned(),
                reviewing,
                format: crate::format::detect(description.as_deref().unwrap_or_default()),
                step_id,
                job_id,
                kind,
            })
        }));
    }
    let task: Option<(i64, String, Option<i64>)> =
        sqlx::query_as("SELECT id, kind, source_id FROM tasks WHERE token = ? AND status = 'running'")
            .bind(token)
            .fetch_optional(&app.db)
            .await?;
    if let Some((task_id, kind, source_id)) = task {
        return Ok(tasks::TaskKind::parse(&kind).map(|kind| {
            Caller::Task(tasks::TaskContext {
                task_id,
                kind,
                source_id,
            })
        }));
    }
    let chat: Option<i64> = sqlx::query_scalar("SELECT id FROM chats WHERE token = ?")
        .bind(token)
        .fetch_optional(&app.db)
        .await?;
    Ok(chat.map(|chat_id| Caller::Chat { chat_id }))
}

pub async fn post(
    State(app): State<AppState>,
    Path(token): Path<String>,
    Json(msg): Json<Value>,
) -> Response {
    let caller = match caller(&app, &token).await {
        Ok(Some(caller)) => caller,
        Ok(None) => return (StatusCode::NOT_FOUND, "unknown or finished step").into_response(),
        Err(err) => {
            tracing::error!("mcp: {err:#}");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
    let Some(id) = msg.get("id").cloned() else {
        // Notifications (for example notifications/initialized) get no body.
        return StatusCode::ACCEPTED.into_response();
    };
    let params = msg.get("params").cloned().unwrap_or(Value::Null);

    let instructions = match &caller {
        Caller::Step(ctx) if ctx.kind == StepKind::Apply => {
            "Questr's data for this application: the profile, the job, the documents to upload, saved answers and site notes. Ask the user and report the result only through these tools."
        }
        Caller::Step(_) => {
            "Questr's data: the user's profile and the job you work on. Read and save only through these tools."
        }
        Caller::Task(_) => "Questr's data for this task. Read and save only through these tools.",
        Caller::Chat { .. } => {
            "Questr's data: the user's profile and jobs. Read and change them only through these tools."
        }
    };
    // Mail tools, as far as this caller may use mail (checked again on
    // every call, so a change in the settings counts at once).
    let mail = match mail_scope(&app, &caller).await {
        Ok(m) => m,
        Err(err) => {
            tracing::error!("mcp: {err:#}");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    let result = match method {
        "initialize" => Ok(json!({
            "protocolVersion": params.get("protocolVersion").cloned().unwrap_or(json!("2025-06-18")),
            "capabilities": { "tools": {} },
            "serverInfo": { "name": "questr", "version": env!("CARGO_PKG_VERSION") },
            "instructions": instructions,
        })),
        "ping" => Ok(json!({})),
        "tools/list" => {
            let mut tools = match &caller {
                Caller::Step(ctx) => tools_for(ctx.kind, ctx.reviewing, ctx.format),
                Caller::Task(ctx) => tasks::tools(ctx.kind),
                Caller::Chat { .. } => assistant::tools::tools(),
            };
            if app.browser.has_turn(&token) {
                tools.push(crate::browser::sign_in::tool());
            }
            tools.extend(mail::tools::list(mail.0));
            Ok(json!({ "tools": tools }))
        }
        "tools/call" if params["name"] == "sign_in" && app.browser.has_turn(&token) => {
            let origin = params["arguments"]["origin"].as_str().unwrap_or_default();
            let company = params["arguments"]["company"].as_str();
            let outcome = app.browser.auto_sign_in(&app.db, &token, origin, company).await;
            Ok(tool_text(outcome.message, false))
        }
        "tools/call" => Ok(match &caller {
            _ if params
                .get("name")
                .and_then(Value::as_str)
                .is_some_and(|n| n.starts_with("mail_")) =>
            {
                call_mail_tool(&app, mail, &params).await
            }
            Caller::Step(ctx) => call_tool(&app, ctx, &params).await,
            Caller::Task(ctx) => call_task_tool(&app, ctx, &params).await,
            Caller::Chat { chat_id } => call_chat_tool(&app, *chat_id, &params).await,
        }),
        _ => Err((-32601, format!("method not found: {method}"))),
    };
    let body = match result {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err((code, message)) => {
            json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
        }
    };
    Json(body).into_response()
}

pub async fn get() -> StatusCode {
    // No server-initiated stream.
    StatusCode::METHOD_NOT_ALLOWED
}

// ---------------------------------------------------------------- tools

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct JobDetailsArgs {
    /// The job title as the posting writes it.
    title: String,
    company: String,
    /// City, region or "Remote".
    #[serde(default)]
    location: Option<String>,
    /// Language of the posting as an ISO 639-1 code, for example "de" or "en".
    language: String,
    /// The full posting as plain text: tasks, requirements, benefits, contact.
    description: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ScoreArgs {
    /// 0 to 100: how well the job fits the user's profile and preferences.
    score: i64,
    /// One sentence that explains the score, in English.
    summary: String,
    /// Short points that speak for the job, in English.
    pros: Vec<String>,
    /// Short points that speak against it, in English.
    cons: Vec<String>,
    /// One to five distinct job requirements, most important first.
    #[schemars(length(min = 1, max = 5))]
    requirements: Vec<RequirementMatch>,
}

pub(crate) fn schema_of<T: JsonSchema>() -> Value {
    // Inline everything: some tool callers do not follow `$ref`.
    let generator = SchemaSettings::draft2020_12()
        .with(|s| s.inline_subschemas = true)
        .into_generator();
    let mut schema = serde_json::to_value(generator.into_root_schema_for::<T>()).unwrap_or_default();
    if let Some(obj) = schema.as_object_mut() {
        obj.remove("$schema");
        obj.remove("title");
    }
    schema
}

pub(crate) fn empty_schema() -> Value {
    json!({ "type": "object", "properties": {} })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ShortAnswer {
    language: String,
    /// Only the requested answer in one plain-text paragraph. No salutation, subject or closing.
    answer: String,
}

fn tools_for(kind: StepKind, reviewing: bool, format: ApplicationFormat) -> Vec<Value> {
    let mut tools = vec![
        json!({
            "name": "get_profile",
            "description": "The user's profile: contact data, master CV, job preferences and writing style. The only source of facts about the user.",
            "inputSchema": empty_schema(),
        }),
        json!({
            "name": "get_job",
            "description": "The job this step is about: link, details, posting text and score (as far as known).",
            "inputSchema": empty_schema(),
        }),
    ];
    if reviewing {
        tools.push(json!({
            "name":"submit_review",
            "description":"Review the candidate draft in get_job.previousDraft against the supplied page images and profile. Request specific fixes or approve.",
            "inputSchema":schema_of::<DocumentReview>()
        }));
        return tools;
    }
    match kind {
        StepKind::Score => {
            tools.push(json!({
                "name": "save_job_details",
                "description": "Save newly read posting details. Skip this if get_job already has the full text, title, company and language.",
                "inputSchema": schema_of::<JobDetailsArgs>(),
            }));
            tools.push(json!({
                "name": "save_score",
                "description": "Save the score and match exact posting excerpts to masterCv evidence. Correct any errors and retry.",
                "inputSchema": schema_of::<ScoreArgs>(),
            }));
        }
        StepKind::CoverLetter if format==ApplicationFormat::CvOnly => {},
        StepKind::CoverLetter if format==ApplicationFormat::ShortAnswer => tools.push(json!({
            "name":"save_short_answer",
            "description":"Save only the requested short answer. Follow the exact topic and length in the posting.",
            "inputSchema":schema_of::<ShortAnswer>()
        })),
        StepKind::CoverLetter => tools.push(json!({
            "name": "save_cover_letter",
            "description": "Save the cover letter. Questr renders it as a PDF and replies with the page count. It must fit on one page; if it does not, shorten it and save again.",
            "inputSchema": schema_of::<documents::CoverLetter>(),
        })),
        StepKind::Cv => tools.push(json!({
            "name": "save_cv",
            "description": "Save the tailored CV. Questr renders it as a PDF and replies with the page count. It should fit on two pages; if it does not, shorten it and save again.",
            "inputSchema": schema_of::<documents::Cv>(),
        })),
        StepKind::Apply => tools.extend(apply::tools()),
    }
    tools
}

pub(crate) fn tool_text(text: impl Into<String>, is_error: bool) -> Value {
    json!({ "content": [{ "type": "text", "text": text.into() }], "isError": is_error })
}

async fn call_tool(app: &AppState, ctx: &StepContext, params: &Value) -> Value {
    let name = params.get("name").and_then(Value::as_str).unwrap_or("");
    let args = params.get("arguments").cloned().unwrap_or(json!({}));
    let offered = tools_for(ctx.kind, ctx.reviewing, ctx.format)
        .iter()
        .any(|t| t.get("name").and_then(Value::as_str) == Some(name));
    if !offered {
        return tool_text(format!("Unknown tool: {name}"), true);
    }
    let result = match name {
        "get_profile" => get_profile(app).await,
        "get_job" => get_job(app, ctx).await,
        "save_job_details" => save_job_details(app, ctx, args).await,
        "save_score" => save_score(app, ctx, args).await,
        "submit_review" => submit_review(app, ctx, args).await,
        "save_short_answer" | "save_cover_letter" => {
            save_document(app, ctx, DocumentKind::CoverLetter, args).await
        }
        "save_cv" => save_document(app, ctx, DocumentKind::Cv, args).await,
        name if apply::is_tool(name) => {
            apply::call(app, ctx.step_id, ctx.job_id, &ctx.token, name, args).await
        }
        _ => Ok(tool_text(format!("Unknown tool: {name}"), true)),
    };
    result.unwrap_or_else(|err| {
        tracing::error!(tool = name, "mcp tool failed: {err:#}");
        tool_text(
            "Internal error in Questr. Try again once; if it fails again, stop.",
            true,
        )
    })
}

/// What the caller may do with mail, and who it is for the mail tools.
async fn mail_scope(app: &AppState, caller: &Caller) -> anyhow::Result<(MailAccess, MailScope)> {
    Ok(match caller {
        Caller::Step(ctx) => (
            if ctx.kind == StepKind::Apply {
                mail::access_for_apply(&app.db, ctx.step_id).await?
            } else {
                MailAccess::Off
            },
            MailScope::Step {
                step_id: ctx.step_id,
                job_id: ctx.job_id,
            },
        ),
        Caller::Task(ctx) => (
            mail::access_for_task(&app.db, ctx.kind).await?,
            MailScope::Task { task_id: ctx.task_id },
        ),
        Caller::Chat { chat_id } => (
            mail::access_for_chat(&app.db).await?,
            MailScope::Chat { chat_id: *chat_id },
        ),
    })
}

async fn call_mail_tool(app: &AppState, (access, scope): (MailAccess, MailScope), params: &Value) -> Value {
    let name = params.get("name").and_then(Value::as_str).unwrap_or("");
    let args = params.get("arguments").cloned().unwrap_or(json!({}));
    mail::tools::call(app, access, scope, name, args)
        .await
        .unwrap_or_else(|err| {
            tracing::error!(tool = name, "mcp tool failed: {err:#}");
            tool_text(
                "Internal error in Questr. Try again once; if it fails again, stop.",
                true,
            )
        })
}

async fn call_task_tool(app: &AppState, ctx: &tasks::TaskContext, params: &Value) -> Value {
    let name = params.get("name").and_then(Value::as_str).unwrap_or("");
    let args = params.get("arguments").cloned().unwrap_or(json!({}));
    tasks::call(app, ctx, name, args).await.unwrap_or_else(|err| {
        tracing::error!(tool = name, "mcp tool failed: {err:#}");
        tool_text(
            "Internal error in Questr. Try again once; if it fails again, stop.",
            true,
        )
    })
}

async fn call_chat_tool(app: &AppState, chat_id: i64, params: &Value) -> Value {
    let name = params.get("name").and_then(Value::as_str).unwrap_or("");
    let args = params.get("arguments").cloned().unwrap_or(json!({}));
    assistant::tools::call(app, chat_id, name, args)
        .await
        .unwrap_or_else(|err| {
            tracing::error!(tool = name, "mcp tool failed: {err:#}");
            tool_text(
                "Internal error in Questr. Try again once; if it fails again, tell the user.",
                true,
            )
        })
}

async fn get_profile(app: &AppState) -> anyhow::Result<Value> {
    let profile = profile::load(&app.db).await?;
    if profile.is_empty() {
        return Ok(tool_text(
            "The profile is empty. The user has not entered a CV yet. Stop and say so; do not invent anything.",
            true,
        ));
    }
    Ok(tool_text(serde_json::to_string_pretty(&profile)?, false))
}

async fn get_job(app: &AppState, ctx: &StepContext) -> anyhow::Result<Value> {
    sources::fill_known_job_details(&app.db, ctx.job_id).await?;
    let Some(detail) = jobs::job_detail(&app.db, ctx.job_id).await? else {
        return Ok(tool_text("The job no longer exists.", true));
    };
    let previous_draft = if matches!(ctx.kind, StepKind::CoverLetter | StepKind::Cv) {
        sqlx::query_scalar::<_, Option<String>>(
            "SELECT COALESCE((SELECT data FROM writing_drafts WHERE step_id=?),
            (SELECT data FROM documents WHERE job_id = ? AND kind = ? ORDER BY version DESC LIMIT 1))",
        )
        .bind(ctx.step_id)
        .bind(ctx.job_id)
        .bind(ctx.kind.as_str())
        .fetch_one(&app.db)
        .await?
        .and_then(|data| serde_json::from_str::<Value>(&data).ok())
    } else {
        None
    };
    let job = &detail.job;
    let value = json!({
        "previousDraft": previous_draft,
        "applicationFormat": detail.application_format,
        "url": job.url,
        "title": job.title,
        "company": job.company,
        "location": job.location,
        "language": detail.language,
        "description": detail.description,
        "score": job.score,
        "scoreSummary": job.score_summary,
        "pros": detail.pros,
        "cons": detail.cons,
        "requirements": detail.requirements,
        "analysisOutdated": detail.analysis_outdated,
        "applyUrl": detail.apply_url,
        "companySite": detail.company_site,
    });
    Ok(tool_text(serde_json::to_string_pretty(&value)?, false))
}

pub(crate) fn parse_args<T: serde::de::DeserializeOwned>(args: Value) -> Result<T, Value> {
    serde_json::from_value(args).map_err(|e| tool_text(format!("Invalid arguments: {e}"), true))
}

async fn save_job_details(app: &AppState, ctx: &StepContext, args: Value) -> anyhow::Result<Value> {
    let a: JobDetailsArgs = match parse_args(args) {
        Ok(a) => a,
        Err(e) => return Ok(e),
    };
    if a.description.trim().len() < 200 {
        return Ok(tool_text(
            "The description is too short. Save the full posting text, not a summary.",
            true,
        ));
    }
    let key = sources::dedup_key(Some(a.company.trim()), a.title.trim(), a.location.as_deref());
    sqlx::query(
        "UPDATE jobs SET title = ?, company = ?, location = ?, language = ?, description = ?,
             dedup_key = COALESCE(dedup_key, ?), updated_at = ?
         WHERE id = ?",
    )
    .bind(a.title.trim())
    .bind(a.company.trim())
    .bind(a.location.as_deref().map(str::trim))
    .bind(a.language.trim().to_lowercase())
    .bind(a.description.trim())
    .bind(key)
    .bind(now())
    .bind(ctx.job_id)
    .execute(&app.db)
    .await?;
    app.events.job_changed(ctx.job_id);
    Ok(tool_text("Saved.", false))
}

// The marker and the output commit together. A late call from a stopped
// attempt cannot mark a retry complete or overwrite its result.
async fn start_save<'a>(
    app: &'a AppState,
    ctx: &StepContext,
) -> anyhow::Result<sqlx::Transaction<'a, sqlx::Sqlite>> {
    let mut tx = app.db.begin().await?;
    let result =
        sqlx::query("UPDATE steps SET result_saved = 1 WHERE id = ? AND token = ? AND status = 'running'")
            .bind(ctx.step_id)
            .bind(&ctx.token)
            .execute(&mut *tx)
            .await?;
    anyhow::ensure!(result.rows_affected() == 1, "This step is no longer running");
    Ok(tx)
}

async fn save_score(app: &AppState, ctx: &StepContext, args: Value) -> anyhow::Result<Value> {
    let mut a: ScoreArgs = match parse_args(args) {
        Ok(a) => a,
        Err(e) => return Ok(e),
    };
    if !(0..=100).contains(&a.score) {
        return Ok(tool_text("The score must be between 0 and 100.", true));
    }
    let description: Option<String> = sqlx::query_scalar("SELECT description FROM jobs WHERE id = ?")
        .bind(ctx.job_id)
        .fetch_one(&app.db)
        .await?;
    let Some(description) = description else {
        return Ok(tool_text("Call save_job_details first.", true));
    };
    let profile = profile::load(&app.db).await?;
    if let Err(message) = assessment::validate(&a.requirements, &description, &profile.master_cv) {
        return Ok(tool_text(message, true));
    }
    if let Some((limit, reason)) = assessment::score_limit(&a.requirements)
        && a.score > limit
    {
        a.score = limit;
        a.cons.push(format!("Score capped at {limit}. {reason}"));
    }
    let details = json!({
        "pros": a.pros, "cons": a.cons,
        "requirements": a.requirements,
        "fingerprint": assessment::fingerprint(&description, &profile),
    });
    let mut tx = start_save(app, ctx).await?;
    sqlx::query(
        "UPDATE jobs SET score = ?, score_summary = ?, score_details = ?,
             status = CASE WHEN status IN ('applied', 'dismissed', 'archived') THEN status ELSE 'scored' END, updated_at = ?
         WHERE id = ?",
    )
    .bind(a.score)
    .bind(a.summary.trim())
    .bind(details.to_string())
    .bind(now())
    .bind(ctx.job_id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    app.events.job_changed(ctx.job_id);
    Ok(tool_text(
        format!("Saved score {}/100. You are done with this step.", a.score),
        false,
    ))
}

async fn save_document(
    app: &AppState,
    ctx: &StepContext,
    kind: DocumentKind,
    args: Value,
) -> anyhow::Result<Value> {
    let data = if ctx.format == ApplicationFormat::ShortAnswer && kind == DocumentKind::CoverLetter {
        let a: ShortAnswer = match parse_args(args) {
            Ok(a) => a,
            Err(e) => return Ok(e),
        };
        let description: Option<String> = sqlx::query_scalar("SELECT description FROM jobs WHERE id=?")
            .bind(ctx.job_id)
            .fetch_one(&app.db)
            .await?;
        if a.language.trim().is_empty() {
            return Ok(tool_text("Supply the language code.", true));
        }
        if let Err(message) =
            crate::format::validate_answer(description.as_deref().unwrap_or_default(), &a.answer)
                .and_then(|_| crate::format::check_phrasing(&a.answer))
        {
            return Ok(tool_text(message, true));
        }
        json!({"language":a.language.trim(),"answer":a.answer.trim()})
    } else {
        match documents::parse(kind, &args) {
            Ok(data) => data,
            Err(message) => return Ok(tool_text(message, true)),
        }
    };
    let rendered = match crate::signature::render_draft(&app.db, kind, &data).await? {
        Ok(r) => r,
        Err(message) => return Ok(tool_text(message, true)),
    };
    if let Some(advice) = documents::length_advice(&rendered) {
        return Ok(tool_text(format!("Draft not saved. {advice}"), true));
    }
    let mut tx = start_save(app, ctx).await?;
    sqlx::query("INSERT INTO writing_drafts(step_id,data,pdf,pages) VALUES(?,?,?,?)
        ON CONFLICT(step_id) DO UPDATE SET data=excluded.data,pdf=excluded.pdf,pages=excluded.pages,verdict=NULL")
        .bind(ctx.step_id).bind(data.to_string()).bind(&rendered.pdf).bind(rendered.pages as i64)
        .execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(tool_text(
        format!(
            "Draft saved for independent review ({} page(s)). Finish this turn.",
            rendered.pages
        ),
        false,
    ))
}

async fn submit_review(app: &AppState, ctx: &StepContext, args: Value) -> anyhow::Result<Value> {
    let review: DocumentReview = match parse_args(args) {
        Ok(r) => r,
        Err(e) => return Ok(e),
    };
    if !review.valid() {
        return Ok(tool_text(
            "Supply assessment and layout. Give specific changes for a rejection or an empty array for approval.",
            true,
        ));
    }
    let mut tx = start_save(app, ctx).await?;
    let result = sqlx::query(
        "UPDATE writing_drafts SET verdict=? WHERE step_id=? AND reviewing=1 AND verdict IS NULL",
    )
    .bind(serde_json::to_string(&review)?)
    .bind(ctx.step_id)
    .execute(&mut *tx)
    .await?;
    if result.rows_affected() != 1 {
        return Ok(tool_text("This review is closed.", true));
    }
    tx.commit().await?;
    Ok(tool_text("Review recorded. End this turn.", false))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schemas_have_no_refs() {
        for kind in StepKind::PIPELINE {
            for tool in tools_for(kind, false, ApplicationFormat::Letter) {
                let s = tool["inputSchema"].to_string();
                assert!(!s.contains("$ref"), "{}: {s}", tool["name"]);
            }
        }
        for kind in [
            tasks::TaskKind::Learn,
            tasks::TaskKind::Search,
            tasks::TaskKind::BrowserSearch,
            tasks::TaskKind::Triage,
            tasks::TaskKind::Ideas,
            tasks::TaskKind::Mail,
            tasks::TaskKind::Discover,
        ] {
            for tool in tasks::tools(kind) {
                let s = tool["inputSchema"].to_string();
                assert!(!s.contains("$ref"), "{}: {s}", tool["name"]);
            }
        }
        for tool in assistant::tools::tools() {
            let s = tool["inputSchema"].to_string();
            assert!(!s.contains("$ref"), "{}: {s}", tool["name"]);
        }
    }
}
