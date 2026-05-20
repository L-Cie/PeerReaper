use crate::qbit::{Peer, QbitClient};
use crate::settings::{QbitCreds, Settings};
use crate::state::{BanEntry, BanStore};
use askama::Template;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Form, Router};
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use rand::Rng;
use serde::Deserialize;
use std::cmp::Ordering;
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
    pub qbit_version: RwLock<Option<String>>,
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

    pub fn current_version(&self) -> Option<String> {
        self.qbit_version.read().ok().and_then(|g| g.clone())
    }

    pub fn set_qbit(&self, client: Option<Arc<QbitClient>>) {
        *self.qbit.write().unwrap() = client;
    }

    pub fn set_version(&self, version: Option<String>) {
        *self.qbit_version.write().unwrap() = version;
    }
}

pub fn router(state: Arc<AppState>) -> Router {
    Router::new()
        // pages
        .route("/", get(dashboard_page))
        .route("/bans", get(bans_page))
        .route("/settings", get(settings_page))
        .route("/settings/qbit", post(save_qbit))
        .route("/settings/autoban", post(save_autoban))
        .route("/settings/unban", post(save_unban))
        .route("/settings/test", post(test_settings))
        // partials (htmx swaps)
        .route("/peers/list", get(peers_partial))
        .route("/bans/list", get(bans_partial))
        // actions
        .route("/peers/ban", post(ban_peer))
        .route("/bans/unban", post(unban_peer))
        .route("/bans/unban-all", post(unban_all))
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

// -- Templates ----------------------------------------------------------------

#[derive(Template)]
#[template(path = "login.html")]
struct LoginTemplate {
    error: Option<String>,
}

#[derive(Template)]
#[template(path = "dashboard.html")]
struct DashboardTemplate {
    qbit_connected: bool,
    qbit_url: String,
    qbit_version: Option<String>,
    page: &'static str,
    peers: Vec<Peer>,
    peers_error: Option<String>,
    sort: String,
    dir: String,
}

#[derive(Template)]
#[template(path = "bans.html")]
struct BansPageTemplate {
    qbit_connected: bool,
    qbit_url: String,
    qbit_version: Option<String>,
    page: &'static str,
    bans: Vec<BanRow>,
    bans_error: Option<String>,
}

#[derive(Template)]
#[template(path = "settings.html")]
struct SettingsPageTemplate {
    qbit_connected: bool,
    qbit_url: String,
    qbit_version: Option<String>,
    page: &'static str,
    settings: Settings,
}

#[derive(Template)]
#[template(path = "_peers.html")]
struct PeersTemplate {
    peers: Vec<Peer>,
    peers_error: Option<String>,
    qbit_connected: bool,
    sort: String,
    dir: String,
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
    pub last_speed_bps: u64,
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
    pub fn last_speed_human(&self) -> String {
        if self.last_speed_bps == 0 {
            "—".to_string()
        } else {
            format_speed(self.last_speed_bps)
        }
    }
}

// -- Login flow ---------------------------------------------------------------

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
    let matches = expected.len() == provided.len() && bool::from(expected.ct_eq(provided));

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

// -- Pages --------------------------------------------------------------------

async fn dashboard_page(
    State(state): State<Arc<AppState>>,
    Query(sort): Query<PeerSort>,
) -> Response {
    let settings = state.current_settings();
    let qbit = state.current_qbit();
    let qbit_connected = qbit.is_some();

    let (peers, peers_error) = match &qbit {
        Some(c) => match c.all_peers().await {
            Ok(p) => (sorted_and_filtered_peers(p, &sort.sort, &sort.dir), None),
            Err(e) => (Vec::new(), Some(format!("{e:#}"))),
        },
        None => (Vec::new(), Some("qBittorrent not configured.".into())),
    };

    render(&DashboardTemplate {
        qbit_connected,
        qbit_url: settings.qbit.url,
        qbit_version: state.current_version(),
        page: "dashboard",
        peers,
        peers_error,
        sort: sort.sort,
        dir: sort.dir,
    })
}

async fn bans_page(State(state): State<Arc<AppState>>) -> Response {
    let settings = state.current_settings();
    let bans = build_ban_rows(&state).await;

    render(&BansPageTemplate {
        qbit_connected: state.current_qbit().is_some(),
        qbit_url: settings.qbit.url,
        qbit_version: state.current_version(),
        page: "bans",
        bans,
        bans_error: None,
    })
}

async fn settings_page(State(state): State<Arc<AppState>>) -> Response {
    let settings = state.current_settings();

    render(&SettingsPageTemplate {
        qbit_connected: state.current_qbit().is_some(),
        qbit_url: settings.qbit.url.clone(),
        qbit_version: state.current_version(),
        page: "settings",
        settings,
    })
}

// -- Partials -----------------------------------------------------------------

#[derive(Deserialize)]
struct PeerSort {
    #[serde(default = "default_sort")]
    sort: String,
    #[serde(default = "default_dir")]
    dir: String,
}

fn default_sort() -> String {
    "up".into()
}
fn default_dir() -> String {
    "asc".into()
}

async fn peers_partial(
    State(state): State<Arc<AppState>>,
    Query(sort): Query<PeerSort>,
) -> Response {
    let qbit = state.current_qbit();
    let qbit_connected = qbit.is_some();
    let (peers, peers_error) = match qbit {
        Some(c) => match c.all_peers().await {
            Ok(p) => (sorted_and_filtered_peers(p, &sort.sort, &sort.dir), None),
            Err(e) => (Vec::new(), Some(format!("{e:#}"))),
        },
        None => (Vec::new(), Some("qBittorrent not configured.".into())),
    };
    render(&PeersTemplate {
        peers,
        peers_error,
        qbit_connected,
        sort: sort.sort,
        dir: sort.dir,
    })
}

async fn bans_partial(State(state): State<Arc<AppState>>) -> Response {
    let bans = build_ban_rows(&state).await;
    render(&BansTemplate {
        bans,
        bans_error: None,
    })
}

fn sorted_and_filtered_peers(peers: Vec<Peer>, sort: &str, dir: &str) -> Vec<Peer> {
    let mut filtered: Vec<Peer> = peers.into_iter().filter(|p| p.up_speed > 0).collect();
    let asc = dir != "desc";
    match sort {
        "ip" => filtered.sort_by(|a, b| a.ip.cmp(&b.ip)),
        "port" => filtered.sort_by_key(|p| p.port),
        "client" => filtered.sort_by(|a, b| a.client.cmp(&b.client)),
        "country" => filtered.sort_by(|a, b| a.country.cmp(&b.country)),
        "torrent" => filtered.sort_by(|a, b| a.torrent_name.cmp(&b.torrent_name)),
        "tracker" => filtered.sort_by(|a, b| a.tracker_host().cmp(&b.tracker_host())),
        "dl" => filtered.sort_by_key(|p| p.dl_speed),
        "progress" => filtered.sort_by(|a, b| {
            a.progress
                .partial_cmp(&b.progress)
                .unwrap_or(Ordering::Equal)
        }),
        _ => filtered.sort_by_key(|p| p.up_speed),
    }
    if !asc {
        filtered.reverse();
    }
    filtered
}

async fn build_ban_rows(state: &AppState) -> Vec<BanRow> {
    let ttl = state.current_settings().bans.unban_after_secs as i64;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let snapshot: Vec<(String, BanEntry)> = {
        let guard = state.store.lock().await;
        guard.snapshot()
    };
    let mut rows: Vec<BanRow> = snapshot
        .into_iter()
        .map(|(ip, e)| {
            let age = (now - e.banned_at as i64).max(0);
            BanRow {
                ip,
                age_secs: age as u64,
                remaining_secs: ttl - age,
                last_speed_bps: e.last_speed_bps,
            }
        })
        .collect();
    rows.sort_by(|a, b| a.remaining_secs.cmp(&b.remaining_secs));
    rows
}

// -- Actions ------------------------------------------------------------------

#[derive(Deserialize)]
struct BanForm {
    ip: String,
    #[serde(default)]
    speed_bps: u64,
}

async fn ban_peer(State(state): State<Arc<AppState>>, Form(form): Form<BanForm>) -> Response {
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
            if let Err(e) = guard.record(&ip, form.speed_bps) {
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

#[derive(Deserialize)]
struct IpForm {
    ip: String,
}

async fn unban_peer(State(state): State<Arc<AppState>>, Form(form): Form<IpForm>) -> Response {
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

async fn unban_all(State(state): State<Arc<AppState>>) -> Response {
    let Some(qbit) = state.current_qbit() else {
        return (StatusCode::BAD_REQUEST, "qBittorrent not configured").into_response();
    };
    let ips: Vec<String> = {
        let guard = state.store.lock().await;
        guard.snapshot().into_iter().map(|(ip, _)| ip).collect()
    };
    if ips.is_empty() {
        return trigger_refresh();
    }
    info!(count = ips.len(), "unbanning all tracked peers");
    for ip in ips {
        match qbit.unban(&ip).await {
            Ok(_) => {
                let mut guard = state.store.lock().await;
                if let Err(e) = guard.forget(&ip) {
                    error!(ip = %ip, error = %e, "failed to update state file");
                }
            }
            Err(e) => {
                error!(ip = %ip, error = %e, "unban failed during unban-all; entry kept");
            }
        }
    }
    trigger_refresh()
}

// -- Settings save/test -------------------------------------------------------

#[derive(Deserialize)]
struct QbitForm {
    qbit_url: String,
    qbit_username: String,
    qbit_password: String,
}

#[derive(Deserialize)]
struct AutobanForm {
    #[serde(default)]
    slow_peer_enabled: Option<String>,
    min_dl_speed_kib_s: u64,
    #[serde(default)]
    watch_during_download: Option<String>,
}

#[derive(Deserialize)]
struct UnbanForm {
    unban_after_secs: u64,
}

fn effective_password(existing: &str, supplied: &str) -> String {
    if supplied.is_empty() {
        existing.to_string()
    } else {
        supplied.to_string()
    }
}

fn build_qbit_creds(form: &QbitForm, existing: &Settings) -> Result<QbitCreds, String> {
    if form.qbit_url.trim().is_empty() {
        return Err("qBittorrent URL is required.".into());
    }
    if form.qbit_username.trim().is_empty() {
        return Err("qBittorrent username is required.".into());
    }
    Ok(QbitCreds {
        url: form.qbit_url.trim().to_string(),
        username: form.qbit_username.trim().to_string(),
        password: effective_password(&existing.qbit.password, &form.qbit_password),
    })
}

async fn save_qbit(State(state): State<Arc<AppState>>, Form(form): Form<QbitForm>) -> Response {
    let existing = state.current_settings();
    let creds = match build_qbit_creds(&form, &existing) {
        Ok(c) => c,
        Err(msg) => return result(false, msg),
    };

    let mut new_settings = existing;
    new_settings.qbit = creds;

    if let Err(e) = new_settings.save(&state.settings_path) {
        return result(false, format!("Failed to save: {e:#}"));
    }

    let client = match QbitClient::new(&new_settings.qbit) {
        Ok(c) => Arc::new(c),
        Err(e) => {
            *state.settings.write().unwrap() = new_settings;
            state.set_qbit(None);
            state.set_version(None);
            return result(
                false,
                format!("qBittorrent settings saved, but URL is invalid: {e:#}"),
            );
        }
    };

    let login_result = client.login().await;
    *state.settings.write().unwrap() = new_settings;

    match login_result {
        Ok(_) => {
            let version = client.version().await.ok();
            state.set_qbit(Some(client));
            state.set_version(version.clone());
            let msg = match version {
                Some(v) => format!("qBittorrent settings saved. Connected to {v}."),
                None => "qBittorrent settings saved. Connected.".to_string(),
            };
            result(true, msg)
        }
        Err(e) => {
            state.set_qbit(None);
            state.set_version(None);
            result(
                false,
                format!("qBittorrent settings saved, but connection failed: {e:#}"),
            )
        }
    }
}

async fn save_autoban(
    State(state): State<Arc<AppState>>,
    Form(form): Form<AutobanForm>,
) -> Response {
    let mut new_settings = state.current_settings();
    new_settings.bans.slow_peer_enabled = form.slow_peer_enabled.is_some();
    new_settings.bans.min_dl_speed_kib_s = form.min_dl_speed_kib_s;
    new_settings.bans.watch_during_download = form.watch_during_download.is_some();

    if let Err(e) = new_settings.save(&state.settings_path) {
        return result(false, format!("Failed to save: {e:#}"));
    }
    *state.settings.write().unwrap() = new_settings;
    result(true, "Auto-ban settings saved.".to_string())
}

async fn save_unban(State(state): State<Arc<AppState>>, Form(form): Form<UnbanForm>) -> Response {
    if form.unban_after_secs == 0 {
        return result(
            false,
            "Unban duration must be greater than zero.".to_string(),
        );
    }

    let mut new_settings = state.current_settings();
    new_settings.bans.unban_after_secs = form.unban_after_secs;

    if let Err(e) = new_settings.save(&state.settings_path) {
        return result(false, format!("Failed to save: {e:#}"));
    }
    *state.settings.write().unwrap() = new_settings;
    result(true, "Unban duration saved.".to_string())
}

async fn test_settings(State(state): State<Arc<AppState>>, Form(form): Form<QbitForm>) -> Response {
    let existing = state.current_settings();
    let creds = match build_qbit_creds(&form, &existing) {
        Ok(c) => c,
        Err(msg) => return result(false, msg),
    };

    let client = match QbitClient::new(&creds) {
        Ok(c) => c,
        Err(e) => return result(false, format!("Invalid URL: {e:#}")),
    };

    match client.login().await {
        Ok(_) => match client.version().await {
            Ok(v) => result(true, format!("Connected. qBittorrent {v}.")),
            Err(e) => result(false, format!("Login OK, version check failed: {e:#}")),
        },
        Err(e) => result(false, format!("Connection failed: {e:#}")),
    }
}

fn result(ok: bool, message: String) -> Response {
    render(&SettingsResultTemplate { ok, message })
}

// -- Helpers ------------------------------------------------------------------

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
