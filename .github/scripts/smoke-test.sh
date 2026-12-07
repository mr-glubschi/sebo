#!/bin/sh
# Smoke test for the finished image: starts the container with the same
# hardening options as the Unraid template and checks permissions, the
# commands in the container, login and API.
set -eu

IMAGE="${1:-sebo:test}"
DATA="$(mktemp -d)"
# Like a new appdata folder on Unraid (mktemp creates 700)
chmod 755 "$DATA"
BASE="http://127.0.0.1:8080"
JAR="$(mktemp)"

fail() {
  echo "ERROR: $*"
  docker logs sebo || true
  exit 1
}

docker run -d --name sebo -p 127.0.0.1:8080:8080 \
  --read-only --tmpfs /tmp \
  --security-opt no-new-privileges \
  --cap-drop ALL --cap-add CHOWN --cap-add SETUID --cap-add SETGID \
  --memory 512m --pids-limit 256 \
  -v "$DATA:/data" \
  "$IMAGE"

wait_healthy() {
  for _ in $(seq 1 30); do
    curl -fsS "$1/healthz" >/dev/null 2>&1 && return 0
    sleep 1
  done
  return 1
}

# JSON request with a cookie file: json <cookies> <path> <data>
json() {
  curl -sS -b "$1" -c "$1" -H "Origin: $BASE" -H 'Content-Type: application/json' -d "$3" "$BASE$2"
}

wait_healthy "$BASE" || fail "healthz does not respond"
echo "ok: running"

# Process runs as 99:100, data belongs to 99:100
docker top sebo -o pid,uid,gid,comm | grep -Eq ' 99 +100 +sebo$' || { docker top sebo -o pid,uid,gid,comm; fail "not running as 99:100"; }
[ "$(sudo stat -c '%u:%g' "$DATA/app.db")" = "99:100" ] || fail "database does not belong to 99:100"
# The database contains the 2FA secrets: only for the app user
[ "$(sudo stat -c '%a' "$DATA")" = "700" ] || fail "data folder not 700: $(sudo stat -c %a "$DATA")"
[ "$(sudo stat -c '%a' "$DATA/app.db")" = "600" ] || fail "database not 600: $(sudo stat -c %a "$DATA/app.db")"
echo "ok: user and permissions"

# Interface and security headers
curl -fsS "$BASE/" | grep -q '<div id="app">' || fail "index.html missing"
curl -fsSI "$BASE/" | grep -qi "content-security-policy: default-src 'self'" || fail "CSP missing"
echo "ok: interface"

# Registration is closed by default
curl -fsS "$BASE/api/auth/status" | grep -q '"registration":false' || fail "registration open"
STATUS="$(curl -s -o /dev/null -w '%{http_code}' -H "Origin: $BASE" -H 'Content-Type: application/json' \
  -d '{"username":"stranger","password":"smoketest-password-123"}' "$BASE/api/auth/register")"
[ "$STATUS" = "403" ] || fail "registration possible despite REGISTRATION=false ($STATUS)"
echo "ok: registration closed"

# Create a user via the console (password via stdin), QR code only in the output
ADD="$(echo "smoketest-password-123" | docker exec -i sebo add-user SmokeTest)" || fail "add-user: $ADD"
OTP_URL="$(echo "$ADD" | grep -o 'otpauth://[^ ]*' | head -1)"
[ -n "$OTP_URL" ] || fail "add-user without QR code"
docker logs sebo 2>&1 | grep -q 'otpauth://' && fail "QR code in the log"
docker exec sebo list-users | grep -q '^smoketest' || fail "list-users does not know smoketest"
echo "short" | docker exec -i sebo add-user second >/dev/null 2>&1 && fail "short password accepted"
[ "$(sudo stat -c '%u:%g' "$DATA/app.db")" = "99:100" ] || fail "database no longer belongs to 99:100 after add-user"
docker exec sebo refresh-images | grep -q 'queued' || fail "refresh-images"
docker exec sebo refresh-images --all | grep -q 'queued' || fail "refresh-images --all"
docker exec sebo refresh-images --everything >/dev/null 2>&1 && fail "refresh-images accepts unknown option"
echo "ok: add-user, list-users, refresh-images"

# Login with username (case does not matter), password and TOTP
CODE="$(node .github/scripts/totp.mjs "$OTP_URL")"
LOGIN="$(json "$JAR" /api/auth/login "{\"username\":\"SMOKETEST\",\"password\":\"smoketest-password-123\",\"code\":\"$CODE\"}")"
echo "$LOGIN" | grep -q recovery_codes || fail "login failed: $LOGIN"
curl -fsS -b "$JAR" "$BASE/api/auth/status" | grep -q '"username":"smoketest"' || fail "status without username"
# Unknown user: same message as a wrong password
WRONG="$(json "$(mktemp)" /api/auth/login '{"username":"smoketest","password":"wrong-wrong-wrong","code":"000000"}')"
UNKNOWN="$(json "$(mktemp)" /api/auth/login '{"username":"nobody","password":"wrong-wrong-wrong","code":"000000"}')"
[ "$WRONG" = "$UNKNOWN" ] || fail "different response for unknown user: $WRONG / $UNKNOWN"
echo "ok: login with username and 2FA"

json "$JAR" /api/bookmarks '{"url":"http://192.168.1.1/","title":"Router"}' | grep -q '"Router"' \
  || fail "bookmark not created"
curl -fsS -b "$JAR" "$BASE/api/library" | grep -q '192.168.1.1' || fail "library empty"
curl -fsS -b "$JAR" "$BASE/api/export" | grep -q 'NETSCAPE-Bookmark-file-1' || fail "export missing"
GROUP="$(json "$JAR" /api/groups '{"name":"Smoke group"}')"
echo "$GROUP" | grep -q '"members":\["smoketest"\]' || fail "group not created: $GROUP"
echo "ok: API and groups"

# Rejected without Origin (CSRF)
STATUS="$(curl -s -o /dev/null -w '%{http_code}' -b "$JAR" -H 'Content-Type: application/json' \
  -d '{"url":"https://example.com/"}' "$BASE/api/bookmarks")"
[ "$STATUS" = "403" ] || fail "CSRF protection does not work ($STATUS)"
echo "ok: CSRF"

# Daily backup
sleep 1
sudo ls "$DATA/backups" | grep -Eq '^sebo-[0-9]{8}\.db$' || fail "no backup"
echo "ok: backup"

# Reset 2FA via docker exec: signs out, new QR code
RESET="$(docker exec sebo reset-2fa smoketest)"
OTP_URL2="$(echo "$RESET" | grep -o 'otpauth://[^ ]*' | head -1)"
[ -n "$OTP_URL2" ] && [ "$OTP_URL2" != "$OTP_URL" ] || fail "reset-2fa without new QR code"
curl -fsS -b "$JAR" "$BASE/api/auth/status" | grep -q '"authenticated":false' || fail "session still valid after reset-2fa"
echo "ok: reset-2fa"

# Reset the password, then log in with the new password and new secret
echo "new-smoke-password-456" | docker exec -i sebo reset-password smoketest >/dev/null || fail "reset-password"
OLD="$(json "$(mktemp)" /api/auth/login "{\"username\":\"smoketest\",\"password\":\"smoketest-password-123\",\"code\":\"$(node .github/scripts/totp.mjs "$OTP_URL2")\"}")"
echo "$OLD" | grep -q '"error"' || fail "old password still valid: $OLD"
sleep 2
LOGIN="$(json "$JAR" /api/auth/login "{\"username\":\"smoketest\",\"password\":\"new-smoke-password-456\",\"code\":\"$(node .github/scripts/totp.mjs "$OTP_URL2")\"}")"
echo "$LOGIN" | grep -q recovery_codes || fail "login after reset-password: $LOGIN"
echo "ok: reset-password"

# Delete the user (no confirmation without a terminal)
docker exec sebo delete-user smoketest >/dev/null || fail "delete-user"
docker exec sebo list-users | grep -q 'No users yet' || fail "user still there after delete-user"
curl -fsS -b "$JAR" "$BASE/api/auth/status" | grep -q '"authenticated":false' || fail "session still valid after delete-user"
echo "ok: delete-user"

docker rm -f sebo >/dev/null

# Background fetch on Linux: 40 unreachable addresses must quickly end as
# failed (the connection is refused immediately).
DATA2="$(mktemp -d)"
chmod 755 "$DATA2"
docker run -d --name sebo2 -p 127.0.0.1:8081:8080 -e ALLOW_PRIVATE_URLS=true \
  -v "$DATA2:/data" "$IMAGE" >/dev/null
BASE2="http://127.0.0.1:8081"
wait_healthy "$BASE2" || { docker logs sebo2; fail "fetch test does not start"; }
OTP2="$(echo "smoketest-password-123" | docker exec -i sebo2 add-user fetcher | grep -o 'otpauth://[^ ]*' | head -1)"
JAR2="$(mktemp)"
curl -fsS -c "$JAR2" -H "Origin: $BASE2" -H 'Content-Type: application/json' \
  -d "{\"username\":\"fetcher\",\"password\":\"smoketest-password-123\",\"code\":\"$(node .github/scripts/totp.mjs "$OTP2")\"}" \
  "$BASE2/api/auth/login" >/dev/null || { docker logs sebo2; fail "login for fetch test"; }
FILE="$(mktemp)"
{
  echo "<DL>"
  for i in $(seq 1 40); do echo "<DT><A HREF=\"http://127.0.0.1:1/page$i\">Page $i</A>"; done
  echo "</DL>"
} > "$FILE"
curl -fsS -b "$JAR2" -H "Origin: $BASE2" -H 'Content-Type: text/html' --data-binary "@$FILE"   "$BASE2/api/import" | grep -q '"bookmarks":40' || fail "import for fetch test"
START=$(date +%s)
while curl -fsS -b "$JAR2" "$BASE2/api/library" | grep -q '"pending"'; do
  [ $(( $(date +%s) - START )) -lt 60 ] || fail "fetching 40 unreachable addresses takes over 60 s"
  sleep 1
done
echo "ok: 40 unreachable addresses processed in $(( $(date +%s) - START )) s"
docker rm -f sebo2 >/dev/null
echo "Smoke test passed"
