FROM rust:1.85-bookworm AS builder
WORKDIR /build

COPY Cargo.toml Cargo.lock* ./
COPY src ./src
COPY templates ./templates

RUN cargo build --release --locked || cargo build --release

FROM debian:bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates gosu \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd -g 1000 peerreaper \
    && useradd -r -u 1000 -g peerreaper -M -d /app peerreaper \
    && mkdir -p /config /data /app \
    && chown peerreaper:peerreaper /config /data /app

WORKDIR /app

COPY --from=builder /build/target/release/peerreaper /usr/local/bin/peerreaper
COPY docker/entrypoint.sh /usr/local/bin/entrypoint.sh
RUN chmod +x /usr/local/bin/entrypoint.sh

ENV PEERREAPER_CONFIG=/config/config.toml \
    PEERREAPER_STATE_DIR=/data \
    PUID=1000 \
    PGID=1000
EXPOSE 7878
VOLUME ["/config", "/data"]

ENTRYPOINT ["/usr/local/bin/entrypoint.sh"]
