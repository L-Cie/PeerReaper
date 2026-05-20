<p align="center">
  <img src="peerreaper.png" alt="PeerReaper" width="320">
</p>

<h1 align="center">PeerReaper</h1>

<p align="center">
  A small self-hosted companion for qBittorrent that finds and bans slow leechers automatically — with a web UI for the bits you want to drive yourself.
</p>

<p align="center">
  <a href="https://github.com/l-cie/peerreaper/actions/workflows/docker.yml"><img src="https://github.com/l-cie/peerreaper/actions/workflows/docker.yml/badge.svg" alt="Build"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue.svg" alt="MIT License"></a>
</p>

---

## What it does

qBittorrent will happily keep uploading to peers that barely consume any bandwidth, slowly burning your upload slots. PeerReaper watches the per-peer upload speed of your seeding torrents and bans peers whose download from you stays below a configurable threshold. Bans are time-boxed and lifted automatically.

You also get a small web UI to:

- See which peers are actively downloading from you (sortable table, auto-refreshing)
- Ban or unban a peer manually
- Configure the qBit connection and auto-ban behaviour
- Wipe the entire ban list with one click

## Features

- Connects to qBittorrent (WebUI API v2.x)
- Single-password web UI on a configurable port
- **Auto-ban slow leechers** — peers below a KiB/s threshold for two consecutive sweeps are banned
- **Configurable scope** — by default only seed-only torrents are watched; optionally include actively-downloading ones
- **Auto-unban** — every ban gets a TTL and is lifted when it expires
- Manual ban from the dashboard; manual unban from the bans page; **unban-all** in one click
- Last observed download speed is recorded alongside every ban
- State persists across restarts as plain JSON files
- Multi-arch-ready Dockerfile with PUID/PGID support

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

Open `http://<host>:8642`, sign in with the password you set above, then point PeerReaper at your qBittorrent instance under **Settings → qBittorrent instance**.

## Configuration

PeerReaper has exactly two configuration surfaces:

1. **Environment variables** for bootstrap — web bind, web password, data dir
2. **The web UI** for everything else — qBit URL/credentials, auto-ban behaviour, unban duration

No other config files. No overlap between the two.

### Environment variables

| Setting          | Env var                    | Default          | Notes                                                         |
| ---------------- | -------------------------- | ---------------- | ------------------------------------------------------------- |
| Web bind         | `PEERREAPER_WEB_BIND`      | `0.0.0.0:8642`   |                                                               |
| Web password     | `PEERREAPER_WEB_PASSWORD`  | —                | **Required.** Protects the web UI.                            |
| Data directory   | `PEERREAPER_DATA_DIR`      | `/data` (Docker) | Holds `settings.json` and `bans.json`.                        |
| PUID / PGID      | `PUID` / `PGID`            | `1000`           | UID/GID the binary runs as (Docker only).                     |
| Log filter       | `RUST_LOG`                 | `info`           | Standard `tracing-subscriber` env filter.                     |

For first-run convenience, `PEERREAPER_QBIT_URL`, `PEERREAPER_QBIT_USERNAME`, `PEERREAPER_QBIT_PASSWORD` and `PEERREAPER_UNBAN_AFTER_SECS` will seed `settings.json` if it doesn't exist yet.

### Files in the data directory

| File            | Written by                | Purpose                                          |
| --------------- | ------------------------- | ------------------------------------------------ |
| `settings.json` | Web UI / first-run seed   | qBit credentials, ban settings                   |
| `bans.json`     | Sweep, manual ban / unban | IPs PeerReaper banned + last observed DL speed   |

## How it works

A background sweep runs every 30 seconds. On each sweep, PeerReaper:

1. Fetches the active torrents and their peer lists from qBittorrent.
2. For each peer that is currently downloading from you (`up_speed > 0`), records the rate.
3. If a peer has been observed below the configured threshold across **two consecutive sweeps**, it's added to qBittorrent's banned-IPs list and stamped in `bans.json`.
4. Any ban older than the configured TTL is removed.

The two-sweep requirement gives newly-connected peers a 30–60 second grace window so they aren't punished for not ramping up instantly.

## Building from source

Requires a current Rust toolchain (1.85 or newer).

```sh
cargo build --release
PEERREAPER_WEB_PASSWORD=change-me ./target/release/peerreaper
```

By default the binary reads and writes a `./data` directory relative to the working directory. Override with `PEERREAPER_DATA_DIR`.

## Security notes

- The web password is read from an environment variable. Use Docker secrets or a `.env` file with restrictive permissions; do not commit it.
- Sessions are stored in memory only — restarting the binary signs everyone out.
- CSRF protection is not implemented. `SameSite=Lax` on the session cookie covers the common cases but is not airtight; do not expose the UI to untrusted networks without a reverse proxy that adds its own protections.
- The UI ships HTTP only. Put it behind a reverse proxy (Caddy, nginx, Traefik) for TLS.

## License

[MIT](LICENSE)
