<p align="center">
  <img src="peerreaper.png" alt="PeerReaper" width="200">
</p>

<h1 align="center">PeerReaper</h1>

<p align="center">
  Monitor and manage peers in your qBittorrent instance from a small self-hosted web UI.
</p>

---

## Status

Early. The pieces that exist today:

- Connect and authenticate to a qBittorrent 5.1.4 Web API instance
- Web UI with single-password login
- View peers across active torrents
- Manually ban a peer's IP
- View tracked bans and unban manually
- Auto-unban tracked bans after a configurable TTL
- Persistent state across restarts (JSON files)

Not yet implemented:

- Automatic banning of peers below a download-speed threshold (the eventual purpose)
- Per-torrent peer detail / sorting / filtering in the UI

## Quick start (Docker Compose)

```yaml
services:
  peerreaper:
    image: ghcr.io/OWNER/peerreaper:latest
    container_name: peerreaper
    restart: unless-stopped
    ports:
      - "7878:7878"
    environment:
      PUID: 1000
      PGID: 1000
      TZ: Etc/UTC
      PEERREAPER_WEB_BIND: 0.0.0.0:7878
      PEERREAPER_WEB_PASSWORD: change-me
    volumes:
      - ./config:/config
      - ./data:/data
```

Replace `OWNER` with your GitHub user/org. Open `http://<host>:7878`, sign in with the password from `PEERREAPER_WEB_PASSWORD`, and point the app at your qBittorrent instance via the settings panel.

> GHCR images are private by default. After the first successful CI run, mark the package public in your repo's package settings if you want to pull without authentication.

## Configuration

All bootstrap settings can be supplied via `config.toml` (mounted at `/config/config.toml`) **or** via environment variables. Environment variables win.

### Bootstrap (set before first run)

| Setting          | Env var                    | Default        | Notes                                      |
| ---------------- | -------------------------- | -------------- | ------------------------------------------ |
| Web bind address | `PEERREAPER_WEB_BIND`      | —              | e.g. `0.0.0.0:7878`                        |
| Web password     | `PEERREAPER_WEB_PASSWORD`  | —              | Required. Anyone with this can read creds. |
| State directory  | `PEERREAPER_STATE_DIR`     | `/data`        | Holds `settings.json` and `bans.json`.     |
| PUID / PGID      | `PUID` / `PGID`            | `1000`         | UID/GID the binary runs as (Docker only).  |

### Runtime (set via the web UI)

These live in `<state_dir>/settings.json` and are edited from the **qBittorrent connection** panel:

- qBit URL, username, password
- Unban-after duration (seconds)

For first-run convenience inside Docker, the following env vars seed `settings.json` if it doesn't exist yet: `PEERREAPER_QBIT_URL`, `PEERREAPER_QBIT_USERNAME`, `PEERREAPER_QBIT_PASSWORD`, `PEERREAPER_UNBAN_AFTER_SECS`.

### Example `config.toml`

```toml
[web]
bind = "0.0.0.0:7878"
password = "change-me"

[state]
dir = "/data"
```

## Building from source

Requires Rust (latest stable; tested with 1.95).

```sh
cargo build --release
./target/release/peerreaper
```

The binary expects `config.toml` in the working directory (or override with `PEERREAPER_CONFIG=/path/to/config.toml`).

## How peer state is stored

- `<state_dir>/settings.json` — runtime-mutable settings (qBit creds, unban TTL). Written by the web UI.
- `<state_dir>/bans.json` — `{ip: unix_timestamp}` map of bans PeerReaper has applied. Only these are auto-unbanned; manually-set bans in qBittorrent are left alone.

## Security notes

- The web UI password is stored in plain text in `config.toml` / env. Use file permissions appropriately and do not expose the UI to the public internet without a reverse proxy and TLS.
- Sessions are in-memory: restarting the binary logs everyone out.
- CSRF protection is not implemented; `SameSite=Lax` on the session cookie covers the common cases. Don't run untrusted scripts on the same machine.

## License

MIT
