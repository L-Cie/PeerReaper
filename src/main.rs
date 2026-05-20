mod config;
mod qbit;
mod settings;
mod state;
mod web;

use anyhow::{Context, Result};
use std::collections::HashSet;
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

    let config_path = std::env::var("PEERREAPER_CONFIG")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("config.toml"));

    let cfg = config::Config::load(&config_path)
        .with_context(|| format!("loading config from {}", config_path.display()))?;

    let settings_path = cfg.state.settings_path();
    let bans_path = cfg.state.bans_path();

    let settings = settings::Settings::load_or_init(&settings_path)
        .with_context(|| format!("loading settings from {}", settings_path.display()))?;
    if !settings_path.exists() {
        if let Err(e) = settings.save(&settings_path) {
            warn!(error = %e, "failed to write initial settings file");
        }
    }

    let store = state::BanStore::load(bans_path.clone())
        .with_context(|| format!("loading state from {}", bans_path.display()))?;

    let initial_qbit = if settings.is_qbit_configured() {
        match qbit::QbitClient::new(&settings.qbit) {
            Ok(client) => {
                let client = Arc::new(client);
                match client.login().await {
                    Ok(_) => match client.version().await {
                        Ok(v) => {
                            info!(version = %v, "connected to qBittorrent");
                            Some(client)
                        }
                        Err(e) => {
                            warn!(error = %e, "version check failed; will retry via UI");
                            Some(client)
                        }
                    },
                    Err(e) => {
                        warn!(error = %e, "initial qBittorrent login failed; configure via UI");
                        None
                    }
                }
            }
            Err(e) => {
                warn!(error = %e, "invalid qBittorrent URL; configure via UI");
                None
            }
        }
    } else {
        info!("qBittorrent not configured yet; visit the web UI");
        None
    };

    let app_state = Arc::new(web::AppState {
        web_password: cfg.web.password.clone(),
        settings_path: settings_path.clone(),
        settings: RwLock::new(settings),
        qbit: RwLock::new(initial_qbit),
        store: Mutex::new(store),
        sessions: RwLock::new(HashSet::new()),
    });

    let sweep_state = app_state.clone();
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(SWEEP_INTERVAL);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            ticker.tick().await;
            if let Err(e) = sweep_once(&sweep_state).await {
                error!(error = %e, "unban sweep failed");
            }
        }
    });

    let router = web::router(app_state.clone());
    let listener = tokio::net::TcpListener::bind(&cfg.web.bind)
        .await
        .with_context(|| format!("binding web server to {}", cfg.web.bind))?;
    info!(bind = %cfg.web.bind, "web UI listening");

    axum::serve(listener, router)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
            info!("shutting down");
        })
        .await
        .context("web server error")?;

    Ok(())
}

async fn sweep_once(state: &web::AppState) -> Result<()> {
    let ttl = Duration::from_secs(state.current_settings().bans.unban_after_secs);
    let expired = {
        let guard = state.store.lock().await;
        guard.expired(ttl)
    };
    if expired.is_empty() {
        return Ok(());
    }
    let Some(client) = state.current_qbit() else {
        warn!(count = expired.len(), "have expired bans but qBittorrent is not connected; skipping sweep");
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
