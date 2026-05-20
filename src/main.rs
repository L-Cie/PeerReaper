mod qbit;
mod settings;
mod state;
mod tracker;
mod web;

use anyhow::{Context, Result};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::time::Duration;
use tokio::sync::Mutex;
use tracing::{error, info, warn};

const SWEEP_INTERVAL: Duration = Duration::from_secs(30);

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let web_bind =
        std::env::var("PEERREAPER_WEB_BIND").unwrap_or_else(|_| "0.0.0.0:8642".to_string());
    let web_password =
        std::env::var("PEERREAPER_WEB_PASSWORD").context("PEERREAPER_WEB_PASSWORD must be set")?;
    if web_password.is_empty() {
        anyhow::bail!("PEERREAPER_WEB_PASSWORD must not be empty");
    }

    let data_dir = std::env::var("PEERREAPER_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("data"));

    std::fs::create_dir_all(&data_dir)
        .with_context(|| format!("creating data dir {}", data_dir.display()))?;

    let settings_path = data_dir.join("settings.json");
    let bans_path = data_dir.join("bans.json");

    let settings = settings::Settings::load_or_init(&settings_path)
        .with_context(|| format!("loading settings from {}", settings_path.display()))?;
    if !settings_path.exists() {
        if let Err(e) = settings.save(&settings_path) {
            warn!(error = %e, "failed to write initial settings file");
        }
    }

    let store = state::BanStore::load(bans_path.clone())
        .with_context(|| format!("loading state from {}", bans_path.display()))?;

    let (initial_qbit, initial_version) = if settings.is_qbit_configured() {
        match qbit::QbitClient::new(&settings.qbit) {
            Ok(client) => {
                let client = Arc::new(client);
                match client.login().await {
                    Ok(_) => match client.version().await {
                        Ok(v) => {
                            info!(version = %v, "connected to qBittorrent");
                            (Some(client), Some(v))
                        }
                        Err(e) => {
                            warn!(error = %e, "version check failed; will retry via UI");
                            (Some(client), None)
                        }
                    },
                    Err(e) => {
                        warn!(error = %e, "initial qBittorrent login failed; configure via UI");
                        (None, None)
                    }
                }
            }
            Err(e) => {
                warn!(error = %e, "invalid qBittorrent URL; configure via UI");
                (None, None)
            }
        }
    } else {
        info!("qBittorrent not configured yet; visit the web UI");
        (None, None)
    };

    let app_state = Arc::new(web::AppState {
        web_password,
        settings_path: settings_path.clone(),
        settings: RwLock::new(settings),
        qbit: RwLock::new(initial_qbit),
        qbit_version: RwLock::new(initial_version),
        store: Mutex::new(store),
        sessions: RwLock::new(HashSet::new()),
    });

    let sweep_state = app_state.clone();
    tokio::spawn(async move {
        let mut tracker = tracker::SlowPeerTracker::new();
        let mut ticker = tokio::time::interval(SWEEP_INTERVAL);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            ticker.tick().await;
            if let Err(e) = sweep_once(&sweep_state, &mut tracker).await {
                error!(error = %e, "sweep failed");
            }
        }
    });

    let router = web::router(app_state.clone());
    let listener = tokio::net::TcpListener::bind(&web_bind)
        .await
        .with_context(|| format!("binding web server to {}", web_bind))?;
    info!(bind = %web_bind, data_dir = %data_dir.display(), "web UI listening");

    axum::serve(listener, router)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
            info!("shutting down");
        })
        .await
        .context("web server error")?;

    Ok(())
}

async fn sweep_once(state: &web::AppState, tracker: &mut tracker::SlowPeerTracker) -> Result<()> {
    let settings = state.current_settings();
    let qbit = state.current_qbit();

    if let Some(ref client) = qbit {
        if settings.bans.slow_peer_enabled {
            if let Err(e) = detect_slow_peers(state, client, &settings, tracker).await {
                error!(error = %e, "slow-peer detection failed");
            }
        } else {
            tracker.reset();
        }
    } else if settings.bans.slow_peer_enabled {
        tracker.reset();
    }

    let ttl = Duration::from_secs(settings.bans.unban_after_secs);
    let expired = {
        let guard = state.store.lock().await;
        guard.expired(ttl)
    };
    if expired.is_empty() {
        return Ok(());
    }
    let Some(client) = qbit else {
        warn!(
            count = expired.len(),
            "have expired bans but qBittorrent is not connected; skipping unban"
        );
        return Ok(());
    };
    info!(count = expired.len(), "unbanning expired peers");
    for ip in expired {
        match client.unban(&ip).await {
            Ok(removed) => {
                if !removed {
                    warn!(ip = %ip, "ip not in qbit banlist (already cleared?)");
                }
                let mut guard = state.store.lock().await;
                if let Err(e) = guard.forget(&ip) {
                    error!(ip = %ip, error = %e, "failed to update state file");
                }
            }
            Err(e) => {
                error!(ip = %ip, error = %e, "unban failed; will retry next sweep");
            }
        }
    }
    Ok(())
}

async fn detect_slow_peers(
    state: &web::AppState,
    client: &qbit::QbitClient,
    settings: &settings::Settings,
    tracker: &mut tracker::SlowPeerTracker,
) -> Result<()> {
    let peers = client.all_peers().await?;
    let threshold_bps = settings.bans.min_dl_speed_kib_s.saturating_mul(1024);
    let watch_during_download = settings.bans.watch_during_download;

    let already_banned: HashSet<String> = {
        let guard = state.store.lock().await;
        guard.snapshot().into_iter().map(|(ip, _)| ip).collect()
    };

    let mut max_up: HashMap<String, u64> = HashMap::new();
    for p in &peers {
        if p.up_speed == 0 {
            continue;
        }
        if !watch_during_download && !qbit::is_seeding_only_state(&p.torrent_state) {
            continue;
        }
        if p.progress >= 1.0 {
            continue;
        }
        if already_banned.contains(&p.ip) {
            continue;
        }
        let entry = max_up.entry(p.ip.clone()).or_insert(0);
        *entry = (*entry).max(p.up_speed);
    }

    let to_ban = tracker.evaluate(max_up, threshold_bps);
    if to_ban.is_empty() {
        return Ok(());
    }

    info!(
        count = to_ban.len(),
        threshold_kib_s = settings.bans.min_dl_speed_kib_s,
        "banning slow peers"
    );
    for (ip, last_speed) in to_ban {
        match client.ban(&ip).await {
            Ok(_) => {
                let mut guard = state.store.lock().await;
                if let Err(e) = guard.record(&ip, last_speed) {
                    error!(ip = %ip, error = %e, "failed to record auto-ban");
                } else {
                    info!(ip = %ip, last_speed_bps = last_speed, "auto-banned slow peer");
                }
            }
            Err(e) => {
                error!(ip = %ip, error = %e, "auto-ban failed");
            }
        }
    }
    Ok(())
}
