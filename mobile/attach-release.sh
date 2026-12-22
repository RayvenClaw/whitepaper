#!/bin/sh
# Attaches files to the Gitea release of a tag and creates the release if there is none.
# Files of the same name from an earlier run are replaced.
#
#   API=https://gitea.example/api/v1/repos/owner/name TAG=v1.2.3 TOKEN=… sh attach-release.sh FILE...
set -eu
: "${API:?}" "${TAG:?}" "${TOKEN:?}"
# the token goes in through stdin, where no process list shows it
api() { printf 'header = "Authorization: token %s"\n' "$TOKEN" | curl -sS --retry 3 -K - "$@"; }
id() { sed -n 's/^[^{]*{"id":\([0-9][0-9]*\).*/\1/p' | head -n 1; }

release=$(api "$API/releases/tags/$TAG" | id)
if [ -z "$release" ]; then
	answer=$(api -X POST -H 'Content-Type: application/json' -d "{\"tag_name\":\"$TAG\",\"name\":\"$TAG\"}" "$API/releases")
	release=$(printf '%s' "$answer" | id)
	# another job may have been faster
	[ -n "$release" ] || release=$(api "$API/releases/tags/$TAG" | id)
	[ -n "$release" ] || { echo "no release for $TAG: $answer" >&2; exit 1; }
fi
for f in "$@"; do
	name=$(basename "$f")
	old=$(api "$API/releases/$release/assets" | tr '{' '\n' | grep -F "\"name\":\"$name\"" | sed -n 's/^"id":\([0-9]*\).*/\1/p' | head -n 1)
	[ -z "$old" ] || api -f -X DELETE "$API/releases/$release/assets/$old"
	api -f -o /dev/null -X POST -F "attachment=@$f" "$API/releases/$release/assets?name=$name"
	echo "attached $name to $TAG"
done
