#!/bin/sh
# Runs inside the `smoke` service of compose.test.yaml against a healthy server.
set -eu
base=http://whitepaper:8000
fail() { echo "FAIL: $*" >&2; exit 1; }

# status <wget args...>: print the HTTP status code of a request.
status() { wget -S -q -O /dev/null "$@" 2>&1 | awk '/^  HTTP\//{code=$2} END{print code}'; }

[ "$(status "$base/api/tags/")" = 401 ] || fail "unauthenticated /api/tags/ is not 401"
echo "ok   GET /api/tags/ without credentials -> 401"

token=$(wget -q -O- --header "Content-Type: application/json" \
  --post-data '{"username":"admin","password":"smoke-test-password"}' "$base/api/token/" \
  | sed -n 's/.*"token":"\([^"]*\)".*/\1/p')
[ -n "$token" ] || fail "token login with the bootstrap admin failed"
echo "ok   POST /api/token/ with the bootstrap password"

for p in documents tags correspondents document_types statistics status; do
  [ "$(status --header "Authorization: Token $token" "$base/api/$p/")" = 200 ] || fail "GET /api/$p/"
done
echo "ok   authenticated API routes -> 200"

[ "$(status --header "Authorization: Token $token" --header "Accept: application/json; version=99" "$base/api/status/")" = 406 ] \
  || fail "an unknown API version is not 406"
echo "ok   unknown API version -> 406"

page=$(wget -q -O- "$base/")
echo "$page" | grep -q '<div id="app"' || fail "GUI index not served"
entry=$(echo "$page" | grep -o 'assets/index-[A-Za-z0-9_-]*\.js' | head -n 1)
[ -n "$entry" ] || fail "no entry chunk in the page"
[ "$(status "$base/$entry")" = 200 ] || fail "$entry not served"
echo "ok   GET / serves the GUI and its entry chunk"

wget -q -O- "$base/licence.txt" | grep -q 'GNU GENERAL PUBLIC LICENSE' || fail "the licence is missing"
notices=$(wget -q -O- "$base/notices.txt")
for work in preact axum PDFium libwebp-sys "The Rust standard library"; do
  echo "$notices" | grep -q "$work" || fail "no notice of $work"
done
echo "ok   the licence and the notices of the works of others are there"

# "Position Amount / Electricity 118.80", words that are put on the page one by one: without pdfium they would be read as
# one. The file is in here because CI has only this script to give to the container.
base64 -d >/tmp/smoke.pdf <<'PDF'
JVBERi0xLjQKMSAwIG9iago8PCAvVHlwZSAvQ2F0YWxvZyAvUGFnZXMgMiAwIFIgPj4KZW5kb2JqCjIgMCBvYmoKPDwgL1R5cGUgL1BhZ2VzIC9LaWRzIF
szIDAgUl0gL0NvdW50IDEgPj4KZW5kb2JqCjMgMCBvYmoKPDwgL1R5cGUgL1BhZ2UgL1BhcmVudCAyIDAgUiAvTWVkaWFCb3ggWzAgMCA1OTUgODQyXSAv
Q29udGVudHMgNCAwIFIgL1Jlc291cmNlcyA8PCAvRm9udCA8PCAvRjEgNSAwIFIgPj4gPj4gPj4KZW5kb2JqCjQgMCBvYmoKPDwgL0xlbmd0aCAxNDQgPj
4Kc3RyZWFtCkJUIC9GMSAxMiBUZiAxIDAgMCAxIDUwIDcwMCBUbSAoUG9zaXRpb24pIFRqIDEgMCAwIDEgMjAwIDcwMCBUbSAoQW1vdW50KSBUaiAxIDAg
MCAxIDUwIDY4MCBUbSAoRWxlY3RyaWNpdHkpIFRqIDEgMCAwIDEgMjAwIDY4MCBUbSAoMTE4LjgwKSBUaiBFVAplbmRzdHJlYW0KZW5kb2JqCjUgMCBvYm
oKPDwgL1R5cGUgL0ZvbnQgL1N1YnR5cGUgL1R5cGUxIC9CYXNlRm9udCAvSGVsdmV0aWNhIC9FbmNvZGluZyAvV2luQW5zaUVuY29kaW5nID4+CmVuZG9i
agp4cmVmCjAgNgowMDAwMDAwMDAwIDY1NTM1IGYgCjAwMDAwMDAwMDkgMDAwMDAgbiAKMDAwMDAwMDA1OCAwMDAwMCBuIAowMDAwMDAwMTE1IDAwMDAwIG
4gCjAwMDAwMDAyNDEgMDAwMDAgbiAKMDAwMDAwMDQzNiAwMDAwMCBuIAp0cmFpbGVyCjw8IC9TaXplIDYgL1Jvb3QgMSAwIFIgPj4Kc3RhcnR4cmVmCjUz
MwolJUVPRgo=
PDF
b=smoke-test-boundary
{ printf -- '--%s\r\nContent-Disposition: form-data; name="document"; filename="bill.pdf"\r\nContent-Type: application/pdf\r\n\r\n' $b
  cat /tmp/smoke.pdf; printf '\r\n--%s--\r\n' $b; } >/tmp/body
wget -q -O- --header "Authorization: Token $token" --header "Content-Type: multipart/form-data; boundary=$b" \
  --post-file /tmp/body "$base/api/documents/post_document/" >/dev/null || fail "upload"
n=0
until [ "$(status --header "Authorization: Token $token" "$base/api/documents/1/")" = 200 ]; do
  n=$((n + 1)); [ $n -lt 30 ] || fail "the document was not taken in"; sleep 1
done
wget -q -O- --header "Authorization: Token $token" "$base/api/documents/1/" | grep -q 'Position Amount\\nElectricity 118.80' \
  || fail "the text of a PDF is not read by where its words are"
[ "$(status --header "Authorization: Token $token" "$base/api/documents/1/page/1/")" = 200 ] || fail "a page is not drawn"
echo "ok   a PDF is taken in, read and drawn"

phones=$(wget -q -O- --header "Authorization: Token $token" "$base/api/profile/phones/")
echo "$phones" | grep -q '"address":"https://phone.example.org"' || fail "the phone port is not set up: $phones"
answer=$(printf 'GET /healthz HTTP/1.0\r\n\r\n' | nc -w 3 whitepaper 8443 | tr -d '\0' || true)
case $answer in *HTTP/*) fail "the phone port answers plain HTTP" ;; esac
nc -z -w 3 whitepaper 8443 || fail "nothing listens on the phone port"
echo "ok   the phone port listens and answers no stranger"

# without a phone's key the general port says what is missing, and with it switches the protocol
[ "$(status "$base/api/mtls/")" = 426 ] || fail "/api/mtls/ is not 426 for browsers"
# (the pause keeps this side open: the server drops a connection whose other side is closed already)
answer=$({ printf 'GET /api/mtls/ HTTP/1.1\r\nHost: x\r\nConnection: Upgrade\r\nUpgrade: whitepaper-mtls\r\n\r\n'; sleep 1; } \
  | nc -w 3 whitepaper 8000 | head -n 1 | tr -d '\0\r' || true)
[ "$answer" = "HTTP/1.1 101 Switching Protocols" ] || fail "no mutual TLS on the general port: $answer"
echo "ok   the general port offers mutual TLS"

echo "smoke: all checks passed"
