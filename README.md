<p align="center">
  <img src="peerreaper.png" alt="PeerReaper" width="500">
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
    image: ghcr.io/L-Cie/peerreaper:latest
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
      - ./data:/data
```

 Open `http://<host>:7878`, sign in with the password from `PEERREAPER_WEB_PASSWORD`, and point the app at your qBittorrent instance via the settings panel.

> GHCR images are private by default. After the first successful CI run, mark the package public in your repo's package settings if you want to pull without authentication.

## Configuration

Everything lives in a single data directory (`/data` in Docker, `./data` when running from source). The directory holds:

- `config.toml` — optional bootstrap (web bind + password)
- `settings.json` — runtime settings written by the web UI (qBit URL/creds, unban TTL)
- `bans.json` — IPs PeerReaper has banned, with timestamps

Bootstrap settings can be supplied via `config.toml` **or** via environment variables. Environment variables win.

### Bootstrap (set before first run)

| Setting          | Env var                    | Default     | Notes                                      |
| ---------------- | -------------------------- | ----------- | ------------------------------------------ |
| Web bind address | `PEERREAPER_WEB_BIND`      | —           | e.g. `0.0.0.0:7878`                        |
| Web password     | `PEERREAPER_WEB_PASSWORD`  | —           | Required. Anyone with this can read creds. |
| Data directory   | `PEERREAPER_DATA_DIR`      | `/data`     | Holds `config.toml`, `settings.json`, `bans.json`. |
| PUID / PGID      | `PUID` / `PGID`            | `1000`      | UID/GID the binary runs as (Docker only).  |

### Runtime (set via the web UI)

These live in `<data_dir>/settings.json` and are edited from the **qBittorrent connection** panel:

- qBit URL, username, password
- Unban-after duration (seconds)

For first-run convenience inside Docker, the following env vars seed `settings.json` if it doesn't exist yet: `PEERREAPER_QBIT_URL`, `PEERREAPER_QBIT_USERNAME`, `PEERREAPER_QBIT_PASSWORD`, `PEERREAPER_UNBAN_AFTER_SECS`.

### Example `<data_dir>/config.toml`

```toml
[web]
bind = "0.0.0.0:7878"
password = "change-me"
```

## Building from source

Requires Rust (latest stable; tested with 1.95).

```sh
cargo build --release
PEERREAPER_DATA_DIR=./data ./target/release/peerreaper
```

By default the binary reads/writes a `./data` directory in the working directory; override with `PEERREAPER_DATA_DIR=/path/to/dir`.

## Security notes

- The web UI password is stored in plain text in `config.toml` / env. Use file permissions appropriately and do not expose the UI to the public internet without a reverse proxy and TLS.
- Sessions are in-memory: restarting the binary logs everyone out.
- CSRF protection is not implemented; `SameSite=Lax` on the session cookie covers the common cases. Don't run untrusted scripts on the same machine.

## License

MIT
