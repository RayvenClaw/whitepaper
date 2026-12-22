#!/bin/sh
# Makes the key all releases of the app are signed with, once. Android installs an update only if it is
# signed with the same key, so keep the two printed files somewhere safe: a lost key cannot be replaced.
#
#   sh mobile/new-signing-key.sh DIRECTORY      (needs docker)
set -eu
dir=${1:?usage: new-signing-key.sh DIRECTORY}
mkdir -p "$dir" && chmod 700 "$dir"
dir=$(cd "$dir" && pwd)
[ ! -e "$dir/whitepaper.p12" ] || { echo "$dir/whitepaper.p12 exists already" >&2; exit 1; }
umask 077
head -c 24 /dev/urandom | base64 | tr -d '\n/+=' >"$dir/password"
docker run --rm --user "$(id -u):$(id -g)" -v "$dir:/key" eclipse-temurin:21-jdk keytool -genkeypair \
	-keystore /key/whitepaper.p12 -storetype PKCS12 -storepass:file /key/password \
	-alias whitepaper -keyalg RSA -keysize 4096 -validity 36500 -dname "CN=whitepaper"
base64 <"$dir/whitepaper.p12" | tr -d '\n' >"$dir/whitepaper.p12.base64"
cat <<EOF

Set these two secrets of the repository (Settings, Actions, Secrets), then keep a copy of $dir:
  ANDROID_KEYSTORE_BASE64    the contents of $dir/whitepaper.p12.base64
  ANDROID_KEYSTORE_PASSWORD  the contents of $dir/password
EOF
