//! Startup configuration. Only what is needed before the web UI can run comes
//! from the environment; everything else is a setting in the web UI.

use std::path::PathBuf;

#[derive(Clone, Debug)]
pub struct Config {
    /// `QUESTR_PORT`, default 8080.
    pub port: u16,
    /// `QUESTR_DATA_DIR`, default `/data`.
    pub data_dir: PathBuf,
    /// `QUESTR_WEB_DIR`, the built web app. Set by the Docker image.
    pub web_dir: PathBuf,
}

impl Config {
    pub fn from_env() -> anyhow::Result<Self> {
        let port = match std::env::var("QUESTR_PORT") {
            Ok(value) => value
                .parse()
                .map_err(|_| anyhow::anyhow!("QUESTR_PORT is not a valid port: {value}"))?,
            Err(_) => 8080,
        };
        let data_dir = env_path("QUESTR_DATA_DIR", "/data");
        let web_dir = env_path("QUESTR_WEB_DIR", "../web/dist");
        Ok(Self {
            port,
            data_dir,
            web_dir,
        })
    }

    pub fn database_path(&self) -> PathBuf {
        self.data_dir.join("questr.db")
    }

    /// Codex keeps its login here (`CODEX_HOME`).
    pub fn codex_home(&self) -> PathBuf {
        std::env::var_os("CODEX_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| self.data_dir.join("codex"))
    }
}

fn env_path(name: &str, default: &str) -> PathBuf {
    std::env::var_os(name)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(default))
}
