#!/bin/sh
# Rauchtest für das fertige Image: startet den Container mit denselben
# Härtungsoptionen wie das Unraid-Template und prüft Rechte, die Befehle im
# Container, Login und API.
set -eu

IMAGE="${1:-sebo:test}"
DATA="$(mktemp -d)"
# Wie ein neuer appdata-Ordner auf Unraid (mktemp legt 700 an)
chmod 755 "$DATA"
BASE="http://127.0.0.1:8080"
JAR="$(mktemp)"

fail() {
  echo "FEHLER: $*"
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

# JSON-Anfrage mit Cookie-Datei: json <cookies> <pfad> <daten>
json() {
  curl -sS -b "$1" -c "$1" -H "Origin: $BASE" -H 'Content-Type: application/json' -d "$3" "$BASE$2"
}

wait_healthy "$BASE" || fail "healthz antwortet nicht"
echo "ok: läuft"

# Prozess läuft als 99:100, Daten gehören 99:100
docker top sebo -o pid,uid,gid,comm | grep -Eq ' 99 +100 +sebo$' || { docker top sebo -o pid,uid,gid,comm; fail "läuft nicht als 99:100"; }
[ "$(sudo stat -c '%u:%g' "$DATA/app.db")" = "99:100" ] || fail "Datenbank gehört nicht 99:100"
# Datenbank enthält die 2FA-Geheimnisse: nur für den App-Benutzer
[ "$(sudo stat -c '%a' "$DATA")" = "700" ] || fail "Datenordner nicht 700: $(sudo stat -c %a "$DATA")"
[ "$(sudo stat -c '%a' "$DATA/app.db")" = "600" ] || fail "Datenbank nicht 600: $(sudo stat -c %a "$DATA/app.db")"
echo "ok: Benutzer und Rechte"

# Oberfläche und Sicherheits-Header
curl -fsS "$BASE/" | grep -q '<div id="app">' || fail "index.html fehlt"
curl -fsSI "$BASE/" | grep -qi "content-security-policy: default-src 'self'" || fail "CSP fehlt"
echo "ok: Oberfläche"

# Registrierung ist standardmässig geschlossen
curl -fsS "$BASE/api/auth/status" | grep -q '"registration":false' || fail "Registrierung offen"
STATUS="$(curl -s -o /dev/null -w '%{http_code}' -H "Origin: $BASE" -H 'Content-Type: application/json' \
  -d '{"username":"fremd","password":"rauchtest-passwort-123"}' "$BASE/api/auth/register")"
[ "$STATUS" = "403" ] || fail "Registrierung trotz REGISTRATION=false möglich ($STATUS)"
echo "ok: Registrierung geschlossen"

# Benutzer über die Konsole anlegen (Passwort über stdin), QR-Code nur in der Ausgabe
ADD="$(echo "rauchtest-passwort-123" | docker exec -i sebo add-user RauchTest)" || fail "add-user: $ADD"
OTP_URL="$(echo "$ADD" | grep -o 'otpauth://[^ ]*' | head -1)"
[ -n "$OTP_URL" ] || fail "add-user ohne QR-Code"
docker logs sebo 2>&1 | grep -q 'otpauth://' && fail "QR-Code im Log"
docker exec sebo list-users | grep -q '^rauchtest' || fail "list-users kennt rauchtest nicht"
echo "kurz" | docker exec -i sebo add-user zweiter >/dev/null 2>&1 && fail "kurzes Passwort akzeptiert"
[ "$(sudo stat -c '%u:%g' "$DATA/app.db")" = "99:100" ] || fail "Datenbank gehört nach add-user nicht mehr 99:100"
echo "ok: add-user, list-users"

# Login mit Benutzername (Grossschreibung egal), Passwort und TOTP
CODE="$(node .github/scripts/totp.mjs "$OTP_URL")"
LOGIN="$(json "$JAR" /api/auth/login "{\"username\":\"RAUCHTEST\",\"password\":\"rauchtest-passwort-123\",\"code\":\"$CODE\"}")"
echo "$LOGIN" | grep -q recovery_codes || fail "Login fehlgeschlagen: $LOGIN"
curl -fsS -b "$JAR" "$BASE/api/auth/status" | grep -q '"username":"rauchtest"' || fail "Status ohne Benutzername"
# Unbekannter Benutzer: gleiche Meldung wie falsches Passwort
WRONG="$(json "$(mktemp)" /api/auth/login '{"username":"rauchtest","password":"falsch-falsch-falsch","code":"000000"}')"
UNKNOWN="$(json "$(mktemp)" /api/auth/login '{"username":"niemand","password":"falsch-falsch-falsch","code":"000000"}')"
[ "$WRONG" = "$UNKNOWN" ] || fail "unterschiedliche Antwort für unbekannten Benutzer: $WRONG / $UNKNOWN"
echo "ok: Login mit Benutzername und 2FA"

json "$JAR" /api/bookmarks '{"url":"http://192.168.1.1/","title":"Router"}' | grep -q '"Router"' \
  || fail "Bookmark nicht angelegt"
curl -fsS -b "$JAR" "$BASE/api/library" | grep -q '192.168.1.1' || fail "Bibliothek leer"
curl -fsS -b "$JAR" "$BASE/api/export" | grep -q 'NETSCAPE-Bookmark-file-1' || fail "Export fehlt"
GROUP="$(json "$JAR" /api/groups '{"name":"Rauchgruppe"}')"
echo "$GROUP" | grep -q '"members":\["rauchtest"\]' || fail "Gruppe nicht angelegt: $GROUP"
echo "ok: API und Gruppen"

# Ohne Origin abgelehnt (CSRF)
STATUS="$(curl -s -o /dev/null -w '%{http_code}' -b "$JAR" -H 'Content-Type: application/json' \
  -d '{"url":"https://example.com/"}' "$BASE/api/bookmarks")"
[ "$STATUS" = "403" ] || fail "CSRF-Schutz greift nicht ($STATUS)"
echo "ok: CSRF"

# Tägliche Sicherung
sleep 1
sudo ls "$DATA/backups" | grep -Eq '^sebo-[0-9]{8}\.db$' || fail "keine Sicherung"
echo "ok: Sicherung"

# 2FA zurücksetzen über docker exec: meldet ab, neuer QR-Code
RESET="$(docker exec sebo reset-2fa rauchtest)"
OTP_URL2="$(echo "$RESET" | grep -o 'otpauth://[^ ]*' | head -1)"
[ -n "$OTP_URL2" ] && [ "$OTP_URL2" != "$OTP_URL" ] || fail "reset-2fa ohne neuen QR-Code"
curl -fsS -b "$JAR" "$BASE/api/auth/status" | grep -q '"authenticated":false' || fail "Sitzung nach reset-2fa noch gültig"
echo "ok: reset-2fa"

# Passwort zurücksetzen, danach Login mit neuem Passwort und neuem Geheimnis
echo "neues-rauch-passwort-456" | docker exec -i sebo reset-password rauchtest >/dev/null || fail "reset-password"
OLD="$(json "$(mktemp)" /api/auth/login "{\"username\":\"rauchtest\",\"password\":\"rauchtest-passwort-123\",\"code\":\"$(node .github/scripts/totp.mjs "$OTP_URL2")\"}")"
echo "$OLD" | grep -q '"error"' || fail "altes Passwort gilt noch: $OLD"
sleep 2
LOGIN="$(json "$JAR" /api/auth/login "{\"username\":\"rauchtest\",\"password\":\"neues-rauch-passwort-456\",\"code\":\"$(node .github/scripts/totp.mjs "$OTP_URL2")\"}")"
echo "$LOGIN" | grep -q recovery_codes || fail "Login nach reset-password: $LOGIN"
echo "ok: reset-password"

# Benutzer löschen (ohne Terminal keine Rückfrage)
docker exec sebo delete-user rauchtest >/dev/null || fail "delete-user"
docker exec sebo list-users | grep -q 'Noch keine Benutzer' || fail "Benutzer nach delete-user noch da"
curl -fsS -b "$JAR" "$BASE/api/auth/status" | grep -q '"authenticated":false' || fail "Sitzung nach delete-user noch gültig"
echo "ok: delete-user"

docker rm -f sebo >/dev/null

# Hintergrund-Abruf unter Linux: 40 nicht erreichbare Adressen müssen zügig
# als fehlgeschlagen enden (Verbindung wird sofort abgewiesen).
DATA2="$(mktemp -d)"
chmod 755 "$DATA2"
docker run -d --name sebo2 -p 127.0.0.1:8081:8080 -e ALLOW_PRIVATE_URLS=true \
  -v "$DATA2:/data" "$IMAGE" >/dev/null
BASE2="http://127.0.0.1:8081"
wait_healthy "$BASE2" || { docker logs sebo2; fail "Abruftest startet nicht"; }
OTP2="$(echo "rauchtest-passwort-123" | docker exec -i sebo2 add-user abruf | grep -o 'otpauth://[^ ]*' | head -1)"
JAR2="$(mktemp)"
curl -fsS -c "$JAR2" -H "Origin: $BASE2" -H 'Content-Type: application/json' \
  -d "{\"username\":\"abruf\",\"password\":\"rauchtest-passwort-123\",\"code\":\"$(node .github/scripts/totp.mjs "$OTP2")\"}" \
  "$BASE2/api/auth/login" >/dev/null || { docker logs sebo2; fail "Login für Abruftest"; }
FILE="$(mktemp)"
{
  echo "<DL>"
  for i in $(seq 1 40); do echo "<DT><A HREF=\"http://127.0.0.1:1/seite$i\">Seite $i</A>"; done
  echo "</DL>"
} > "$FILE"
curl -fsS -b "$JAR2" -H "Origin: $BASE2" -H 'Content-Type: text/html' --data-binary "@$FILE"   "$BASE2/api/import" | grep -q '"bookmarks":40' || fail "Import für Abruftest"
START=$(date +%s)
while curl -fsS -b "$JAR2" "$BASE2/api/library" | grep -q '"pending"'; do
  [ $(( $(date +%s) - START )) -lt 60 ] || fail "Abruf von 40 nicht erreichbaren Adressen dauert über 60 s"
  sleep 1
done
echo "ok: 40 nicht erreichbare Adressen in $(( $(date +%s) - START )) s abgearbeitet"
docker rm -f sebo2 >/dev/null
echo "Rauchtest bestanden"
