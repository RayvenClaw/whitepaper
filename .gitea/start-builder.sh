#!/bin/sh
# Usage: start-builder.sh <name>
# Creates the docker-container builder and waits until its buildkitd answers.
#
# buildx makes only a fixed, small number of attempts to reach a new buildkitd and then fails the
# build. The runner's disk is slow, and while the gates run beside this job the start can take
# longer. The container keeps starting after buildx gives up, so this asks buildkitd itself:
# `buildx inspect --bootstrap` may exit 0 although buildkitd does not answer.
set -eu
name=$1
container=buildx_buildkit_${name}0
timeout=300

docker buildx create --name "$name" --driver docker-container >/dev/null
deadline=$(( $(date +%s) + timeout ))
docker buildx inspect --bootstrap "$name" || true
until docker exec "$container" buildctl debug workers >/dev/null 2>&1; do
  if [ "$(date +%s)" -ge "$deadline" ]; then
    echo "::error::buildkitd did not answer within $timeout s"
    docker ps -a --filter "name=$container" || true
    docker logs --tail 50 "$container" || true
    exit 1
  fi
  echo "waiting for buildkitd"
  sleep 5
  # Creates or starts the container if the first attempt did not get that far.
  [ "$(docker inspect -f '{{.State.Running}}' "$container" 2>/dev/null)" = true ] \
    || docker buildx inspect --bootstrap "$name" >/dev/null 2>&1 || true
done
echo "buildkitd is ready"
