//! The user's mailbox: where Questr reads mail (IMAP) and sends it from
//! (SMTP), and the login for both. The password is stored encrypted with a
//! key that never leaves the data folder (or the `QUESTR_SECRET_KEY`
//! environment variable); the web app and the agent never see it.

use std::path::Path;
use std::sync::OnceLock;

use anyhow::{Context, anyhow, bail};
use ring::aead::{self, Aad, CHACHA20_POLY1305, LessSafeKey, Nonce, UnboundKey};
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use ts_rs::TS;

const ACCOUNT_KEY: &str = "mail_account";
const KEY_FILE: &str = "secret.key";

static SECRET: OnceLock<[u8; 32]> = OnceLock::new();

/// Loads the secret key, or makes one on the first start.
pub fn init_secret(data_dir: &Path) -> anyhow::Result<()> {
    let key = match std::env::var("QUESTR_SECRET_KEY") {
        Ok(hex) => decode_key(hex.trim()).context("QUESTR_SECRET_KEY must be 64 hex characters")?,
        Err(_) => {
            let path = data_dir.join(KEY_FILE);
            match std::fs::read_to_string(&path) {
                Ok(hex) => decode_key(hex.trim())
                    .with_context(|| format!("{} is not a valid key", path.display()))?,
                Err(_) => {
                    let mut key = [0u8; 32];
                    SystemRandom::new()
                        .fill(&mut key)
                        .map_err(|_| anyhow!("no random numbers"))?;
                    std::fs::create_dir_all(data_dir)?;
                    write_private(&path, &to_hex(&key))?;
                    key
                }
            }
        }
    };
    let _ = SECRET.set(key);
    Ok(())
}

#[cfg(unix)]
fn write_private(path: &Path, text: &str) -> anyhow::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .with_context(|| format!("cannot write {}", path.display()))?;
    f.write_all(text.as_bytes())?;
    Ok(())
}

#[cfg(not(unix))]
fn write_private(path: &Path, text: &str) -> anyhow::Result<()> {
    std::fs::write(path, text).with_context(|| format!("cannot write {}", path.display()))
}

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn from_hex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
        .collect()
}

fn decode_key(hex: &str) -> anyhow::Result<[u8; 32]> {
    from_hex(hex)
        .and_then(|b| <[u8; 32]>::try_from(b).ok())
        .ok_or_else(|| anyhow!("not 32 bytes in hex"))
}

fn cipher() -> anyhow::Result<LessSafeKey> {
    let key = SECRET
        .get()
        .ok_or_else(|| anyhow!("the secret key is not loaded"))?;
    Ok(LessSafeKey::new(
        UnboundKey::new(&CHACHA20_POLY1305, key).map_err(|_| anyhow!("bad key"))?,
    ))
}

fn encrypt(plain: &str) -> anyhow::Result<String> {
    let mut nonce = [0u8; aead::NONCE_LEN];
    SystemRandom::new()
        .fill(&mut nonce)
        .map_err(|_| anyhow!("no random numbers"))?;
    let mut data = plain.as_bytes().to_vec();
    cipher()?
        .seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce), Aad::empty(), &mut data)
        .map_err(|_| anyhow!("cannot encrypt"))?;
    Ok(format!("v1:{}{}", to_hex(&nonce), to_hex(&data)))
}

fn decrypt(stored: &str) -> anyhow::Result<String> {
    let bytes = stored
        .strip_prefix("v1:")
        .and_then(from_hex)
        .filter(|b| b.len() > aead::NONCE_LEN)
        .ok_or_else(|| anyhow!("the stored password is damaged"))?;
    let (nonce, data) = bytes.split_at(aead::NONCE_LEN);
    let nonce = Nonce::try_assume_unique_for_key(nonce).map_err(|_| anyhow!("bad nonce"))?;
    let mut data = data.to_vec();
    let plain = cipher()?
        .open_in_place(nonce, Aad::empty(), &mut data)
        .map_err(|_| {
            anyhow!("the stored password cannot be read (was the secret key changed?); enter it again")
        })?;
    Ok(String::from_utf8(plain.to_vec())?)
}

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
    let password = decrypt(&s.password)?;
    let smtp_password = match &s.smtp_password {
        Some(p) => decrypt(p)?,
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
        password: encrypt(&a.password)?,
        smtp_username: separate_smtp.then(|| a.smtp_username.clone()),
        smtp_password: if separate_smtp {
            Some(encrypt(&a.smtp_password)?)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passwords_round_trip() {
        let _ = SECRET.set([7u8; 32]);
        let sealed = encrypt("app pass wörd").unwrap();
        assert!(sealed.starts_with("v1:"));
        assert!(!sealed.contains("pass"));
        assert_eq!(decrypt(&sealed).unwrap(), "app pass wörd");
        // Two seals of the same text differ (random nonce).
        assert_ne!(sealed, encrypt("app pass wörd").unwrap());
        let mut broken = sealed.clone();
        let last = broken.pop().unwrap();
        broken.push(if last == '0' { '1' } else { '0' });
        assert!(decrypt(&broken).is_err());
    }

    #[test]
    fn hex_keys() {
        assert_eq!(decode_key(&"ab".repeat(32)).unwrap(), [0xab; 32]);
        assert!(decode_key("abc").is_err());
        assert!(decode_key(&"zz".repeat(32)).is_err());
    }
}
