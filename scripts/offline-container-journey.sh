#!/usr/bin/env bash
# RC-04: run the installed offline journey in a container without any network.
# Builds on this host, then runs the same test binary non-root, read-only, without
# capabilities and with loopback only. No service, credential or paid resource.
set -euo pipefail
umask 077
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
image='ubuntu:24.04@sha256:562111b88caa79c71391c0c4d3c2114a7d5c35915c20561fd893cb1e07929e6b'
[[ "$(id -u)" != 0 ]] || { echo 'run as a non-root user' >&2; exit 2; }
target="${CARGO_TARGET_DIR:-$PWD/target}"
[[ "$target" == /* ]] || { echo 'absolute build target required' >&2; exit 2; }
test="$(cargo test --locked --workspace --all-features --test offline_journey \
  --no-run --message-format=json | python3 -c '
import json, sys
for line in sys.stdin:
    m = json.loads(line)
    if m.get("executable") and m["target"]["name"] == "offline_journey":
        print(m["executable"])')"
[[ -x "$test" ]] || { echo 'journey test binary missing' >&2; exit 1; }
work="$(mktemp -d)"
trap 'rm -rf -- "$work"' EXIT
openssl genpkey -algorithm RSA -pkeyopt rsa_keygen_bits:2048 -out "$work/app.pem" 2>/dev/null
# The image is fetched before the run; the run itself has no network.
docker image inspect "$image" >/dev/null 2>&1 || docker pull --quiet "$image" >/dev/null
docker run --rm --network none --read-only --cap-drop ALL --security-opt no-new-privileges \
  --user "$(id -u):$(id -g)" --memory 2g --pids-limit 256 --tmpfs /tmp:mode=1777,size=512m \
  --volume "$target:$target:ro" --volume "$work:/journey:ro" \
  --env ROLVYA_REQUIRE_NO_NETWORK=1 --env ROLVYA_OFFLINE_APP_KEY=/journey/app.pem \
  "$image" "$test" --nocapture
