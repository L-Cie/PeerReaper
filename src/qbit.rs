use crate::settings::QbitCreds;
use anyhow::{anyhow, Result};
use reqwest::{Client, StatusCode};
use serde::Deserialize;
use std::collections::{BTreeSet, HashMap};
use std::time::Duration;
use url::Url;

pub struct QbitClient {
    http: Client,
    base: Url,
    username: String,
    password: String,
}

#[derive(Deserialize)]
struct PreferencesBannedIps {
    #[serde(default, rename = "banned_IPs")]
    banned_ips: String,
}

#[derive(Debug, Deserialize)]
pub struct TorrentInfo {
    pub hash: String,
    pub name: String,
    pub state: String,
    #[serde(default)]
    pub tracker: String,
}

#[derive(Debug, Deserialize)]
struct TorrentPeersResponse {
    #[serde(default)]
    peers: HashMap<String, RawPeer>,
}

#[derive(Debug, Deserialize)]
struct RawPeer {
    #[serde(default)]
    ip: String,
    #[serde(default)]
    port: u16,
    #[serde(default)]
    client: String,
    #[serde(default)]
    dl_speed: u64,
    #[serde(default)]
    up_speed: u64,
    #[serde(default)]
    progress: f64,
    #[serde(default)]
    country: String,
}

#[derive(Debug, Clone)]
pub struct Peer {
    pub torrent_name: String,
    pub torrent_state: String,
    pub torrent_tracker: String,
    pub ip: String,
    pub port: u16,
    pub client: String,
    pub dl_speed: u64,
    pub up_speed: u64,
    pub progress: f64,
    pub country: String,
}

impl Peer {
    pub fn dl_human(&self) -> String {
        format_speed(self.dl_speed)
    }

    pub fn up_human(&self) -> String {
        format_speed(self.up_speed)
    }

    pub fn progress_pct(&self) -> String {
        let v = (self.progress * 100.0).clamp(0.0, 100.0);
        format!("{v:.1}%")
    }

    pub fn tracker_host(&self) -> String {
        if self.torrent_tracker.is_empty() {
            return "—".to_string();
        }
        Url::parse(&self.torrent_tracker)
            .ok()
            .and_then(|u| u.host_str().map(|s| s.to_string()))
            .unwrap_or_else(|| self.torrent_tracker.clone())
    }
}

fn format_speed(bps: u64) -> String {
    let v = bps as f64;
    if v < 1024.0 {
        format!("{bps} B/s")
    } else if v < 1024.0 * 1024.0 {
        format!("{:.1} KiB/s", v / 1024.0)
    } else {
        format!("{:.2} MiB/s", v / (1024.0 * 1024.0))
    }
}

impl QbitClient {
    pub fn new(creds: &QbitCreds) -> Result<Self> {
        let base = Url::parse(creds.url.trim_end_matches('/'))
            .map_err(|e| anyhow!("invalid qbit url {:?}: {e}", creds.url))?;

        let http = Client::builder()
            .cookie_store(true)
            .timeout(Duration::from_secs(15))
            .build()?;

        Ok(Self {
            http,
            base,
            username: creds.username.clone(),
            password: creds.password.clone(),
        })
    }

    fn endpoint(&self, path: &str) -> Result<Url> {
        self.base
            .join(path)
            .map_err(|e| anyhow!("building url for {path}: {e}"))
    }

    pub async fn login(&self) -> Result<()> {
        let url = self.endpoint("/api/v2/auth/login")?;
        let resp = self
            .http
            .post(url)
            .header("Referer", self.base.as_str())
            .form(&[("username", &self.username), ("password", &self.password)])
            .send()
            .await?;

        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();

        if status == StatusCode::FORBIDDEN {
            return Err(anyhow!(
                "login forbidden (banned IP or bad credentials): {body}"
            ));
        }
        if !status.is_success() {
            return Err(anyhow!("login http {status}: {body}"));
        }
        if body.trim() != "Ok." {
            return Err(anyhow!("login rejected: {body}"));
        }
        Ok(())
    }

    pub async fn version(&self) -> Result<String> {
        let url = self.endpoint("/api/v2/app/version")?;
        let resp = self
            .http
            .get(url)
            .header("Referer", self.base.as_str())
            .send()
            .await?
            .error_for_status()?;
        Ok(resp.text().await?.trim().to_string())
    }

    pub async fn get_banned_ips(&self) -> Result<BTreeSet<String>> {
        let url = self.endpoint("/api/v2/app/preferences")?;
        let prefs: PreferencesBannedIps = self
            .http
            .get(url)
            .header("Referer", self.base.as_str())
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        Ok(parse_banned(&prefs.banned_ips))
    }

    async fn set_banned_ips(&self, ips: &BTreeSet<String>) -> Result<()> {
        let joined = ips.iter().cloned().collect::<Vec<_>>().join("\n");
        let payload = serde_json::json!({ "banned_IPs": joined });
        let url = self.endpoint("/api/v2/app/setPreferences")?;
        self.http
            .post(url)
            .header("Referer", self.base.as_str())
            .form(&[("json", payload.to_string())])
            .send()
            .await?
            .error_for_status()?;
        Ok(())
    }

    pub async fn ban(&self, ip: &str) -> Result<bool> {
        let mut current = self.get_banned_ips().await?;
        if !current.insert(ip.to_string()) {
            return Ok(false);
        }
        self.set_banned_ips(&current).await?;
        Ok(true)
    }

    pub async fn unban(&self, ip: &str) -> Result<bool> {
        let mut current = self.get_banned_ips().await?;
        if !current.remove(ip) {
            return Ok(false);
        }
        self.set_banned_ips(&current).await?;
        Ok(true)
    }

    pub async fn torrents(&self) -> Result<Vec<TorrentInfo>> {
        let url = self.endpoint("/api/v2/torrents/info")?;
        let list: Vec<TorrentInfo> = self
            .http
            .get(url)
            .header("Referer", self.base.as_str())
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        Ok(list)
    }

    async fn torrent_peers(&self, hash: &str) -> Result<TorrentPeersResponse> {
        let url = self.endpoint("/api/v2/sync/torrentPeers")?;
        let resp: TorrentPeersResponse = self
            .http
            .get(url)
            .header("Referer", self.base.as_str())
            .query(&[("hash", hash), ("rid", "0")])
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        Ok(resp)
    }

    pub async fn all_peers(&self) -> Result<Vec<Peer>> {
        let torrents = self.torrents().await?;
        let mut out = Vec::new();
        for t in torrents {
            if !is_active_state(&t.state) {
                continue;
            }
            let resp = match self.torrent_peers(&t.hash).await {
                Ok(p) => p,
                Err(e) => {
                    tracing::warn!(hash = %t.hash, error = %e, "failed to fetch peers");
                    continue;
                }
            };
            for (_key, p) in resp.peers {
                if p.ip.is_empty() {
                    continue;
                }
                out.push(Peer {
                    torrent_name: t.name.clone(),
                    torrent_state: t.state.clone(),
                    torrent_tracker: t.tracker.clone(),
                    ip: p.ip,
                    port: p.port,
                    client: p.client,
                    dl_speed: p.dl_speed,
                    up_speed: p.up_speed,
                    progress: p.progress,
                    country: p.country,
                });
            }
        }
        Ok(out)
    }
}

fn is_active_state(state: &str) -> bool {
    matches!(
        state,
        "downloading"
            | "uploading"
            | "stalledDL"
            | "stalledUP"
            | "metaDL"
            | "forcedDL"
            | "forcedUP"
            | "checkingDL"
            | "checkingUP"
            | "queuedDL"
            | "queuedUP"
    )
}

pub fn is_seeding_only_state(state: &str) -> bool {
    matches!(
        state,
        "uploading" | "stalledUP" | "forcedUP" | "checkingUP" | "queuedUP"
    )
}

fn parse_banned(raw: &str) -> BTreeSet<String> {
    raw.split(|c: char| c == '\n' || c == ',' || c.is_whitespace())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect()
}
