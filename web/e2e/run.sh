#!/bin/sh
# End-to-end test in the browser: registration, groups, invitations, account.
# Needs Playwright globally (npm i -g playwright) and a built frontend
# (npm run build). Starts its own server with empty data on port 8099.
set -u
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
TMP=$(mktemp -d)
trap 'kill $SERVER 2>/dev/null; rm -rf "$TMP"' EXIT
mkdir -m 700 "$TMP/data" "$TMP/shots"
(cd "$ROOT" && cargo build -q) || exit 1
DATA_DIR="$TMP/data" PORT=8099 REGISTRATION=true "$ROOT/target/debug/sebo" > "$TMP/server.log" 2>&1 &
SERVER=$!
for _ in $(seq 1 50); do curl -s -o /dev/null http://127.0.0.1:8099/api/auth/status && break; sleep 0.2; done
NODE_PATH=$(npm root -g) node "$(dirname "$0")/multiuser.mjs" "${SHOTS:-$TMP/shots}"
