#!/bin/sh
# Starts SEBO as PUID:PGID. If the container runs as root, the permissions
# on /data are set first, then it switches to the target user.
set -eu

# The database and backups contain the 2FA secret: readable only by the app user.
umask 077

PUID="${PUID:-99}"
PGID="${PGID:-100}"
DATA_DIR="${DATA_DIR:-/data}"

if [ "$(id -u)" = "0" ]; then
  mkdir -p "$DATA_DIR"
  # Only change everything if the owner differs (saves time with many images).
  if [ "$(stat -c '%u:%g' "$DATA_DIR")" != "$PUID:$PGID" ]; then
    echo "Setting owner of $DATA_DIR to $PUID:$PGID"
    if ! chown -R -h "$PUID:$PGID" "$DATA_DIR"; then
      echo "ERROR: could not set permissions on $DATA_DIR." >&2
      echo "The folder on the host must be readable by root (e.g. chmod 755) or" >&2
      echo "already belong to $PUID:$PGID (chown -R $PUID:$PGID <folder>)." >&2
      exit 1
    fi
  fi
  exec su-exec "$PUID:$PGID" /usr/local/bin/sebo "$@"
fi

exec /usr/local/bin/sebo "$@"
