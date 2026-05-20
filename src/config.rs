use anyhow::{Context, Result};
use serde::Deserialize;
use std::path::Path;

#[derive(Debug, Deserialize)]
pub struct Config {
    pub web: WebConfig,
}

#[derive(Debug, Deserialize)]
pub struct WebConfig {
    pub bind: String,
    pub password: String,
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
            }
        };

        if let Ok(v) = std::env::var("PEERREAPER_WEB_BIND") {
            cfg.web.bind = v;
        }
        if let Ok(v) = std::env::var("PEERREAPER_WEB_PASSWORD") {
            cfg.web.password = v;
        }

        if cfg.web.bind.is_empty() {
            anyhow::bail!("web.bind is not set (config file or PEERREAPER_WEB_BIND)");
        }
        if cfg.web.password.is_empty() {
            anyhow::bail!("web.password is not set (config file or PEERREAPER_WEB_PASSWORD)");
        }

        Ok(cfg)
    }
}
