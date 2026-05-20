use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Settings {
    pub qbit: QbitCreds,
    pub bans: BanSettings,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QbitCreds {
    pub url: String,
    pub username: String,
    pub password: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BanSettings {
    #[serde(default = "default_unban_after_secs")]
    pub unban_after_secs: u64,
    #[serde(default)]
    pub slow_peer_enabled: bool,
    #[serde(default = "default_min_dl_speed_kib_s")]
    pub min_dl_speed_kib_s: u64,
    #[serde(default)]
    pub watch_during_download: bool,
}

fn default_unban_after_secs() -> u64 {
    3600
}

fn default_min_dl_speed_kib_s() -> u64 {
    10
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            qbit: QbitCreds {
                url: String::new(),
                username: String::new(),
                password: String::new(),
            },
            bans: BanSettings {
                unban_after_secs: 3600,
                slow_peer_enabled: false,
                min_dl_speed_kib_s: 10,
                watch_during_download: false,
            },
        }
    }
}

impl Settings {
    pub fn load_or_init(path: &Path) -> Result<Self> {
        if path.exists() {
            let raw = std::fs::read_to_string(path)
                .with_context(|| format!("reading {}", path.display()))?;
            let mut s: Settings = serde_json::from_str(&raw)
                .with_context(|| format!("parsing {}", path.display()))?;
            s.apply_env_bootstrap();
            return Ok(s);
        }

        let mut s = Settings::default();
        s.apply_env_bootstrap();
        Ok(s)
    }

    fn apply_env_bootstrap(&mut self) {
        if let Ok(v) = std::env::var("PEERREAPER_QBIT_URL") {
            if !v.is_empty() {
                self.qbit.url = v;
            }
        }
        if let Ok(v) = std::env::var("PEERREAPER_QBIT_USERNAME") {
            if !v.is_empty() {
                self.qbit.username = v;
            }
        }
        if let Ok(v) = std::env::var("PEERREAPER_QBIT_PASSWORD") {
            if !v.is_empty() {
                self.qbit.password = v;
            }
        }
        if let Ok(v) = std::env::var("PEERREAPER_UNBAN_AFTER_SECS") {
            if let Ok(n) = v.parse::<u64>() {
                if n > 0 {
                    self.bans.unban_after_secs = n;
                }
            }
        }
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)
                    .with_context(|| format!("creating {}", parent.display()))?;
            }
        }
        let tmp: PathBuf = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self)?)
            .with_context(|| format!("writing {}", tmp.display()))?;
        std::fs::rename(&tmp, path)
            .with_context(|| format!("renaming into {}", path.display()))?;
        Ok(())
    }

    pub fn is_qbit_configured(&self) -> bool {
        !self.qbit.url.is_empty() && !self.qbit.username.is_empty()
    }
}
