#!/bin/sh
# The gate for the Android app. Runs in the image of docker/mobile.Dockerfile with mobile/ as the current directory.
#   sh check.sh lint    # fmt, licences, advisories: seconds
#   sh check.sh build   # clippy, tests (core, sync against a failing server, the screens)
set -eu
stage=${1:-all}
case $stage in
all | lint | build) ;;
*)
	echo "usage: check.sh [all|lint|build]" >&2
	exit 2
	;;
esac
if [ "$stage" != build ]; then
	cargo fmt --check
	cargo deny --log-level error check
	# a crate without a licence text shall show here, not when the APK is built
	python3 notices.py --package whitepaper-mobile --target aarch64-linux-android >/dev/null
fi
if [ "$stage" != lint ]; then
	cargo clippy --all-targets --locked -- -D warnings
	# a container's own small /dev/shm serves as the phone whose storage is full
	if [ "$(df -Pk /dev/shm 2>/dev/null | awk 'END { print $2 }')" = 65536 ]; then
		FULL_DISK=$(mktemp -d -p /dev/shm)
		export FULL_DISK
		trap 'rm -rf "$FULL_DISK"' EXIT
	else
		echo "no small disk here: the test with a full one is left out" >&2
	fi
	# all of them, also after one that failed: whoever reads the log of a release wants to know everything at once
	cargo test --locked -q --no-fail-fast
fi
echo "mobile gate ($stage): OK"
