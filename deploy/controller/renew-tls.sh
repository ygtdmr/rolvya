#!/bin/sh
# Certbot deploy hook for the Rolvya controller (PROD-01). Certbot runs it as root after
# a successful renewal, with RENEWED_LINEAGE set to the renewed certificate directory.
#
# It converts the renewed PEM files into the DER files the controller reads, installs
# them with service ownership and mode 0600, and verifies them with `check-tls` as the
# service user. The service restarts only if they verify. Otherwise the previous files
# are restored, the running service is left untouched, and the hook exits non-zero so
# that certbot reports the failure.
#
# Review the four settings below against the host and the deployment configuration.
# The configured certificate_chain must be exactly [leaf.der, intermediate.der] in TLS_DIR,
# and tls_key must be private.der in TLS_DIR.
set -eu

CONFIG=/etc/rolvya/deployment.json
TLS_DIR=/etc/rolvya/tls
SERVICE_USER=rolvya
BIN=/opt/rolvya/bin/rolvya-controller

: "${RENEWED_LINEAGE:?run this as a certbot deploy hook}"
umask 077
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# Split fullchain.pem into one PEM file per certificate, leaf first.
awk -v dir="$work" '
  /-----BEGIN CERTIFICATE-----/ { n++ }
  n > 0 { print > (dir "/cert" n ".pem") }
' "$RENEWED_LINEAGE/fullchain.pem"
count=$(find "$work" -name 'cert*.pem' | wc -l)
if [ "$count" -ne 2 ]; then
  echo "expected a leaf and one intermediate, found $count certificates" >&2
  exit 1
fi
openssl x509 -in "$work/cert1.pem" -outform DER -out "$work/leaf.der"
openssl x509 -in "$work/cert2.pem" -outform DER -out "$work/intermediate.der"
openssl pkcs8 -topk8 -nocrypt -in "$RENEWED_LINEAGE/privkey.pem" -outform DER \
  -out "$work/private.der"

# Keep the current files, then replace each one by an atomic rename.
for f in leaf.der intermediate.der private.der; do
  cp -p "$TLS_DIR/$f" "$work/$f.previous"
  install -o "$SERVICE_USER" -g "$SERVICE_USER" -m 0600 "$work/$f" "$TLS_DIR/.$f.next"
  mv -f "$TLS_DIR/.$f.next" "$TLS_DIR/$f"
done

if ! runuser -u "$SERVICE_USER" -- "$BIN" check-tls "$CONFIG"; then
  for f in leaf.der intermediate.der private.der; do
    install -o "$SERVICE_USER" -g "$SERVICE_USER" -m 0600 "$work/$f.previous" "$TLS_DIR/.$f.next"
    mv -f "$TLS_DIR/.$f.next" "$TLS_DIR/$f"
  done
  echo "renewed certificate refused by check-tls; previous files restored, service not restarted" >&2
  exit 1
fi

# The controller reads its certificate only at startup.
systemctl restart rolvya
