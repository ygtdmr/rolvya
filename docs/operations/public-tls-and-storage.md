---
status: Host commands and renewal hook implemented and tested locally; no public certificate, domain or host has been qualified
issue: https://github.com/ygtdmr/rolvya/issues/54
---

# Public TLS and qualified controller storage (PROD-01)

PROD-01 ([#54](https://github.com/ygtdmr/rolvya/issues/54)) closes the release blocker *TLS/PKI* in [release-candidate validation](../development/release-candidate-validation.md#offline-candidate-gate). This runbook extends [controller installation](controller-installation.md). It does not choose a host or a domain. **The Owner provides both, and nothing here runs against a real host without the Owner's approval.**

## What exists

| Part | State |
| --- | --- |
| `serve` loads the DER chain and key once at startup and verifies host name, validity and the public WebPKI chain (`webpki-roots`). It refuses private roots. | Existing |
| `check-tls CONFIG` verifies the configured files exactly as `serve` does, without opening the database or a listener. It also checks that the private key matches the leaf. It prints `valid_until` (the earliest expiry in the chain), `remaining_seconds` and `renewal_due` (30 days or less). Any failure exits non-zero. | New |
| `qualify-storage CONFIG` probes the database, custody, scratch, backup destination and backup-key directories. It prints a JSON report and exits non-zero unless `qualified` is true. | New |
| [`deploy/controller/renew-tls.sh`](../../deploy/controller/renew-tls.sh): a certbot deploy hook that installs renewed files, verifies them with `check-tls` and restarts only on success. It accepts any chain of two to eight certificates | New |
| [`scripts/rehearse-tls-renewal.sh`](../../scripts/rehearse-tls-renewal.sh): a local rehearsal with the real certbot and hook against Pebble, Let's Encrypt's ACME test server. It needs Docker and contacts no public CA | New |
| A real domain, public certificate, host and storage report | **Not done; the Owner provides them** |

Renewal deliberately restarts the service. The controller does not reload certificates while running, as recorded on `ServerIdentity::from_der`. A restart takes a few seconds. Sessions, approvals and receipts are in SQLite and survive it.

## What the Owner provides

1. **A remote Linux host** for the controller: a modest VPS (512 MB of memory is enough, see [small hosts](controller-installation.md#small-hosts)) per [ADR 0004](../decisions/0004-control-plane-language.md) and [ADR 0005](../decisions/0005-authoritative-database.md), with persistent ext4, XFS or Btrfs block storage. Never a personal computer. The host and its storage cost money, so choosing them is the Owner's decision.
2. **A domain name** whose DNS `A`/`AAAA` record points to the host, for example `control.<owner-domain>`.
3. **Approval** to run the steps below on that host. These include requesting a certificate from Let's Encrypt: a public, rate-limited external service that records issued certificates in public Certificate Transparency logs.

## Certificate issuance and renewal

Any ACME client that produces PEM files works. These steps use certbot from the distribution's packages. It runs as root, outside the controller.

1. Open TCP 80 for the HTTP-01 challenge only while certbot runs, or use a DNS-01 plugin instead. Open the controller's listener port, `8443` in the [example configuration](../../deploy/controller/deployment.example.json). The canonical origin must name the same port, for example `https://control.<owner-domain>:8443`.
2. Issue a certificate:
   ```sh
   certbot certonly --standalone -d control.<owner-domain> --key-type ecdsa
   ```
3. Install the hook from the reviewed source commit. Review its four settings (`CONFIG`, `TLS_DIR`, `SERVICE_USER`, `BIN`) first:
   ```sh
   install -o root -g root -m 0755 deploy/controller/renew-tls.sh /etc/letsencrypt/renewal-hooks/deploy/rolvya.sh
   ```
4. Provision the configuration and its directories, then run the hook once by hand so that the files exist before the first start. Skip this if `TLS_DIR` already holds the three files, because some certbot versions run the hook on first issuance too. With no files present, the hook installs them without starting the service, and removes them again if `check-tls` refuses them:
   ```sh
   RENEWED_LINEAGE=/etc/letsencrypt/live/control.<owner-domain> /etc/letsencrypt/renewal-hooks/deploy/rolvya.sh
   ```
   The configuration's `certificate_chain` must be exactly `[".../leaf.der", ".../intermediate.der"]` and `tls_key` `.../private.der` in the hook's `TLS_DIR`. `intermediate.der` holds every certificate after the leaf, as DER back to back in chain order. The CA decides the chain length and may change it: Let's Encrypt's [default ECDSA chain](https://letsencrypt.org/certificates/) had four certificates on 2026-12-27. The configuration stays the same. The hook refuses fewer than two or more than eight certificates.
5. Confirm, then rehearse a renewal:
   ```sh
   runuser -u rolvya -- /opt/rolvya/bin/rolvya-controller check-tls /etc/rolvya/deployment.json
   certbot renew --force-renewal
   ```
   After the forced renewal, `check-tls` must show a later `valid_until`, and the service must have restarted. Check `systemctl status rolvya` and `https://control.<owner-domain>:8443/health/live`. The certbot package's timer then renews automatically before expiry.
6. Monitor `check-tls` daily. Alert when the command fails or when `remaining_seconds` falls below seven days: renewal should have happened long before. `renewal_due` only marks the last 30 days; with shorter certificate lifetimes it is true for most of a certificate's life, so do not alert on it alone.

If a renewed certificate fails `check-tls`, for example because of a wrong name, a broken chain or a key mismatch, the hook restores the previous files, leaves the running service untouched and exits non-zero. Certbot then reports the failure. The old certificate keeps serving until it expires.

## Storage qualification

Run with the service stopped or running. The probe uses new random file names and removes them afterwards:

```sh
runuser -u rolvya -- /opt/rolvya/bin/rolvya-controller qualify-storage /etc/rolvya/deployment.json
```

For each directory, the report gives:

- the filesystem type of the containing mount and its mount options;
- whether `serve` recognizes the filesystem as persistent (ext4, XFS or Btrfs);
- unsafe options (`ro`, `nobarrier`, `barrier=0`);
- the time for a durable publication: exclusive write, file fsync, no-replace rename and directory fsync, then readback.

It also commits to a WAL-mode SQLite database with `synchronous=FULL` in the database directory and checks its integrity. `qualified` is true only when every part passes.

`power_loss_verified` is always false. A software probe cannot show that acknowledged writes survive a power loss. That depends on the provider's block storage, for example a volume with a documented durability guarantee and no volatile write cache. Record the provider, volume type and its documentation link next to the report. Tmpfs, overlay and container layers are refused or reported as not persistent.

## Evidence to record on #54

- The `check-tls` output before and after the forced renewal, without private paths if they are sensitive.
- The `qualify-storage` report, the provider and volume type, and the durability statement used.
- The commit SHA of the installed distribution.

PROD-01 is complete when both outputs are recorded from the real host and [status.md](../project/status.md) links them.
