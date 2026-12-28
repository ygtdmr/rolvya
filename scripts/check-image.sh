#!/usr/bin/env bash
# Installs the container image from nothing on disposable volumes and serves the
# panel over TLS behind a stand-in for a trusted proxy. Removes everything it made.
# Needs Docker, curl, openssl and python3. The keys and names are throwaway.
set -euo pipefail
if [[ $# != 2 || ! "$2" =~ ^[0-9a-f]{64}$ ]]; then
  echo 'usage: check-image.sh IMAGE MANIFEST_SHA256' >&2
  exit 2
fi
image="$1"; manifest="$2"
run="rolvya-image-check-$$"
work="$(mktemp -d)"
volumes=(config data scratch keys backup-keys backups)
cleanup() {
  status=$?
  [[ $status == 0 ]] || docker logs "$run" 2>&1 | tail -20 >&2 || true
  docker rm --force "$run" >/dev/null 2>&1 || true
  for volume in "${volumes[@]}"; do docker volume rm "$run-$volume" >/dev/null 2>&1 || true; done
  docker network rm "$run" >/dev/null 2>&1 || true
  rm -rf -- "$work"
  exit "$status"
}
trap cleanup EXIT
step() { echo "check: $*"; }

restricted=(--read-only --cap-drop ALL --security-opt no-new-privileges --tmpfs '/tmp:mode=1777,size=16m' --memory 384m --ulimit core=0)
state=(-v "$run-data:/var/lib/rolvya" -v "$run-scratch:/var/lib/rolvya-scratch" -v "$run-backups:/srv/rolvya-backups")
custody=("$run-config:/etc/rolvya" "$run-keys:/var/lib/rolvya-keys" "$run-backup-keys:/var/lib/rolvya-backup-keys")
writable=(); readonly=()
for volume in "${custody[@]}"; do writable+=(-v "$volume"); readonly+=(-v "$volume:ro"); done
# One host command, without network, on the volumes of this installation.
controller() { docker run --rm --interactive --network none "${restricted[@]}" "${state[@]}" "${writable[@]}" "$image" "$@"; }

step 'the image runs unprivileged and holds exactly the sealed files'
[[ "$(docker image inspect --format '{{.Config.User}}' "$image")" == 1001:1001 ]]
[[ "$(docker image inspect --format '{{index .Config.Labels "io.github.ygtdmr.rolvya.manifest-sha256"}}' "$image")" == "$manifest" ]]
docker run --rm --network none --entrypoint tar "$image" -C /opt/rolvya -cf - . > "$work/image.tar"
python3 -I - "$work/image.tar" "$manifest" <<'PY'
import hashlib, json, sys, tarfile
with tarfile.open(sys.argv[1]) as archive:
    members = [m for m in archive if not m.isdir()]
    files = {m.name.removeprefix('./'): (m, archive.extractfile(m).read()) for m in members if m.isreg()}
assert len(files) == len(members), 'only regular files belong in the image'
assert hashlib.sha256(files['MANIFEST.json'][1]).hexdigest() == sys.argv[2], 'manifest'
listed = {e['path']: e['sha256'] for e in json.loads(files['MANIFEST.json'][1])['files'] if not e['path'].startswith('systemd/')}
assert set(files) == set(listed) | {'MANIFEST.json', 'MANIFEST.sha256'}, 'file list'
for path, (member, data) in files.items():
    assert member.uid == 0 and not member.mode & 0o222, 'writable or not owned by root: ' + path
    assert path not in listed or hashlib.sha256(data).hexdigest() == listed[path], 'changed: ' + path
PY

step 'a new installation is set up on empty volumes'
docker network create "$run" >/dev/null
gateway="$(docker network inspect --format '{{(index .IPAM.Config 0).Gateway}}' "$run")"
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -days 30 -subj /CN=panel.example.test \
  -addext subjectAltName=DNS:panel.example.test -addext basicConstraints=critical,CA:FALSE \
  -keyout "$work/private.pem" -out "$work/rolvya.pem" 2>/dev/null
mkdir "$work/etc" "$work/etc/tls"
openssl x509 -in "$work/rolvya.pem" -outform DER -out "$work/etc/tls/leaf.der"
openssl pkcs8 -topk8 -nocrypt -in "$work/private.pem" -outform DER -out "$work/etc/tls/private.der"
openssl genpkey -algorithm ED25519 -out "$work/issuer.pem"
openssl pkey -in "$work/issuer.pem" -pubout -outform DER | tail -c 32 > "$work/etc/enrollment.pub"
assets="$(controller asset-digest /opt/rolvya/web)"
docker run --rm --entrypoint cat "$image" /opt/rolvya/config/deployment.example.json > "$work/example.json"
python3 -I - "$work" "$assets" "$gateway" <<'PY'
import hashlib, json, sys
work, assets, gateway = sys.argv[1:]
value = json.load(open(work + '/example.json'))
value.update({
    'asset_sha256': assets.strip(),
    'identity_verifier_sha256': hashlib.sha256(open(work + '/etc/enrollment.pub', 'rb').read()).hexdigest(),
    'canonical_origin': 'https://panel.example.test',
    'certificate_chain': ['/etc/rolvya/tls/leaf.der'],
    'reverse_proxy': {'trusted_addresses': [gateway]},
})
json.dump(value, open(work + '/etc/deployment.json', 'w'))
PY
# The documented way to fill the configuration volume.
install_files() {
  tar -C "$1" -cf - . | docker run --rm --interactive --network none --user 0 --entrypoint sh -v "$run-config:/etc/rolvya" "$image" \
    -c 'tar -C /etc/rolvya -xf - && chown -R rolvya:rolvya /etc/rolvya && chmod -R u=rwX,go= /etc/rolvya'
}
install_files "$work/etc"
config=/etc/rolvya/deployment.json
controller generate-secret /var/lib/rolvya-backup-keys/backup.key
controller prepare-setup "$config" > "$work/setup.json"
python3 -I -c 'import json,sys; s=json.load(open(sys.argv[1])); print(json.dumps({"request": s["id"], "sha256": s["sha256"]}))' "$work/setup.json" \
  | controller initialize "$config" >/dev/null
if controller prepare-setup "$config" >/dev/null 2>&1; then echo 'a second setup was accepted' >&2; exit 1; fi
controller check-tls "$config" >/dev/null

step 'the first human is enrolled with a signed throwaway statement'
password='Image-check-only enrollment 9382!'
printf '{"spec":{"email":"image-check@example.invalid","methods":["password"],"email_login":false},"password":"%s"}' "$password" \
  | controller prepare-human "$config" > "$work/human.json"
mkdir "$work/proof"
python3 -I - "$work" <<'PY'
import hashlib, json, sys, time
work = sys.argv[1]
request, now = json.load(open(work + '/human.json')), int(time.time())
# Field order and spacing are part of the signed bytes.
statement = json.dumps({
    'version': 1, 'request_id': request['id'], 'installation': request['payload']['installation'],
    'recipient': 'image-check@example.invalid', 'request_sha256': request['sha256'],
    'identity_evidence_sha256': hashlib.sha256(b'image check; not a real identity').hexdigest(),
    'verified_at': now, 'expires_at': now + 120,
}, separators=(',', ':'))
open(work + '/statement.json', 'w').write(statement)
open(work + '/message', 'wb').write(b'rolvya/independent-first-human/v1\0' + statement.encode())
PY
openssl pkeyutl -sign -rawin -inkey "$work/issuer.pem" -in "$work/message" -out "$work/signature"
printf '{"statement":%s,"signature":"%s"}' "$(cat "$work/statement.json")" "$(base64 < "$work/signature" | tr -d '\n')" > "$work/proof/proof.json"
install_files "$work/proof"
printf %s "$password" | controller enroll-human "$config" /etc/rolvya/proof.json >/dev/null
controller backup "$config" daily >/dev/null

step 'the service answers only the trusted proxy, with configuration and keys read-only'
docker run --detach --name "$run" --network "$run" --publish 127.0.0.1::8443 "${restricted[@]}" "${state[@]}" "${readonly[@]}" "$image" >/dev/null
port="$(docker port "$run" 8443/tcp | sed 's/.*://')"
request() {
  curl --silent --output "$work/body" --write-out '%{http_code}' --max-time 5 --cacert "$work/rolvya.pem" \
    --connect-to "panel.example.test:443:127.0.0.1:$port" "$@" || true
}
proxied=(-H 'X-Forwarded-For: 203.0.113.9' -H 'X-Forwarded-Proto: https')
for _ in $(seq 1 30); do
  code="$(request "${proxied[@]}" https://panel.example.test/health/ready)"
  [[ "$code" == 200 ]] && break
  sleep 1
done
[[ "$code" == 200 ]] || { echo "not ready: $code" >&2; exit 1; }
[[ "$(request "${proxied[@]}" https://panel.example.test/)" == 200 ]] && grep -q '<title>' "$work/body"
code="$(request https://panel.example.test/health/ready)"
[[ "$code" != 200 ]] || { echo 'a request without the visitor address was accepted' >&2; exit 1; }

step 'state survives a new container, and SIGTERM ends the service cleanly'
docker stop --time 40 "$run" >/dev/null
[[ "$(docker inspect --format '{{.State.ExitCode}}' "$run")" == 0 ]]
controller readiness "$config" > "$work/readiness.json"
python3 -I - "$work/readiness.json" <<'PY'
import json, sys
value = json.load(open(sys.argv[1]))
print(json.dumps(value))
assert value['persistent_storage_qualified'] is True, 'volumes are not on a recognized filesystem'
PY
echo 'check: passed'
