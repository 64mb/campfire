#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
docker run --rm --platform linux/amd64 -i -v "$PWD/dist:/packages:ro" ubuntu:24.04 bash -s <<'SMOKE'
set -euo pipefail
apt-get update -qq
DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends /packages/*.deb xvfb xauth xdotool fonts-dejavu-core
xvfb-run -a bash -c '
  set -e
  campfire-desktop &
  pid=$!
  trap '\''kill "$pid" 2>/dev/null || true'\'' EXIT
  timeout 10s xdotool search --sync --onlyvisible --name "^Campfire$"
'
SMOKE
