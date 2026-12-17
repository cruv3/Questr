//! Read Himalayas job details through its public API. The job pages may show a
//! bot check even though the same posting is available as JSON.

use std::time::Duration;

use serde::Deserialize;
use sqlx::SqlitePool;

use crate::db::now;

const API: &str = "https://himalayas.app/jobs/api/companies/";
const MIN_DESCRIPTION: usize = 200;

#[derive(Deserialize)]
struct JobResponse {
    job: Option<JobDetails>,
}

#[derive(Deserialize)]
struct JobDetails {
    guid: Option<String>,
    description: Option<String>,
}

/// Gets full posting text for a Himalayas URL when Questr does not have it.
/// Other hosts and non-job URLs are left untouched.
pub async fn fill_details(db: &SqlitePool, job_id: i64) -> anyhow::Result<()> {
    let row: Option<(String, Option<String>)> =
        sqlx::query_as("SELECT url, description FROM jobs WHERE id = ?")
            .bind(job_id)
            .fetch_optional(db)
            .await?;
    let Some((url, description)) = row else {
        return Ok(());
    };
    if description
        .as_deref()
        .is_some_and(|text| text.trim().len() >= MIN_DESCRIPTION)
    {
        return Ok(());
    }
    let Some((company, slug)) = job_path(&url) else {
        return Ok(());
    };

    let response = match reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()?
        .get(format!("{API}{company}/jobs/{slug}"))
        .send()
        .await
    {
        Ok(response) if response.status().is_success() => response,
        Ok(response)
            if matches!(
                response.status(),
                reqwest::StatusCode::NOT_FOUND | reqwest::StatusCode::GONE
            ) =>
        {
            tracing::debug!(job_id, "himalayas details: the posting is no longer online");
            return Ok(());
        }
        Ok(response) => {
            tracing::warn!(job_id, status = %response.status(), "himalayas details: API request failed");
            return Ok(());
        }
        Err(error) => {
            tracing::warn!(job_id, "himalayas details: {error:#}");
            return Ok(());
        }
    };
    let response: JobResponse = match response.json().await {
        Ok(response) => response,
        Err(error) => {
            tracing::warn!(job_id, "himalayas details: invalid API response: {error:#}");
            return Ok(());
        }
    };
    let Some(job) = response.job else {
        return Ok(());
    };
    let Some((response_company, response_slug)) = job.guid.as_deref().and_then(job_path) else {
        return Ok(());
    };
    if response_company != company || response_slug != slug {
        return Ok(());
    }
    let Some(description) = job
        .description
        .map(|text| text.trim().to_string())
        .filter(|text| text.len() >= MIN_DESCRIPTION)
    else {
        return Ok(());
    };

    sqlx::query(
        "UPDATE jobs SET description = CASE
             WHEN description IS NULL OR length(trim(description)) < ? THEN ?
             ELSE description END,
             updated_at = ? WHERE id = ?",
    )
    .bind(MIN_DESCRIPTION as i64)
    .bind(description)
    .bind(now())
    .bind(job_id)
    .execute(db)
    .await?;
    Ok(())
}

fn job_path(url: &str) -> Option<(String, String)> {
    let url = reqwest::Url::parse(url).ok()?;
    if url.scheme() != "https"
        || !matches!(url.host_str()?, "himalayas.app" | "www.himalayas.app")
        || url.port().is_some_and(|port| port != 443)
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    let parts: Vec<_> = url.path_segments()?.filter(|part| !part.is_empty()).collect();
    if parts.len() != 4 || parts[0] != "companies" || parts[2] != "jobs" {
        return None;
    }
    let slug = |part: &str| {
        (!part.is_empty()
            && part
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-'))
        .then(|| part.to_string())
    };
    Some((slug(parts[1])?, slug(parts[3])?))
}
