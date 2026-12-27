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
# and tls_key must be private.der in TLS_DIR. intermediate.der holds every certificate
# after the leaf, in order, so the CA may change the chain length between renewals.
#
# With no files in TLS_DIR this is the first installation: a refusal removes the new files,
# and the service is not started, because the controller may not be set up yet.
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
# The controller serves at most eight certificates.
if [ "$count" -lt 2 ] || [ "$count" -gt 8 ]; then
  echo "expected a leaf and one to seven intermediates, found $count certificates" >&2
  exit 1
fi
openssl x509 -in "$work/cert1.pem" -outform DER -out "$work/leaf.der"
: > "$work/intermediate.der"
i=2
while [ "$i" -le "$count" ]; do
  openssl x509 -in "$work/cert$i.pem" -outform DER >> "$work/intermediate.der"
  i=$((i + 1))
done
openssl pkcs8 -topk8 -nocrypt -in "$RENEWED_LINEAGE/privkey.pem" -outform DER \
  -out "$work/private.der"

present=0
for f in leaf.der intermediate.der private.der; do
  if [ -e "$TLS_DIR/$f" ]; then present=$((present + 1)); fi
done
if [ "$present" -ne 0 ] && [ "$present" -ne 3 ]; then
  echo "$TLS_DIR holds only some of the three files; inspect it before renewing" >&2
  exit 1
fi

# Keep the current files, then replace each one by an atomic rename.
for f in leaf.der intermediate.der private.der; do
  if [ "$present" -eq 3 ]; then cp -p "$TLS_DIR/$f" "$work/$f.previous"; fi
  install -o "$SERVICE_USER" -g "$SERVICE_USER" -m 0600 "$work/$f" "$TLS_DIR/.$f.next"
  mv -f "$TLS_DIR/.$f.next" "$TLS_DIR/$f"
done

if ! runuser -u "$SERVICE_USER" -- "$BIN" check-tls "$CONFIG"; then
  for f in leaf.der intermediate.der private.der; do
    if [ "$present" -eq 0 ]; then
      rm -f "$TLS_DIR/$f"
      continue
    fi
    install -o "$SERVICE_USER" -g "$SERVICE_USER" -m 0600 "$work/$f.previous" "$TLS_DIR/.$f.next"
    mv -f "$TLS_DIR/.$f.next" "$TLS_DIR/$f"
  done
  echo "certificate refused by check-tls; previous state restored, service not restarted" >&2
  exit 1
fi

if [ "$present" -eq 0 ]; then
  echo "first certificate installed; start the service after setup" >&2
  exit 0
fi
# The controller reads its certificate only at startup.
systemctl restart rolvya
