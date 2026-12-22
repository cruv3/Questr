//! The user's mailbox: where Questr reads mail (IMAP) and sends it from
//! (SMTP), and the login for both. The password is stored encrypted with a
//! key that never leaves the data folder (or the `QUESTR_SECRET_KEY`
//! environment variable); the web app and the agent never see it.

use anyhow::bail;
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use ts_rs::TS;

use crate::secrets;

const ACCOUNT_KEY: &str = "mail_account";

// ---------------------------------------------------------------- settings

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum Security {
    /// TLS from the start (IMAP 993, SMTP 465).
    Tls,
    /// Plain connection upgraded with STARTTLS (IMAP 143, SMTP 587).
    Starttls,
}

#[derive(Serialize, Deserialize, TS, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Server {
    pub host: String,
    pub port: u16,
    pub security: Security,
}

impl Server {
    pub fn check(&self, what: &str) -> anyhow::Result<()> {
        let host = self.host.trim();
        if host.is_empty() || host.contains(char::is_whitespace) || host.contains('/') {
            bail!("The {what} server is not a host name.");
        }
        if self.port == 0 {
            bail!("The {what} port is missing.");
        }
        Ok(())
    }
}

/// A mailbox as stored.
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
struct Stored {
    address: String,
    imap: Server,
    smtp: Server,
    username: String,
    password: String,
    #[serde(default)]
    smtp_username: Option<String>,
    #[serde(default)]
    smtp_password: Option<String>,
    sent_folder: Option<String>,
    drafts_folder: Option<String>,
    provider: Option<String>,
}

/// A mailbox with its passwords, for connecting.
#[derive(Clone, Debug)]
pub struct Account {
    /// The address mail comes from.
    pub address: String,
    pub imap: Server,
    pub smtp: Server,
    pub username: String,
    pub password: String,
    pub smtp_username: String,
    pub smtp_password: String,
    pub sent_folder: Option<String>,
    pub drafts_folder: Option<String>,
    pub provider: Option<String>,
}

impl Account {
    /// Gmail exposes user labels as IMAP folders.
    pub fn supports_gmail_labels(&self) -> bool {
        self.imap.host.eq_ignore_ascii_case("imap.gmail.com")
            || self.imap.host.eq_ignore_ascii_case("imap.googlemail.com")
    }

    /// The mail server keeps a copy of what it sends in the sent folder by
    /// itself (Gmail does), so Questr must not add another.
    pub fn server_saves_sent(&self) -> bool {
        let h = self.smtp.host.to_ascii_lowercase();
        h.ends_with("gmail.com") || h.ends_with("googlemail.com")
    }

    pub fn domain(&self) -> &str {
        self.address.rsplit('@').next().unwrap_or("localhost")
    }
}

/// The mailbox for the web app: no passwords.
#[derive(Serialize, TS, Clone, Debug)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AccountView {
    pub address: String,
    pub imap: Server,
    pub smtp: Server,
    pub username: String,
    /// Only when sending uses another login than reading.
    pub smtp_username: Option<String>,
    pub sent_folder: Option<String>,
    pub drafts_folder: Option<String>,
    /// The provider's name, when Questr knows it.
    pub provider: Option<String>,
}

pub async fn load(db: &SqlitePool) -> anyhow::Result<Option<Account>> {
    let Some(s) = load_stored(db).await? else {
        return Ok(None);
    };
    let password = secrets::decrypt(&s.password, b"")?;
    let smtp_password = match &s.smtp_password {
        Some(p) => secrets::decrypt(p, b"")?,
        None => password.clone(),
    };
    Ok(Some(Account {
        smtp_username: s.smtp_username.clone().unwrap_or_else(|| s.username.clone()),
        address: s.address,
        imap: s.imap,
        smtp: s.smtp,
        username: s.username,
        password,
        smtp_password,
        sent_folder: s.sent_folder,
        drafts_folder: s.drafts_folder,
        provider: s.provider,
    }))
}

pub async fn view(db: &SqlitePool) -> anyhow::Result<Option<AccountView>> {
    Ok(load_stored(db).await?.map(|s| AccountView {
        address: s.address,
        imap: s.imap,
        smtp: s.smtp,
        username: s.username,
        smtp_username: s.smtp_username,
        sent_folder: s.sent_folder,
        drafts_folder: s.drafts_folder,
        provider: s.provider,
    }))
}

async fn load_stored(db: &SqlitePool) -> anyhow::Result<Option<Stored>> {
    let value: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
        .bind(ACCOUNT_KEY)
        .fetch_optional(db)
        .await?;
    Ok(value.and_then(|v| serde_json::from_str(&v).ok()))
}

pub async fn store(db: &SqlitePool, a: &Account) -> anyhow::Result<()> {
    let separate_smtp = a.smtp_username != a.username || a.smtp_password != a.password;
    let stored = Stored {
        address: a.address.clone(),
        imap: a.imap.clone(),
        smtp: a.smtp.clone(),
        username: a.username.clone(),
        password: secrets::encrypt(&a.password, b"")?,
        smtp_username: separate_smtp.then(|| a.smtp_username.clone()),
        smtp_password: if separate_smtp {
            Some(secrets::encrypt(&a.smtp_password, b"")?)
        } else {
            None
        },
        sent_folder: a.sent_folder.clone(),
        drafts_folder: a.drafts_folder.clone(),
        provider: a.provider.clone(),
    };
    sqlx::query(
        "INSERT INTO settings (key, value) VALUES (?, ?) ON CONFLICT (key) DO UPDATE SET value = excluded.value",
    )
    .bind(ACCOUNT_KEY)
    .bind(serde_json::to_string(&stored)?)
    .execute(db)
    .await?;
    Ok(())
}

pub async fn remove(db: &SqlitePool) -> anyhow::Result<()> {
    sqlx::query("DELETE FROM settings WHERE key = ?")
        .bind(ACCOUNT_KEY)
        .execute(db)
        .await?;
    Ok(())
}
