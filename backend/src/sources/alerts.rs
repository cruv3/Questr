//! Job alerts by email: a source that reads the job alert mails (LinkedIn,
//! Indeed, StepStone, XING, Glassdoor, …) in the user's mailbox.
//!
//! It has no run of its own. While the source is on, each inbox check
//! (`crate::mail`) also reads the alert mails of its window and reports the
//! jobs in them with `report_alert_jobs`; each check is one scan of the
//! source. Questr cleans the links (tracking links become the posting's
//! own address), then the jobs take the usual way: known ones are dropped,
//! triage sorts the rest, and the kept ones are scored.

use std::time::Duration;

use futures_util::StreamExt;
use reqwest::Url;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::SqlitePool;

use super::recipe::{self, Listing};
use super::{Recorded, load_plan, record_listing};
use crate::AppState;
use crate::db::now;
use crate::events::Event;
use crate::mcp::{parse_args, tool_text};

/// Jobs one inbox check may report.
pub const MAX_JOBS: i64 = 80;
/// Redirects followed to find where a tracking link leads.
const MAX_REDIRECTS: usize = 6;

// ---------------------------------------------------------------- the scan

/// The job alert source, when it is on.
pub async fn active_source(db: &SqlitePool) -> anyhow::Result<Option<i64>> {
    Ok(sqlx::query_scalar(
        "SELECT id FROM sources WHERE kind = 'email' AND enabled = 1 AND status = 'active' ORDER BY id LIMIT 1",
    )
    .fetch_optional(db)
    .await?)
}

/// Starts a scan of the job alert source for an inbox check, if the source
/// is on: what goes into the check's input.
pub async fn start_scan(db: &SqlitePool) -> anyhow::Result<Option<Value>> {
    let Some(source_id) = active_source(db).await? else {
        return Ok(None);
    };
    let scan_id: i64 = sqlx::query_scalar(
        "INSERT INTO scans (source_id, status, started_at) VALUES (?, 'running', ?) RETURNING id",
    )
    .bind(source_id)
    .bind(now())
    .fetch_one(db)
    .await?;
    Ok(Some(json!({ "sourceId": source_id, "scanId": scan_id })))
}

/// Ties the scan to the inbox check that does it.
pub async fn link_task(db: &SqlitePool, input: &Value, task_id: i64) -> anyhow::Result<()> {
    if let Some(scan_id) = input["alerts"]["scanId"].as_i64() {
        sqlx::query("UPDATE scans SET task_id = ? WHERE id = ?")
            .bind(task_id)
            .bind(scan_id)
            .execute(db)
            .await?;
    }
    Ok(())
}

/// The part of the inbox check's prompt about job alerts.
pub async fn prompt(db: &SqlitePool, input: &Value) -> anyhow::Result<Option<String>> {
    if input["alerts"]["scanId"].as_i64().is_none() {
        return Ok(None);
    }
    let plan = load_plan(db).await?;
    let first = input["first"].as_bool().unwrap_or(false);
    let mut text = format!(
        "Job alerts are on: also read the job alert mails of the same window and report their jobs with report_alert_jobs (see the skill). The user's search plan, to pick the best when there are more than {MAX_JOBS} jobs:\n{}",
        serde_json::to_string_pretty(&plan)?
    );
    if first {
        text.push_str("\nFor job alerts, read only the alert mails of the last 7 days.");
    }
    Ok(Some(text))
}

/// The end of an inbox check: the scan is done (or failed with it), and
/// a line for the check's result, for example "12 jobs from 3 job alerts".
pub async fn finish_scan(
    db: &SqlitePool,
    input: &Value,
    status: &str,
    error: Option<&str>,
) -> anyhow::Result<Option<String>> {
    let Some(scan_id) = input["alerts"]["scanId"].as_i64() else {
        return Ok(None);
    };
    sqlx::query("UPDATE scans SET status = ?, error = ?, finished_at = ? WHERE id = ?")
        .bind(if status == "done" { "done" } else { "failed" })
        .bind(error)
        .bind(now())
        .bind(scan_id)
        .execute(db)
        .await?;
    let (mails, found, new): (i64, i64, i64) =
        sqlx::query_as("SELECT searches, found, new FROM scans WHERE id = ?")
            .bind(scan_id)
            .fetch_optional(db)
            .await?
            .unwrap_or((0, 0, 0));
    Ok((mails > 0).then(|| {
        format!(
            "{found} job{} from {mails} job alert{} ({new} new)",
            if found == 1 { "" } else { "s" },
            if mails == 1 { "" } else { "s" }
        )
    }))
}

// ---------------------------------------------------------------- the tool

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct AlertJob {
    /// The job's link as it is in the mail (tracking links are fine;
    /// Questr cleans them).
    url: String,
    title: String,
    #[serde(default)]
    company: Option<String>,
    #[serde(default)]
    location: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct AlertMail {
    /// The id from mail_search, for example "inbox/123".
    id: String,
    /// Every job in the mail.
    jobs: Vec<AlertJob>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReportAlertJobsArgs {
    /// Job alert mails, each with its jobs. Report each mail once.
    mails: Vec<AlertMail>,
}

pub fn tool() -> Value {
    json!({
        "name": "report_alert_jobs",
        "description": format!("Only when the task says job alerts are on. Report the jobs in job alert mails (LinkedIn, Indeed, StepStone, XING, Glassdoor, …), each mail with its jobs. Questr cleans the links, drops jobs it knows already and answers how many were new. At most {MAX_JOBS} jobs per check, in one call or a few."),
        "inputSchema": crate::mcp::schema_of::<ReportAlertJobsArgs>(),
    })
}

pub async fn report(app: &AppState, task_id: i64, args: Value) -> anyhow::Result<Value> {
    let a: ReportAlertJobsArgs = match parse_args(args) {
        Ok(a) => a,
        Err(e) => return Ok(e),
    };
    let input = crate::sources::tasks::task(&app.db, task_id)
        .await?
        .map(|t| t.input())
        .unwrap_or_default();
    let (Some(source_id), Some(scan_id)) = (
        input["alerts"]["sourceId"].as_i64(),
        input["alerts"]["scanId"].as_i64(),
    ) else {
        return Ok(tool_text(
            "Job alerts are off for this check. Leave alert mails out.",
            true,
        ));
    };
    let reported: i64 = sqlx::query_scalar("SELECT found FROM scans WHERE id = ?")
        .bind(scan_id)
        .fetch_optional(&app.db)
        .await?
        .unwrap_or(0);
    let count: i64 = a.mails.iter().map(|m| m.jobs.len() as i64).sum();
    if reported + count > MAX_JOBS {
        return Ok(tool_text(
            format!(
                "Too many: {reported} reported already, at most {MAX_JOBS} per check. Report only the jobs that fit the search plan best."
            ),
            true,
        ));
    }

    let mails = a
        .mails
        .iter()
        .map(|m| m.id.trim())
        .collect::<std::collections::HashSet<_>>()
        .len();
    let mut bad = 0;
    let mut jobs = Vec::new();
    for mail in &a.mails {
        for job in &mail.jobs {
            if job.title.trim().is_empty() || clean(&job.url).is_none() {
                bad += 1;
                continue;
            }
            jobs.push(job);
        }
    }
    let client = resolver();
    let raw: Vec<String> = jobs.iter().map(|j| j.url.clone()).collect();
    let urls: Vec<String> = futures_util::stream::iter(raw.into_iter().map(|url| {
        let client = client.clone();
        async move { posting_url(&client, &url).await }
    }))
    .buffered(8)
    .collect()
    .await;

    let plan = load_plan(&app.db).await?;
    let (mut new, mut known) = (0, 0);
    for (job, url) in jobs.iter().zip(urls) {
        let listing = Listing {
            url,
            title: job.title.trim().to_string(),
            company: job
                .company
                .as_deref()
                .map(str::trim)
                .filter(|c| !c.is_empty())
                .map(str::to_string),
            location: job
                .location
                .as_deref()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .map(str::to_string),
            ..Default::default()
        };
        match record_listing(&app.db, source_id, &listing, &plan).await? {
            Recorded::New(_) => new += 1,
            _ => known += 1,
        }
    }
    sqlx::query("UPDATE scans SET searches = searches + ?, found = found + ?, new = new + ? WHERE id = ?")
        .bind(mails as i64)
        .bind(jobs.len() as i64)
        .bind(new)
        .bind(scan_id)
        .execute(&app.db)
        .await?;
    app.events.send(Event::SourcesChanged);
    if new > 0 {
        app.scanner.wake();
    }
    let bad = if bad > 0 {
        format!(" {bad} had no title or no usable link and were ignored.")
    } else {
        String::new()
    };
    Ok(tool_text(
        format!("{new} new, {known} known already or excluded.{bad}"),
        false,
    ))
}

// ---------------------------------------------------------------- links

/// A link from a mail, cleaned.
#[derive(Debug, PartialEq, Eq)]
enum Clean {
    /// The posting's own address on a site Questr knows.
    Posting(String),
    /// Any other address, without tracking parameters.
    Other(String),
}

impl Clean {
    fn into_url(self) -> String {
        match self {
            Self::Posting(u) | Self::Other(u) => u,
        }
    }
}

/// A web address without tracking parameters and fragment; for the sites
/// job alerts come from, the posting's own address.
pub fn strip_tracking(raw: &str) -> Option<String> {
    clean(raw).map(Clean::into_url)
}

/// Query parameters that only track the click.
fn is_tracking_param(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    const PREFIXES: &[&str] = &["utm_", "trk", "tracking", "mc_", "_hs", "sc_", "ref"];
    const EXACT: &[&str] = &[
        "src",
        "source",
        "from",
        "campaign",
        "cmp",
        "gclid",
        "fbclid",
        "msclkid",
        "lipi",
        "midtoken",
        "midsig",
        "eid",
        "emailid",
        "alertid",
        "alert_id",
        "rltr",
        "cid",
        "iid",
        "tk",
        "mid",
        "otpToken",
        "position",
        "pagenum",
        "ctt",
        "lgr",
        "ao",
        "jobsearchid",
    ];
    PREFIXES.iter().any(|p| key.starts_with(p)) || EXACT.iter().any(|e| e.eq_ignore_ascii_case(&key))
}

fn query_value(url: &Url, key: &str) -> Option<String> {
    url.query_pairs()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v.into_owned())
        .filter(|v| !v.is_empty())
}

/// The trailing number of a path segment: "rust-dev-at-acme-4012345678" → "4012345678".
fn trailing_digits(segment: &str) -> Option<&str> {
    let start = segment
        .char_indices()
        .rev()
        .take_while(|(_, c)| c.is_ascii_digit())
        .last()
        .map(|(i, _)| i)?;
    Some(&segment[start..])
}

/// Cleans a link: the posting's own address for the sites job alerts come
/// from, otherwise the link without tracking parameters. `None` for
/// anything that is not a web address.
fn clean(raw: &str) -> Option<Clean> {
    let mut url = Url::parse(raw.trim()).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let host = url.host_str()?.to_ascii_lowercase();
    let segments: Vec<String> = url
        .path_segments()
        .map(|s| s.filter(|p| !p.is_empty()).map(str::to_string).collect())
        .unwrap_or_default();

    if host == "linkedin.com" || host.ends_with(".linkedin.com") {
        // /jobs/view/<id>, /comm/jobs/view/<slug-id>, or ?currentJobId=<id>
        let id = segments
            .windows(3)
            .find(|w| w[0] == "jobs" && w[1] == "view")
            .and_then(|w| trailing_digits(&w[2]).map(str::to_string))
            .or_else(|| query_value(&url, "currentJobId").filter(|v| v.chars().all(|c| c.is_ascii_digit())));
        if let Some(id) = id {
            return Some(Clean::Posting(format!(
                "https://www.linkedin.com/jobs/view/{id}/"
            )));
        }
    }
    if host.contains("indeed.")
        && let Some(jk) = query_value(&url, "jk").or_else(|| query_value(&url, "vjk"))
        && jk.chars().all(|c| c.is_ascii_alphanumeric())
    {
        return Some(Clean::Posting(format!("https://{host}/viewjob?jk={jk}")));
    }
    if (host == "xing.com" || host.ends_with(".xing.com"))
        && segments.len() == 2
        && segments[0] == "jobs"
        && trailing_digits(&segments[1]).is_some()
    {
        return Some(Clean::Posting(format!(
            "https://www.xing.com/jobs/{}",
            segments[1]
        )));
    }
    if host.contains("glassdoor.")
        && let Some(id) = query_value(&url, "jobListingId").or_else(|| query_value(&url, "jl"))
        && id.chars().all(|c| c.is_ascii_digit())
    {
        return Some(Clean::Posting(format!("https://{host}/job-listing/j?jl={id}")));
    }
    if host.contains("stepstone.")
        && segments
            .last()
            .is_some_and(|s| s.contains("--") && s.ends_with(".html"))
    {
        return Some(Clean::Posting(format!("https://{host}{}", url.path())));
    }

    // Anything else: drop the fragment and the tracking parameters.
    let kept: Vec<(String, String)> = url
        .query_pairs()
        .filter(|(k, _)| !is_tracking_param(k))
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    url.set_fragment(None);
    if kept.is_empty() {
        url.set_query(None);
    } else {
        url.query_pairs_mut().clear().extend_pairs(kept);
    }
    Some(Clean::Other(url.to_string()))
}

/// Only public web addresses are opened: no IP addresses, no local names,
/// no other ports. The links come from mail anyone can send.
fn is_public_web(url: &Url) -> bool {
    if !matches!(url.scheme(), "http" | "https") || url.port().is_some_and(|p| p != 80 && p != 443) {
        return false;
    }
    // `domain()` is none for IP addresses.
    let Some(host) = url.domain() else {
        return false;
    };
    let host = host.to_ascii_lowercase();
    host.contains('.')
        && ![".local", ".localhost", ".internal", ".lan", ".home", ".arpa"]
            .iter()
            .any(|s| host.ends_with(s))
}

fn resolver() -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent(recipe::USER_AGENT)
        .timeout(Duration::from_secs(10))
        .connect_timeout(Duration::from_secs(5))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .expect("HTTP client")
}

/// Where a link from an alert mail leads: the posting's own address. A
/// tracking link (click.…, /clk, short links) is followed through its
/// redirects until it reaches a posting; Questr stops there and reads no
/// page. When that does not work, the cleaned link is kept.
async fn posting_url(client: &reqwest::Client, raw: &str) -> String {
    let first = match clean(raw) {
        Some(Clean::Posting(u)) => return u,
        Some(Clean::Other(u)) => u,
        None => return raw.trim().to_string(),
    };
    let Ok(mut url) = Url::parse(raw.trim()) else {
        return first;
    };
    for _ in 0..MAX_REDIRECTS {
        if !is_public_web(&url) {
            break;
        }
        let Ok(resp) = client.get(url.clone()).send().await else {
            break;
        };
        if !resp.status().is_redirection() {
            break;
        }
        let Some(next) = resp
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|l| l.to_str().ok())
            .and_then(|l| url.join(l).ok())
        else {
            break;
        };
        url = next;
        if let Some(Clean::Posting(u)) = clean(url.as_str()) {
            return u;
        }
    }
    match clean(url.as_str()) {
        Some(c) if url.as_str() != raw.trim() => c.into_url(),
        _ => first,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn posting(raw: &str) -> Option<String> {
        match clean(raw)? {
            Clean::Posting(u) => Some(u),
            Clean::Other(_) => None,
        }
    }

    #[test]
    fn linkedin_links_become_the_posting() {
        assert_eq!(
            posting(
                "https://www.linkedin.com/comm/jobs/view/4012345678/?trackingId=abc%3D%3D&refId=x&lipi=y"
            )
            .as_deref(),
            Some("https://www.linkedin.com/jobs/view/4012345678/")
        );
        assert_eq!(
            posting("https://de.linkedin.com/jobs/view/rust-entwickler-at-acme-4012345678?trk=public")
                .as_deref(),
            Some("https://www.linkedin.com/jobs/view/4012345678/")
        );
        assert_eq!(
            posting("https://www.linkedin.com/jobs/search/?currentJobId=4012345678&keywords=rust").as_deref(),
            Some("https://www.linkedin.com/jobs/view/4012345678/")
        );
        assert_eq!(posting("https://www.linkedin.com/comm/feed/"), None);
    }

    #[test]
    fn other_job_sites() {
        assert_eq!(
            posting("https://de.indeed.com/rc/clk/dl?jk=a1b2c3d4e5f60718&from=ja&qd=xyz&rd=1").as_deref(),
            Some("https://de.indeed.com/viewjob?jk=a1b2c3d4e5f60718")
        );
        assert_eq!(
            posting("https://www.xing.com/jobs/berlin-rust-entwickler-123456789?sc_o=jobs_alert&ijt=jb_18")
                .as_deref(),
            Some("https://www.xing.com/jobs/berlin-rust-entwickler-123456789")
        );
        assert_eq!(
            posting("https://www.glassdoor.de/partner/jobListing.htm?pos=101&ao=1&jobListingId=1009123456789&utm_source=jobsAlert").as_deref(),
            Some("https://www.glassdoor.de/job-listing/j?jl=1009123456789")
        );
        assert_eq!(
            posting("https://www.stepstone.de/stellenangebote--Rust-Developer-Berlin-Acme-GmbH--12345678-inline.html?rltr=2_2_25&utm_campaign=alert").as_deref(),
            Some("https://www.stepstone.de/stellenangebote--Rust-Developer-Berlin-Acme-GmbH--12345678-inline.html")
        );
    }

    #[test]
    fn tracking_parameters_go() {
        assert_eq!(
            clean("https://jobs.acme.de/stelle/42?id=42&utm_source=mail&utm_medium=x#apply"),
            Some(Clean::Other("https://jobs.acme.de/stelle/42?id=42".into()))
        );
        assert_eq!(
            clean("https://click.stepstone.de/u/abc?utm_source=x"),
            Some(Clean::Other("https://click.stepstone.de/u/abc".into()))
        );
        assert_eq!(clean("mailto:jobs@acme.de"), None);
        assert_eq!(clean("not a link"), None);
    }

    #[test]
    fn only_public_addresses_are_opened() {
        let public = |s: &str| is_public_web(&Url::parse(s).unwrap());
        assert!(public("https://click.mail.example.com/x"));
        assert!(!public("http://127.0.0.1/x"));
        assert!(!public("http://localhost:8080/x"));
        assert!(!public("https://router.local/x"));
        assert!(!public("https://example.com:8443/x"));
        assert!(!public("file:///etc/passwd"));
    }
}
