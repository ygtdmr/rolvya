#!/usr/bin/env bash
# PROD-01 rehearsal of certificate issuance and renewal, entirely on this machine.
#
# Runs the real certbot and the shipped deploy hook in a throwaway container against
# Pebble, Let's Encrypt's local ACME test server. It contacts no public CA, needs no
# domain and publishes nothing. Building the image downloads certbot and Pebble.
#
# Pebble's root is private and the controller refuses private roots, so a stand-in for
# `check-tls` verifies chain, host name and key with openssl. The controller's own chain
# loading and public verification are covered by the Rust tests. This is not evidence
# about an installed controller.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
image=rolvya-tls-rehearsal
docker build -q -t "$image" - <<'DOCKERFILE' >/dev/null
FROM ghcr.io/letsencrypt/pebble:latest AS pebble
FROM debian:bookworm-slim
RUN apt-get update -qq && apt-get install -y -qq certbot openssl curl >/dev/null
COPY --from=pebble / /pebble
DOCKERFILE
docker run --rm -i --add-host control.example.org:127.0.0.1 \
  -v "$PWD/deploy/controller/renew-tls.sh:/hook.sh:ro" "$image" bash -s <<'REHEARSAL'
set -euo pipefail
name=control.example.org
tls=/etc/rolvya/tls
fail() { echo "FAILED: $1" >&2; exit 1; }
useradd --system rolvya
install -d -o rolvya -g rolvya -m 0700 /etc/rolvya "$tls"
install -d /opt/rolvya/bin
mkdir -p /etc/letsencrypt/renewal-hooks/deploy
install -m 0755 /hook.sh /etc/letsencrypt/renewal-hooks/deploy/rolvya.sh

# Local ACME server with its own throwaway listener certificate.
openssl req -x509 -newkey rsa:2048 -nodes -days 2 -subj /CN=localhost \
  -addext subjectAltName=DNS:localhost -keyout /tmp/acme.key -out /tmp/acme.pem 2>/dev/null
cat > /tmp/pebble.json <<'JSON'
{"pebble":{"listenAddress":"127.0.0.1:14000","managementListenAddress":"127.0.0.1:15000",
"certificate":"/tmp/acme.pem","privateKey":"/tmp/acme.key","httpPort":80,"tlsPort":443,
"ocspResponderURL":"","externalAccountBindingRequired":false}}
JSON
start_acme() { # $1: number of intermediates
  if [ -n "${acme:-}" ]; then kill "$acme"; wait "$acme" 2>/dev/null || true; fi
  PEBBLE_VA_NOSLEEP=1 PEBBLE_WFE_NONCEREJECT=0 PEBBLE_CHAIN_LENGTH="$1" \
    /pebble/app -config /tmp/pebble.json > /tmp/pebble.log 2>&1 &
  acme=$!
  for _ in $(seq 50); do
    if curl -sk -o /tmp/root.pem https://127.0.0.1:15000/roots/0; then
      chmod 0644 /tmp/root.pem
      return
    fi
    sleep 0.1
  done
  cat /tmp/pebble.log >&2; fail "ACME server did not start"
}
certbot_run() {
  REQUESTS_CA_BUNDLE=/tmp/acme.pem certbot "$@" --server https://localhost:14000/dir \
    --non-interactive > /tmp/certbot.log 2>&1
}
issue() {
  rm -rf /etc/letsencrypt/{accounts,live,archive,renewal}
  certbot_run certonly --standalone -d "$name" --key-type ecdsa --agree-tos \
    --register-unsafely-without-email || { cat /tmp/certbot.log >&2; fail "issuance"; }
}

# Stand-ins: verification against Pebble's root, and a restart counter.
cat > /opt/rolvya/bin/rolvya-controller <<'CHECK'
#!/bin/bash
set -euo pipefail
[ "$1" = check-tls ] && [ "$(id -un)" = rolvya ]
cd /etc/rolvya/tls
work=$(mktemp -d); trap 'rm -rf "$work"' EXIT
openssl x509 -inform DER -in leaf.der -out "$work/leaf.pem"
: > "$work/rest.pem"
# Split the concatenated DER certificates by their SEQUENCE lengths.
size=$(stat -c %s intermediate.der); at=0; count=1
while [ "$at" -lt "$size" ]; do
  dd if=intermediate.der bs=1 skip="$at" status=none > "$work/tail.der"
  length=$(openssl asn1parse -inform DER -in "$work/tail.der" 2>/dev/null \
    | sed -n '1s/.*hl= *\([0-9]*\) l= *\([0-9]*\).*/\1 \2/p' | { read -r h l; echo $((h + l)); })
  head -c "$length" "$work/tail.der" | openssl x509 -inform DER >> "$work/rest.pem"
  at=$((at + length)); count=$((count + 1))
done
openssl verify -CAfile /tmp/root.pem -untrusted "$work/rest.pem" \
  -verify_hostname control.example.org "$work/leaf.pem" >/dev/null
cmp <(openssl pkey -inform DER -in private.der -pubout) \
  <(openssl x509 -in "$work/leaf.pem" -noout -pubkey)
echo "verified a chain of $count certificates"
CHECK
printf '#!/bin/sh\necho "$@" >> /tmp/restarts\n' > /usr/local/bin/systemctl
chmod 0755 /opt/rolvya/bin/rolvya-controller /usr/local/bin/systemctl
restarts() { if [ -e /tmp/restarts ]; then wc -l < /tmp/restarts; else echo 0; fi; }
state() { cat "$tls"/{leaf,intermediate,private}.der | sha256sum; }
hook() { RENEWED_LINEAGE="/etc/letsencrypt/live/$name" /etc/letsencrypt/renewal-hooks/deploy/rolvya.sh; }

start_acme 3
issue
[ "$(grep -c BEGIN "/etc/letsencrypt/live/$name/fullchain.pem")" = 4 ] || fail "expected four certificates"
[ -e "$tls/leaf.der" ] || hook
[ "$(restarts)" = 0 ] || fail "first installation restarted the service"
[ "$(stat -c '%U %a' "$tls/private.der")" = "rolvya 600" ] || fail "file ownership or mode"
echo "ok: first certificate installed, four-certificate chain"

before=$(state)
certbot_run renew --force-renewal --no-random-sleep-on-renew || { cat /tmp/certbot.log >&2; fail "renewal"; }
[ "$(state)" != "$before" ] || fail "renewal did not replace the files"
[ "$(restarts)" = 1 ] || fail "renewal must restart the service exactly once"
echo "ok: forced renewal through certbot, one restart"

before=$(state)
mv /tmp/root.pem /tmp/root.good
openssl req -x509 -newkey rsa:2048 -nodes -days 2 -subj /CN=other -keyout /dev/null \
  -out /tmp/root.pem 2>/dev/null
chmod 0644 /tmp/root.pem
certbot_run renew --force-renewal --no-random-sleep-on-renew || true
grep -q "previous state restored" /tmp/certbot.log || { cat /tmp/certbot.log >&2; fail "refusal not reported"; }
[ "$(state)" = "$before" ] || fail "refused renewal changed the files"
[ "$(restarts)" = 1 ] || fail "refused renewal restarted the service"
echo "ok: refused renewal restored the previous files, no restart"

start_acme 1
issue
# A new lineage: certbot 2 does not run directory hooks on first issuance.
[ "$(state)" != "$before" ] || hook
[ "$(grep -c BEGIN "/etc/letsencrypt/live/$name/fullchain.pem")" = 2 ] || fail "expected two certificates"
[ "$(state)" != "$before" ] || fail "shorter chain not installed"
[ "$(restarts)" = 2 ] || fail "shorter chain must restart the service once"
echo "ok: change to a two-certificate chain, one restart"
REHEARSAL
