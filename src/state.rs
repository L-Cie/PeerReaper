use anyhow::{Context, Result};
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BanEntry {
    pub banned_at: u64,
    #[serde(default)]
    pub last_speed_bps: u64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct StateFile {
    #[serde(deserialize_with = "deserialize_bans_compat")]
    bans: HashMap<String, BanEntry>,
}

fn deserialize_bans_compat<'de, D>(
    deserializer: D,
) -> Result<HashMap<String, BanEntry>, D::Error>
where
    D: Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Record {
        Legacy(u64),
        New(BanEntry),
    }
    let raw: HashMap<String, Record> = HashMap::deserialize(deserializer)?;
    Ok(raw
        .into_iter()
        .map(|(k, r)| {
            let entry = match r {
                Record::Legacy(t) => BanEntry {
                    banned_at: t,
                    last_speed_bps: 0,
                },
                Record::New(e) => e,
            };
            (k, entry)
        })
        .collect())
}

pub struct BanStore {
    path: PathBuf,
    bans: HashMap<String, BanEntry>,
}

impl BanStore {
    pub fn load(path: PathBuf) -> Result<Self> {
        let bans = if path.exists() {
            let raw = std::fs::read_to_string(&path)
                .with_context(|| format!("reading {}", path.display()))?;
            let s: StateFile = serde_json::from_str(&raw)
                .with_context(|| format!("parsing {}", path.display()))?;
            s.bans
        } else {
            HashMap::new()
        };
        Ok(Self { path, bans })
    }

    pub fn record(&mut self, ip: &str, last_speed_bps: u64) -> Result<()> {
        self.bans.insert(
            ip.to_string(),
            BanEntry {
                banned_at: now_secs(),
                last_speed_bps,
            },
        );
        self.persist()
    }

    pub fn forget(&mut self, ip: &str) -> Result<()> {
        if self.bans.remove(ip).is_some() {
            self.persist()?;
        }
        Ok(())
    }

    pub fn snapshot(&self) -> Vec<(String, BanEntry)> {
        self.bans
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect()
    }

    pub fn expired(&self, ttl: Duration) -> Vec<String> {
        let now = now_secs();
        let ttl_secs = ttl.as_secs();
        self.bans
            .iter()
            .filter(|(_, e)| now.saturating_sub(e.banned_at) >= ttl_secs)
            .map(|(ip, _)| ip.clone())
            .collect()
    }

    fn persist(&self) -> Result<()> {
        if let Some(parent) = self.path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)
                    .with_context(|| format!("creating {}", parent.display()))?;
            }
        }
        let s = StateFile {
            bans: self.bans.clone(),
        };
        let tmp = self.path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(&s)?)
            .with_context(|| format!("writing {}", tmp.display()))?;
        std::fs::rename(&tmp, &self.path)
            .with_context(|| format!("renaming into {}", self.path.display()))?;
        Ok(())
    }
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
