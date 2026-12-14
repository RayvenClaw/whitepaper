#!/usr/bin/env bash
# End-to-end smoke test against a running server: ./scripts/smoke.sh http://localhost:8000 admin password
set -euo pipefail
B=${1:-http://localhost:8000}; U=${2:-admin}; P=${3:-admin}
J='content-type: application/json'
T=$(curl -fsS -X POST "$B/api/token/" -H "$J" -d "{\"username\":\"$U\",\"password\":\"$P\"}" | python3 -c 'import sys,json;print(json.load(sys.stdin)["token"])')
H="Authorization: Token $T"
ok() { echo "ok   $1"; }; fail() { echo "FAIL $1"; exit 1; }
for p in documents tags correspondents document_types storage_paths custom_fields saved_views tasks users groups ui_settings statistics share_links trash workflows mail_accounts mail_rules config profile status remote_version; do
  [ "$(curl -s -o /dev/null -w '%{http_code}' "$B/api/$p/" -H "$H")" = 200 ] || fail "GET /api/$p/"; done; ok "core routes"
[ "$(curl -s -o /dev/null -w '%{http_code}' "$B/api/tags/")" = 401 ] || fail "unauthenticated must be 401"; ok "auth required"
[ "$(curl -s -o /dev/null -w '%{http_code}' "$B/api/status/" -H "$H" -H 'Accept: application/json; version=99')" = 406 ] || fail "406 on bad version"; ok "version negotiation"
curl -fsS -X POST "$B/api/tags/" -H "$H" -H "$J" -d '{"name":"smoke-'$$'"}' >/dev/null; ok "create tag"
