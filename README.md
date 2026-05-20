<p align="center">
  <img src="peerreaper.png" alt="PeerReaper" width="500">
</p>

<h1 align="center">PeerReaper</h1>

<p align="center">
  Monitor and manage peers in your qBittorrent instance from a small self-hosted web UI.
</p>

---

## Features

- Connect and authenticate to a qBittorrent 5.1.4 Web API instance
- Web UI with single-password login
- Dashboard: active peers (only those downloading at > 0 KB/s), sortable columns, fixed-height scrollable table
- **Automatic banning** of slow leechers — peers below a configurable KiB/s threshold are banned after they've been observed slow across two consecutive sweeps
- Scope toggle: by default only torrents that are *only seeding* are watched; optionally include actively-downloading torrents
- Manual ban from the dashboard; manual unban from the bans page; **unban-all** in one click
- Auto-unban after a configurable TTL
- Last observed download speed recorded with each ban
- Persistent state across restarts

## Quick start (Docker Compose)

```yaml
services:
  peerreaper:
    image: ghcr.io/l-cie/peerreaper:latest
    container_name: peerreaper
    restart: unless-stopped
    ports:
      - "8642:8642"
    environment:
      PUID: 1000
      PGID: 1000
      TZ: Etc/UTC
      PEERREAPER_WEB_BIND: 0.0.0.0:8642
      PEERREAPER_WEB_PASSWORD: change-me
    volumes:
      - ./data:/data
```

 Open `http://<host>:8642`, sign in with the password from `PEERREAPER_WEB_PASSWORD`, and point the app at your qBittorrent instance via the settings panel.

> GHCR images are private by default. After the first successful CI run, mark the package public in your repo's package settings if you want to pull without authentication.

## Configuration

PeerReaper has exactly two configuration surfaces:

1. **Environment variables** for bootstrap — web bind, web password, data dir
2. **The web UI** for everything else — qBit URL/creds, ban thresholds, etc.

Nothing else. No second config file, no overlap.

### Bootstrap (environment variables)

| Setting          | Env var                    | Default          | Notes                                       |
| ---------------- | -------------------------- | ---------------- | ------------------------------------------- |
| Web bind address | `PEERREAPER_WEB_BIND`      | `0.0.0.0:8642`   |                                             |
| Web password     | `PEERREAPER_WEB_PASSWORD`  | —                | **Required.** Protects the web UI.          |
| Data directory   | `PEERREAPER_DATA_DIR`      | `/data` (Docker) | Holds `settings.json` + `bans.json`.        |
| PUID / PGID      | `PUID` / `PGID`            | `1000`           | UID/GID the binary runs as (Docker only).   |

### Runtime (the web UI)

Everything qBit-related lives in `<data_dir>/settings.json`, written from the **Settings** page:

- qBit URL, username, password
- Unban-after duration
- Auto-ban toggle, KiB/s threshold, watch-during-download toggle

For first-run convenience, these env vars seed `settings.json` if it doesn't exist yet: `PEERREAPER_QBIT_URL`, `PEERREAPER_QBIT_USERNAME`, `PEERREAPER_QBIT_PASSWORD`, `PEERREAPER_UNBAN_AFTER_SECS`.

### Files in the data directory

| File            | Written by              | Purpose                                          |
| --------------- | ----------------------- | ------------------------------------------------ |
| `settings.json` | Web UI / first-run seed | qBit creds, ban settings                         |
| `bans.json`     | Sweep + manual ban/unban| IPs PeerReaper banned + last observed DL speed   |

## Building from source

Requires Rust (latest stable; tested with 1.95).

```sh
cargo build --release
PEERREAPER_WEB_PASSWORD=change-me ./target/release/peerreaper
```

By default the binary reads/writes a `./data` directory in the working directory; override with `PEERREAPER_DATA_DIR=/path/to/dir`.

## Security notes

- The web UI password is in env — use Docker secrets or a `.env` file with restrictive permissions; don't commit it.
- Sessions are in-memory: restarting the binary logs everyone out.
- CSRF protection is not implemented; `SameSite=Lax` on the session cookie covers the common cases. Don't run untrusted scripts on the same machine.

## License

MIT
