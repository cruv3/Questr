//! Postings of the Arbeitsagentur's job board. Its web page shows the
//! employer's contact data only after a captcha, so Questr reads the
//! posting through the board's public API instead: the full text, the same
//! posting on another site (`externeURL`) and the website of the employer
//! or agency that placed it. The apply step uses those first.

use std::time::Duration;

use serde::Deserialize;
use sqlx::SqlitePool;

use crate::db::now;

const DETAILS: &str = "https://rest.arbeitsagentur.de/jobboerse/jobsuche-service/pc/v4/jobdetails/";
const API_KEY: &str = "jobboerse-jobsuche";

/// The reference number in a posting's address
/// (`https://www.arbeitsagentur.de/jobsuche/jobdetail/<ref>`).
pub fn reference(url: &str) -> Option<String> {
    let url = reqwest::Url::parse(url).ok()?;
    let host = url.host_str()?.to_ascii_lowercase();
    if host != "arbeitsagentur.de" && !host.ends_with(".arbeitsagentur.de") {
        return None;
    }
    let mut segments = url.path_segments()?;
    while let Some(s) = segments.next() {
        if s == "jobdetail" {
            return segments.next().filter(|r| !r.is_empty()).map(str::to_string);
        }
    }
    None
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct Details {
    stellenangebots_beschreibung: Option<String>,
    #[serde(rename = "externeURL")]
    externe_url: Option<String>,
    allianzpartner_url: Option<String>,
}

/// "www.ferchau.de" → "https://www.ferchau.de/"; none for the
/// Arbeitsagentur itself or anything that is not a web address.
fn web_address(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let with_scheme = if raw.starts_with("http://") || raw.starts_with("https://") {
        raw.to_string()
    } else {
        format!("https://{raw}")
    };
    let url = reqwest::Url::parse(&with_scheme).ok()?;
    let host = url.host_str()?.to_ascii_lowercase();
    if !host.contains('.') || host == "arbeitsagentur.de" || host.ends_with(".arbeitsagentur.de") {
        return None;
    }
    Some(super::alerts::strip_tracking(url.as_str()).unwrap_or_else(|| url.to_string()))
}

/// Reads the details of an Arbeitsagentur posting once: the text (when
/// Questr has none), the posting elsewhere and the employer's website.
/// Other jobs, and failures, are left as they are.
pub async fn fill_details(db: &SqlitePool, job_id: i64) -> anyhow::Result<()> {
    type Row = (String, Option<String>, Option<String>, Option<String>);
    let row: Option<Row> =
        sqlx::query_as("SELECT url, description, apply_url, company_site FROM jobs WHERE id = ?")
            .bind(job_id)
            .fetch_optional(db)
            .await?;
    let Some((url, description, apply_url, company_site)) = row else {
        return Ok(());
    };
    let Some(reference) = reference(&url) else {
        return Ok(());
    };
    if description.is_some() && (apply_url.is_some() || company_site.is_some()) {
        return Ok(());
    }
    let id = base64_encode(reference.as_bytes());
    let details: Details = match reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()?
        .get(format!("{DETAILS}{id}"))
        .header("X-API-Key", API_KEY)
        .send()
        .await
        .and_then(|r| r.error_for_status())
    {
        Ok(resp) => resp.json().await.unwrap_or_default(),
        // Taken down since it was found: scoring finds that out too.
        Err(e) if e.status() == Some(reqwest::StatusCode::NOT_FOUND) => {
            tracing::info!(job_id, "arbeitsagentur details: the posting is no longer online");
            return Ok(());
        }
        Err(e) => {
            tracing::warn!(job_id, "arbeitsagentur details: {e:#}");
            return Ok(());
        }
    };
    let text = details
        .stellenangebots_beschreibung
        .map(|t| t.trim().to_string())
        .filter(|t| t.len() >= 200);
    sqlx::query(
        "UPDATE jobs SET description = COALESCE(description, ?), apply_url = COALESCE(apply_url, ?),
             company_site = COALESCE(company_site, ?), updated_at = ? WHERE id = ?",
    )
    .bind(text)
    .bind(details.externe_url.as_deref().and_then(web_address))
    .bind(details.allianzpartner_url.as_deref().and_then(web_address))
    .bind(now())
    .bind(job_id)
    .execute(db)
    .await?;
    Ok(())
}

fn base64_encode(bytes: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ABC[(n >> (18 - 6 * i)) as usize & 63] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn references_and_addresses() {
        assert_eq!(
            reference("https://www.arbeitsagentur.de/jobsuche/jobdetail/13035-124002677109ba23-SO-S")
                .as_deref(),
            Some("13035-124002677109ba23-SO-S")
        );
        assert_eq!(reference("https://www.stepstone.de/jobdetail/1"), None);
        assert_eq!(
            web_address("www.ferchau.de").as_deref(),
            Some("https://www.ferchau.de/")
        );
        assert_eq!(web_address("http://www.arbeitsagentur.de"), None);
        assert_eq!(
            web_address("https://germantechjobs.de/jobs/X?utm_source=ba_int&utm_medium=ba_int").as_deref(),
            Some("https://germantechjobs.de/jobs/X")
        );
        assert_eq!(
            base64_encode(b"13035-124002677109ba23-SO-S"),
            "MTMwMzUtMTI0MDAyNjc3MTA5YmEyMy1TTy1T"
        );
        assert_eq!(base64_encode(b"ab"), "YWI=");
    }

    #[tokio::test]
    #[ignore = "needs the network"]
    async fn details_live() {
        let db = crate::db::open_in_memory().await.unwrap();
        let search: serde_json::Value = reqwest::Client::new()
            .get("https://rest.arbeitsagentur.de/jobboerse/jobsuche-service/pc/v6/jobs?was=Softwareentwickler&angebotsart=1&size=1")
            .header("X-API-Key", API_KEY)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let reference = search["ergebnisliste"][0]["referenznummer"].as_str().unwrap();
        let url = format!("https://www.arbeitsagentur.de/jobsuche/jobdetail/{reference}");
        sqlx::query("INSERT INTO jobs (url, status, created_at, updated_at) VALUES (?, 'new', 0, 0)")
            .bind(&url)
            .execute(&db)
            .await
            .unwrap();
        fill_details(&db, 1).await.unwrap();
        let row: (Option<String>, Option<String>, Option<String>) = sqlx::query_as(
            "SELECT substr(description, 1, 80), apply_url, company_site FROM jobs WHERE id = 1",
        )
        .fetch_one(&db)
        .await
        .unwrap();
        println!("{row:?}");
        assert!(row.0.is_some() && (row.1.is_some() || row.2.is_some()));
    }
}
