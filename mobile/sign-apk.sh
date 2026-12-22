#!/bin/sh
# Signs an APK built by build-apk.sh and checks the result.
#
#   KEYSTORE=/path/key.p12 KEYSTORE_PASSWORD=… sh sign-apk.sh IN.apk OUT.apk
set -eu
: "${1:?}" "${2:?usage: sign-apk.sh IN.apk OUT.apk}" "${KEYSTORE:?}" "${KEYSTORE_PASSWORD:?}"
signer=$ANDROID_HOME/build-tools/36.0.0/apksigner
"$signer" sign --ks "$KEYSTORE" --ks-pass env:KEYSTORE_PASSWORD --min-sdk-version 28 \
	--v4-signing-enabled false --out "$2" "$1"
"$signer" verify --min-sdk-version 28 --print-certs "$2" | sed -n 's/^.*certificate SHA-256 digest/certificate SHA-256/p' >&2
