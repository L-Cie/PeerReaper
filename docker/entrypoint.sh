#!/bin/sh
set -e

PUID="${PUID:-1000}"
PGID="${PGID:-1000}"

if ! [ "$PUID" -eq "$PUID" ] 2>/dev/null; then
    echo "entrypoint: PUID must be numeric (got '$PUID')" >&2
    exit 1
fi
if ! [ "$PGID" -eq "$PGID" ] 2>/dev/null; then
    echo "entrypoint: PGID must be numeric (got '$PGID')" >&2
    exit 1
fi

current_uid="$(id -u peerreaper)"
current_gid="$(id -g peerreaper)"

if [ "$current_gid" != "$PGID" ]; then
    groupmod -o -g "$PGID" peerreaper
    usermod -o -g "$PGID" peerreaper
fi
if [ "$current_uid" != "$PUID" ]; then
    usermod -o -u "$PUID" peerreaper
fi

for dir in /config /data; do
    if [ -d "$dir" ]; then
        chown peerreaper:peerreaper "$dir" 2>/dev/null || true
    fi
done

echo "entrypoint: running as uid=$PUID gid=$PGID"
exec gosu peerreaper /usr/local/bin/peerreaper "$@"
