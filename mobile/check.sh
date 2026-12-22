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
fi
if [ "$stage" != lint ]; then
	cargo clippy --all-targets --locked -- -D warnings
	cargo test --locked -q
fi
echo "mobile gate ($stage): OK"
