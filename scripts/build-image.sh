#!/usr/bin/env bash
# Builds the container image from a sealed distribution (scripts/package-controller.sh
# or an unpacked rolvya-candidate.tar.gz), whose manifest digest the caller supplies.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
if [[ $# != 3 || "$1" != /* || ! "$2" =~ ^[0-9a-f]{64}$ ]]; then
  echo 'usage: build-image.sh /absolute/distribution MANIFEST_SHA256 IMAGE_TAG' >&2
  exit 2
fi
distribution="$1"; manifest="$2"; tag="$3"
python3 -I - "$distribution" "$manifest" <<'PY'
import hashlib, json, os, sys
root, expected = sys.argv[1:]
def digest(path):
    if os.path.islink(path) or not os.path.isfile(path):
        sys.exit('not a regular file: ' + path)
    with open(path, 'rb') as file:
        return hashlib.sha256(file.read()).hexdigest()
if digest(os.path.join(root, 'MANIFEST.json')) != expected:
    sys.exit('the manifest does not have the expected digest')
with open(os.path.join(root, 'MANIFEST.json')) as file:
    listed = {entry['path']: entry['sha256'] for entry in json.load(file)['files']}
present = {os.path.relpath(os.path.join(base, name), root) for base, _, names in os.walk(root) for name in names}
if present != set(listed) | {'MANIFEST.json', 'MANIFEST.sha256'}:
    sys.exit('the distribution has missing or additional files')
for path, value in listed.items():
    if digest(os.path.join(root, path)) != value:
        sys.exit('changed file: ' + path)
PY
commit="$(python3 -I -c 'import json,sys; print(json.load(open(sys.argv[1]))["commit"])' "$distribution/MANIFEST.json")"
docker build --platform linux/amd64 --file deploy/container/Dockerfile --tag "$tag" \
  --label org.opencontainers.image.title=Rolvya \
  --label org.opencontainers.image.source=https://github.com/ygtdmr/rolvya \
  --label org.opencontainers.image.licenses=MIT \
  --label "org.opencontainers.image.revision=$commit" \
  --label "io.github.ygtdmr.rolvya.manifest-sha256=$manifest" \
  "$distribution"
