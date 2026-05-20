use anyhow::{Context, Result};
use serde::Deserialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Deserialize)]
pub struct Config {
    pub web: WebConfig,
    #[serde(default)]
    pub state: StateConfig,
}

#[derive(Debug, Deserialize)]
pub struct WebConfig {
    pub bind: String,
    pub password: String,
}

#[derive(Debug, Deserialize)]
pub struct StateConfig {
    pub dir: PathBuf,
}

impl Default for StateConfig {
    fn default() -> Self {
        Self {
            dir: PathBuf::from("data"),
        }
    }
}

impl StateConfig {
    pub fn bans_path(&self) -> PathBuf {
        self.dir.join("bans.json")
    }
    pub fn settings_path(&self) -> PathBuf {
        self.dir.join("settings.json")
    }
}

impl Config {
    pub fn load(path: &Path) -> Result<Self> {
        let mut cfg: Config = if path.exists() {
            let raw = std::fs::read_to_string(path)
                .with_context(|| format!("reading {}", path.display()))?;
            toml::from_str(&raw).with_context(|| format!("parsing {}", path.display()))?
        } else {
            Config {
                web: WebConfig {
                    bind: String::new(),
                    password: String::new(),
                },
                state: StateConfig::default(),
            }
        };

        if let Ok(v) = std::env::var("PEERREAPER_WEB_BIND") {
            cfg.web.bind = v;
        }
        if let Ok(v) = std::env::var("PEERREAPER_WEB_PASSWORD") {
            cfg.web.password = v;
        }
        if let Ok(v) = std::env::var("PEERREAPER_STATE_DIR") {
            cfg.state.dir = PathBuf::from(v);
        }

        if cfg.web.bind.is_empty() {
            anyhow::bail!("web.bind is not set (config file or PEERREAPER_WEB_BIND)");
        }
        if cfg.web.password.is_empty() {
            anyhow::bail!("web.password is not set (config file or PEERREAPER_WEB_PASSWORD)");
        }

        std::fs::create_dir_all(&cfg.state.dir)
            .with_context(|| format!("creating state dir {}", cfg.state.dir.display()))?;

        Ok(cfg)
    }
}
