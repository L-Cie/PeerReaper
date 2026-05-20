use crate::qbit::{Peer, QbitClient};
use crate::settings::{BanSettings, QbitCreds, Settings};
use crate::state::BanStore;
use askama::Template;
use axum::extract::State;
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Form, Router};
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use rand::Rng;
use serde::Deserialize;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};
use subtle::ConstantTimeEq;
use tokio::sync::Mutex;
use tracing::{error, info, warn};

const SESSION_COOKIE: &str = "pr_session";
const ICON_PNG: &[u8] = include_bytes!("../peerreaper.png");

pub struct AppState {
    pub web_password: String,
    pub settings_path: PathBuf,
    pub settings: RwLock<Settings>,
    pub qbit: RwLock<Option<Arc<QbitClient>>>,
    pub store: Mutex<BanStore>,
    pub sessions: RwLock<HashSet<String>>,
}

impl AppState {
    pub fn current_qbit(&self) -> Option<Arc<QbitClient>> {
        self.qbit.read().ok().and_then(|g| g.clone())
    }

    pub fn current_settings(&self) -> Settings {
        self.settings.read().unwrap().clone()
    }

    pub fn set_qbit(&self, client: Option<Arc<QbitClient>>) {
        *self.qbit.write().unwrap() = client;
    }
}

pub fn router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/", get(dashboard))
        .route("/peers", get(peers_partial))
        .route("/peers/ban", post(ban_peer))
        .route("/bans", get(bans_partial))
        .route("/bans/unban", post(unban_peer))
        .route("/settings", post(save_settings))
        .route("/settings/test", post(test_settings))
        .route("/logout", post(do_logout))
        .route_layer(axum::middleware::from_fn_with_state(
            state.clone(),
            require_auth,
        ))
        .route("/login", get(login_page).post(do_login))
        .route("/icon.png", get(icon))
        .with_state(state)
}

async fn icon() -> Response {
    (
        [
            (axum::http::header::CONTENT_TYPE, "image/png"),
            (axum::http::header::CACHE_CONTROL, "public, max-age=86400"),
        ],
        ICON_PNG,
    )
        .into_response()
}

async fn require_auth(
    State(state): State<Arc<AppState>>,
    jar: CookieJar,
    req: axum::extract::Request,
    next: Next,
) -> Response {
    let token = jar.get(SESSION_COOKIE).map(|c| c.value().to_string());
    let ok = match token {
        Some(t) => state.sessions.read().unwrap().contains(&t),
        None => false,
    };
    if ok {
        next.run(req).await
    } else {
        Redirect::to("/login").into_response()
    }
}

#[derive(Template)]
#[template(path = "login.html")]
struct LoginTemplate {
    error: Option<String>,
}

#[derive(Template)]
#[template(path = "dashboard.html")]
struct DashboardTemplate {
    settings: Settings,
    qbit_connected: bool,
    peers: Vec<Peer>,
    peers_error: Option<String>,
    bans: Vec<BanRow>,
    bans_error: Option<String>,
}

#[derive(Template)]
#[template(path = "_peers.html")]
struct PeersTemplate {
    peers: Vec<Peer>,
    peers_error: Option<String>,
    qbit_connected: bool,
}

#[derive(Template)]
#[template(path = "_bans.html")]
struct BansTemplate {
    bans: Vec<BanRow>,
    bans_error: Option<String>,
}

#[derive(Template)]
#[template(path = "_settings_result.html")]
struct SettingsResultTemplate {
    ok: bool,
    message: String,
}

#[derive(Clone)]
pub struct BanRow {
    pub ip: String,
    pub age_secs: u64,
    pub remaining_secs: i64,
}

impl BanRow {
    pub fn age_human(&self) -> String {
        format_duration(self.age_secs as i64)
    }
    pub fn remaining_human(&self) -> String {
        if self.remaining_secs <= 0 {
            "due now".to_string()
        } else {
            format_duration(self.remaining_secs)
        }
    }
}

async fn login_page(jar: CookieJar, State(state): State<Arc<AppState>>) -> Response {
    if let Some(c) = jar.get(SESSION_COOKIE) {
        if state.sessions.read().unwrap().contains(c.value()) {
            return Redirect::to("/").into_response();
        }
    }
    render(&LoginTemplate { error: None })
}

#[derive(Deserialize)]
struct LoginForm {
    password: String,
}

async fn do_login(
    State(state): State<Arc<AppState>>,
    jar: CookieJar,
    Form(form): Form<LoginForm>,
) -> Response {
    let expected = state.web_password.as_bytes();
    let provided = form.password.as_bytes();
    let matches = expected.len() == provided.len()
        && bool::from(expected.ct_eq(provided));

    if !matches {
        return render(&LoginTemplate {
            error: Some("Incorrect password.".into()),
        });
    }

    let token = new_session_token();
    state.sessions.write().unwrap().insert(token.clone());

    let cookie = Cookie::build((SESSION_COOKIE, token))
        .http_only(true)
        .same_site(SameSite::Lax)
        .path("/")
        .build();
    (jar.add(cookie), Redirect::to("/")).into_response()
}

async fn do_logout(State(state): State<Arc<AppState>>, jar: CookieJar) -> Response {
    if let Some(c) = jar.get(SESSION_COOKIE) {
        state.sessions.write().unwrap().remove(c.value());
    }
    let removal = Cookie::build((SESSION_COOKIE, "")).path("/").build();
    let jar = jar.remove(removal);
    (jar, Redirect::to("/login")).into_response()
}

async fn dashboard(State(state): State<Arc<AppState>>) -> Response {
    let settings = state.current_settings();
    let qbit = state.current_qbit();
    let qbit_connected = qbit.is_some();

    let (peers, peers_error) = match &qbit {
        Some(c) => match c.all_peers().await {
            Ok(p) => (p, None),
            Err(e) => (Vec::new(), Some(format!("{e:#}"))),
        },
        None => (Vec::new(), Some("qBittorrent not configured.".into())),
    };

    let bans = build_ban_rows(&state).await;

    render(&DashboardTemplate {
        settings,
        qbit_connected,
        peers,
        peers_error,
        bans,
        bans_error: None,
    })
}

async fn peers_partial(State(state): State<Arc<AppState>>) -> Response {
    let qbit = state.current_qbit();
    let qbit_connected = qbit.is_some();
    let (peers, peers_error) = match qbit {
        Some(c) => match c.all_peers().await {
            Ok(p) => (p, None),
            Err(e) => (Vec::new(), Some(format!("{e:#}"))),
        },
        None => (Vec::new(), Some("qBittorrent not configured.".into())),
    };
    render(&PeersTemplate {
        peers,
        peers_error,
        qbit_connected,
    })
}

async fn bans_partial(State(state): State<Arc<AppState>>) -> Response {
    let bans = build_ban_rows(&state).await;
    render(&BansTemplate {
        bans,
        bans_error: None,
    })
}

async fn build_ban_rows(state: &AppState) -> Vec<BanRow> {
    let ttl = state.current_settings().bans.unban_after_secs as i64;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let snapshot = {
        let guard = state.store.lock().await;
        guard.snapshot()
    };
    let mut rows: Vec<BanRow> = snapshot
        .into_iter()
        .map(|(ip, ts)| {
            let age = (now - ts as i64).max(0);
            BanRow {
                ip,
                age_secs: age as u64,
                remaining_secs: ttl - age,
            }
        })
        .collect();
    rows.sort_by(|a, b| a.remaining_secs.cmp(&b.remaining_secs));
    rows
}

#[derive(Deserialize)]
struct IpForm {
    ip: String,
}

async fn ban_peer(
    State(state): State<Arc<AppState>>,
    Form(form): Form<IpForm>,
) -> Response {
    let ip = form.ip.trim().to_string();
    if ip.is_empty() {
        return (StatusCode::BAD_REQUEST, "ip required").into_response();
    }
    let Some(qbit) = state.current_qbit() else {
        return (StatusCode::BAD_REQUEST, "qBittorrent not configured").into_response();
    };
    match qbit.ban(&ip).await {
        Ok(_) => {
            let mut guard = state.store.lock().await;
            if let Err(e) = guard.record(&ip) {
                error!(ip = %ip, error = %e, "failed to record ban");
            } else {
                info!(ip = %ip, "manually banned");
            }
        }
        Err(e) => {
            error!(ip = %ip, error = %e, "ban failed");
            return (StatusCode::BAD_GATEWAY, format!("ban failed: {e:#}")).into_response();
        }
    }
    trigger_refresh()
}

async fn unban_peer(
    State(state): State<Arc<AppState>>,
    Form(form): Form<IpForm>,
) -> Response {
    let ip = form.ip.trim().to_string();
    if ip.is_empty() {
        return (StatusCode::BAD_REQUEST, "ip required").into_response();
    }
    let Some(qbit) = state.current_qbit() else {
        return (StatusCode::BAD_REQUEST, "qBittorrent not configured").into_response();
    };
    match qbit.unban(&ip).await {
        Ok(removed) => {
            if !removed {
                warn!(ip = %ip, "ip not in qbit banlist");
            }
            let mut guard = state.store.lock().await;
            if let Err(e) = guard.forget(&ip) {
                error!(ip = %ip, error = %e, "failed to update state file");
            } else {
                info!(ip = %ip, "manually unbanned");
            }
        }
        Err(e) => {
            error!(ip = %ip, error = %e, "unban failed");
            return (StatusCode::BAD_GATEWAY, format!("unban failed: {e:#}")).into_response();
        }
    }
    trigger_refresh()
}

#[derive(Deserialize)]
struct SettingsForm {
    qbit_url: String,
    qbit_username: String,
    qbit_password: String,
    unban_after_secs: u64,
    #[serde(default)]
    slow_peer_enabled: Option<String>,
    min_dl_speed_kib_s: u64,
    #[serde(default)]
    watch_during_download: Option<String>,
}

fn merge_settings(existing: &Settings, form: SettingsForm) -> Result<Settings, String> {
    if form.qbit_url.trim().is_empty() {
        return Err("qBittorrent URL is required.".into());
    }
    if form.qbit_username.trim().is_empty() {
        return Err("qBittorrent username is required.".into());
    }
    if form.unban_after_secs == 0 {
        return Err("Unban interval must be greater than zero.".into());
    }
    let password = if form.qbit_password.is_empty() {
        existing.qbit.password.clone()
    } else {
        form.qbit_password
    };
    Ok(Settings {
        qbit: QbitCreds {
            url: form.qbit_url.trim().to_string(),
            username: form.qbit_username.trim().to_string(),
            password,
        },
        bans: BanSettings {
            unban_after_secs: form.unban_after_secs,
            slow_peer_enabled: form.slow_peer_enabled.is_some(),
            min_dl_speed_kib_s: form.min_dl_speed_kib_s,
            watch_during_download: form.watch_during_download.is_some(),
        },
    })
}

async fn save_settings(
    State(state): State<Arc<AppState>>,
    Form(form): Form<SettingsForm>,
) -> Response {
    let existing = state.current_settings();
    let new_settings = match merge_settings(&existing, form) {
        Ok(s) => s,
        Err(msg) => return render(&SettingsResultTemplate { ok: false, message: msg }),
    };

    if let Err(e) = new_settings.save(&state.settings_path) {
        return render(&SettingsResultTemplate {
            ok: false,
            message: format!("Failed to save settings: {e:#}"),
        });
    }

    let client = match QbitClient::new(&new_settings.qbit) {
        Ok(c) => Arc::new(c),
        Err(e) => {
            *state.settings.write().unwrap() = new_settings;
            return render(&SettingsResultTemplate {
                ok: false,
                message: format!("Saved, but URL is invalid: {e:#}"),
            });
        }
    };

    let login_result = client.login().await;
    *state.settings.write().unwrap() = new_settings;

    match login_result {
        Ok(_) => {
            state.set_qbit(Some(client));
            render(&SettingsResultTemplate {
                ok: true,
                message: "Settings saved and connected.".into(),
            })
        }
        Err(e) => {
            state.set_qbit(None);
            render(&SettingsResultTemplate {
                ok: false,
                message: format!("Saved, but connection failed: {e:#}"),
            })
        }
    }
}

async fn test_settings(
    State(state): State<Arc<AppState>>,
    Form(form): Form<SettingsForm>,
) -> Response {
    let existing = state.current_settings();
    let candidate = match merge_settings(&existing, form) {
        Ok(s) => s,
        Err(msg) => return render(&SettingsResultTemplate { ok: false, message: msg }),
    };

    let client = match QbitClient::new(&candidate.qbit) {
        Ok(c) => c,
        Err(e) => {
            return render(&SettingsResultTemplate {
                ok: false,
                message: format!("Invalid URL: {e:#}"),
            });
        }
    };

    match client.login().await {
        Ok(_) => match client.version().await {
            Ok(v) => render(&SettingsResultTemplate {
                ok: true,
                message: format!("Connected. qBittorrent {v}."),
            }),
            Err(e) => render(&SettingsResultTemplate {
                ok: false,
                message: format!("Login OK, version check failed: {e:#}"),
            }),
        },
        Err(e) => render(&SettingsResultTemplate {
            ok: false,
            message: format!("Connection failed: {e:#}"),
        }),
    }
}

fn render<T: Template>(t: &T) -> Response {
    match t.render() {
        Ok(s) => Html(s).into_response(),
        Err(e) => {
            error!(error = %e, "template render failed");
            (StatusCode::INTERNAL_SERVER_ERROR, "template error").into_response()
        }
    }
}

fn trigger_refresh() -> Response {
    let mut headers = HeaderMap::new();
    headers.insert("HX-Trigger", HeaderValue::from_static("refresh"));
    (StatusCode::OK, headers, "").into_response()
}

fn new_session_token() -> String {
    let mut rng = rand::thread_rng();
    (0..32)
        .map(|_| {
            const CHARS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
            CHARS[rng.gen_range(0..CHARS.len())] as char
        })
        .collect()
}

fn format_duration(secs: i64) -> String {
    let abs = secs.unsigned_abs();
    let h = abs / 3600;
    let m = (abs % 3600) / 60;
    let s = abs % 60;
    let sign = if secs < 0 { "-" } else { "" };
    if h > 0 {
        format!("{sign}{h}h {m}m")
    } else if m > 0 {
        format!("{sign}{m}m {s}s")
    } else {
        format!("{sign}{s}s")
    }
}
