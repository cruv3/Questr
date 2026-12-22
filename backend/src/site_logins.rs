//! Job-site credentials stay separate from the profile, saved answers and agent tools.
use axum::Json;
use axum::extract::{Path, State};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use ts_rs::TS;

use crate::AppState;
use crate::browser::sign_in::{Access, Outcome};
use crate::error::{ApiError, ApiResult};
use crate::secrets;

#[derive(Serialize, TS, sqlx::FromRow)]
#[ts(export)]
pub struct SiteLogin {
    id: i64,
    origin: String,
    company: Option<String>,
    automatic: bool,
}

#[derive(Deserialize, TS)]
#[ts(export)]
pub struct SaveSiteLogin {
    url: String,
    username: String,
    password: String,
    automatic: bool,
}

#[derive(Deserialize)]
pub struct Toggle {
    automatic: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManualLogin {
    target_id: String,
    id: i64,
}

#[derive(PartialEq, Eq)]
pub(crate) struct Scope {
    pub origin: String,
    pub company: Option<String>,
}

impl Scope {
    pub fn parse(raw: &str) -> Option<Self> {
        let url = Url::parse(raw.trim()).ok()?;
        if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some() {
            return None;
        }
        let host = url.domain()?;
        let mut company = None;
        for (k, v) in url
            .query_pairs()
            .filter(|(k, _)| k.eq_ignore_ascii_case("company"))
        {
            if k != "company"
                || company.is_some()
                || v.is_empty()
                || v.len() > 200
                || v.chars().any(|c| c.is_control() || c.is_whitespace())
            {
                return None;
            }
            company = Some(v.into_owned());
        }
        if company.is_none() && host.split('.').any(|label| label == "successfactors") {
            return None;
        }
        Some(Self {
            origin: url.origin().ascii_serialization(),
            company,
        })
    }

    fn company_key(&self) -> &str {
        self.company.as_deref().unwrap_or("")
    }

    // Reject even valid ciphertext if moved to a different portal or mailbox.
    fn context(&self) -> String {
        format!("site-login\0{}\0{}", self.origin, self.company_key())
    }
}

type Entries = ApiResult<Json<Vec<SiteLogin>>>;

pub async fn list(State(app): State<AppState>) -> Entries {
    Ok(Json(sqlx::query_as(
        "SELECT id, origin, NULLIF(company,'') AS company, automatic FROM site_logins ORDER BY origin, company"
    ).fetch_all(&app.db).await?))
}

pub async fn save(State(app): State<AppState>, Json(body): Json<SaveSiteLogin>) -> Entries {
    let scope = Scope::parse(&body.url).ok_or_else(|| {
        ApiError::bad_request(
            "Enter the HTTPS sign-in address. SuccessFactors requires a single company parameter.",
        )
    })?;
    let username = body.username.trim();
    if username.is_empty()
        || username.len() > 512
        || body.password.is_empty()
        || body.password.len() > 4096
        || username.contains(['\n', '\r', '\0'])
        || body.password.contains(['\n', '\r', '\0'])
    {
        return Err(ApiError::bad_request("Enter a valid username and password."));
    }
    let plain = serde_json::to_string(&(username, &body.password))?;
    let sealed = secrets::encrypt(&plain, scope.context().as_bytes())?;
    sqlx::query(
        "INSERT INTO site_logins(origin,company,credentials,automatic) VALUES(?,?,?,?)
         ON CONFLICT(origin,company) DO UPDATE SET credentials=excluded.credentials,
         automatic=excluded.automatic, last_attempt=NULL",
    )
    .bind(&scope.origin)
    .bind(scope.company_key())
    .bind(sealed)
    .bind(body.automatic)
    .execute(&app.db)
    .await?;
    list(State(app)).await
}

pub async fn toggle(State(app): State<AppState>, Path(id): Path<i64>, Json(body): Json<Toggle>) -> Entries {
    if sqlx::query("UPDATE site_logins SET automatic=? WHERE id=?")
        .bind(body.automatic)
        .bind(id)
        .execute(&app.db)
        .await?
        .rows_affected()
        == 0
    {
        return Err(ApiError::not_found("Login no longer exists."));
    }
    list(State(app)).await
}

pub async fn forget(State(app): State<AppState>, Path(id): Path<i64>) -> Entries {
    sqlx::query("DELETE FROM site_logins WHERE id=?")
        .bind(id)
        .execute(&app.db)
        .await?;
    list(State(app)).await
}

pub async fn manual(State(app): State<AppState>, Json(body): Json<ManualLogin>) -> Json<Outcome> {
    Json(
        app.browser
            .sign_in(&app.db, &body.target_id, Access::Manual(body.id))
            .await,
    )
}

// Reserve one attempt atomically across tabs, workers and restarts. A manual
// request can override the automatic cooldown, but not a double click.
pub(crate) async fn reserve(
    db: &SqlitePool,
    scope: &Scope,
    manual_id: Option<i64>,
) -> anyhow::Result<Option<(String, String)>> {
    let now = crate::db::now();
    let cooldown = if manual_id.is_none() { 30 * 60 } else { 5 };
    let sealed: Option<String> = sqlx::query_scalar(
        "UPDATE site_logins SET last_attempt=?1 WHERE origin=?2 AND company=?3
         AND ((?4 IS NULL AND automatic=1) OR id=?4)
         AND (last_attempt IS NULL OR last_attempt<=?5) RETURNING credentials",
    )
    .bind(now)
    .bind(&scope.origin)
    .bind(scope.company_key())
    .bind(manual_id)
    .bind(now - cooldown)
    .fetch_optional(db)
    .await?;
    let Some(sealed) = sealed else { return Ok(None) };
    let plain = secrets::decrypt(&sealed, scope.context().as_bytes())?;
    Ok(Some(serde_json::from_str(&plain)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{config::Config, db};

    #[test]
    fn exact_https_scope() {
        for url in [
            "http://jobs.test/login",
            "https://user:pass@jobs.test",
            "https://career5.successfactors.eu/login",
            "https://jobs.test/?company=one&Company=two",
            "https://jobs.test/?company=",
            "https://jobs.test/?company=one&company=two",
        ] {
            assert!(Scope::parse(url).is_none());
        }
        let scope = Scope::parse("https://JOBS.test:9443/login?company=Co&other=ignored").unwrap();
        assert_eq!(scope.origin, "https://jobs.test:9443");
        assert_eq!(scope.company_key(), "Co");
    }

    #[tokio::test]
    async fn encrypted_login_is_scoped_and_automatic_use_requires_consent() {
        let db = db::open_in_memory().await.unwrap();
        let mut config = Config::from_env().unwrap();
        config.data_dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let dir = config.data_dir.clone();
        let app = AppState::new(db.clone(), config).await.unwrap();
        let url = "https://jobs.test/login?company=one&token=discard";
        let scope = Scope::parse(url).unwrap();
        let body = SaveSiteLogin {
            url: url.into(),
            username: "test-user".into(),
            password: "example password ".into(),
            automatic: false,
        };
        let Json(entries) = save(State(app.clone()), Json(body)).await.unwrap();
        let id = entries[0].id;
        assert_eq!(
            serde_json::to_value(entries).unwrap(),
            serde_json::json!([{
                "id":id, "origin":"https://jobs.test", "company":"one", "automatic":false
            }])
        );
        let sealed: String = sqlx::query_scalar("SELECT credentials FROM site_logins")
            .fetch_one(&db)
            .await
            .unwrap();
        assert!(!sealed.contains("test-user") && !sealed.contains("password"));
        let other = Scope::parse("https://jobs.test/?company=two").unwrap();
        assert!(secrets::decrypt(&sealed, other.context().as_bytes()).is_err());
        assert!(secrets::decrypt(&sealed, b"").is_err());
        assert!(reserve(&db, &scope, None).await.unwrap().is_none());
        assert!(reserve(&db, &other, Some(id)).await.unwrap().is_none());
        assert!(reserve(&db, &scope, Some(id + 1)).await.unwrap().is_none());
        let _ = toggle(State(app.clone()), Path(id), Json(Toggle { automatic: true }))
            .await
            .unwrap();
        let (first, second) = tokio::join!(reserve(&db, &scope, None), reserve(&db, &scope, None));
        let attempts: Vec<_> = [first.unwrap(), second.unwrap()].into_iter().flatten().collect();
        assert_eq!(
            attempts,
            [("test-user".to_string(), "example password ".to_string())]
        );
        let Json(entries) = forget(State(app), Path(id)).await.unwrap();
        assert!(entries.is_empty());
        if dir.exists() {
            std::fs::remove_dir_all(dir).unwrap();
        }
    }
}
