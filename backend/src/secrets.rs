//! Authenticated encryption for mailbox passwords and job-site logins.

use std::path::Path;
use std::sync::OnceLock;

use anyhow::{Context, anyhow};
use ring::aead::{self, Aad, CHACHA20_POLY1305, LessSafeKey, Nonce, UnboundKey};
use ring::rand::{SecureRandom, SystemRandom};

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

pub fn encrypt(plain: &str, context: &[u8]) -> anyhow::Result<String> {
    let mut nonce = [0u8; aead::NONCE_LEN];
    SystemRandom::new()
        .fill(&mut nonce)
        .map_err(|_| anyhow!("no random numbers"))?;
    let mut data = plain.as_bytes().to_vec();
    cipher()?
        .seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce), Aad::from(context), &mut data)
        .map_err(|_| anyhow!("cannot encrypt"))?;
    Ok(format!("v1:{}{}", to_hex(&nonce), to_hex(&data)))
}

pub fn decrypt(stored: &str, context: &[u8]) -> anyhow::Result<String> {
    let bytes = stored
        .strip_prefix("v1:")
        .and_then(from_hex)
        .filter(|b| b.len() > aead::NONCE_LEN)
        .ok_or_else(|| anyhow!("the stored password is damaged"))?;
    let (nonce, data) = bytes.split_at(aead::NONCE_LEN);
    let nonce = Nonce::try_assume_unique_for_key(nonce).map_err(|_| anyhow!("bad nonce"))?;
    let mut data = data.to_vec();
    let plain = cipher()?
        .open_in_place(nonce, Aad::from(context), &mut data)
        .map_err(|_| {
            anyhow!("the stored password cannot be read (was the secret key changed?); enter it again")
        })?;
    Ok(String::from_utf8(plain.to_vec())?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passwords_round_trip() {
        let _ = SECRET.set([7u8; 32]);
        let sealed = encrypt("app pass wörd", b"").unwrap();
        assert!(sealed.starts_with("v1:"));
        assert!(!sealed.contains("pass"));
        assert_eq!(decrypt(&sealed, b"").unwrap(), "app pass wörd");
        // Two seals of the same text differ (random nonce).
        assert_ne!(sealed, encrypt("app pass wörd", b"").unwrap());
        let mut broken = sealed.clone();
        let last = broken.pop().unwrap();
        broken.push(if last == '0' { '1' } else { '0' });
        assert!(decrypt(&broken, b"").is_err());
    }

    #[test]
    fn hex_keys() {
        assert_eq!(decode_key(&"ab".repeat(32)).unwrap(), [0xab; 32]);
        assert!(decode_key("abc").is_err());
        assert!(decode_key(&"zz".repeat(32)).is_err());
    }
}
