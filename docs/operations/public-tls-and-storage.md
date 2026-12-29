---
status: Qualified on one real host behind a reverse proxy and a CDN on 2026-12-29; the certbot path is rehearsed locally only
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
| A real domain, public certificate, host and storage report | Recorded for one installation behind a proxy ([evidence](https://github.com/ygtdmr/rolvya/issues/54#issuecomment-8185421203)). There the CDN renews the public certificate; the certbot steps below were not used |

Renewal deliberately restarts the service. The controller does not reload certificates while running, as recorded on `ServerIdentity::from_der`. A restart takes a few seconds. Sessions, approvals and receipts are in SQLite and survive it.

## What the Owner provides

1. **A remote Linux host** for the controller: a modest VPS (512 MB of memory is enough, see [small hosts](controller-installation.md#small-hosts)) per [ADR 0004](../decisions/0004-control-plane-language.md) and [ADR 0005](../decisions/0005-authoritative-database.md), with persistent ext4, XFS or Btrfs block storage. Never a personal computer. The host and its storage cost money, so choosing them is the Owner's decision.
2. **A domain name** whose DNS `A`/`AAAA` record points to the host, for example `control.<owner-domain>`.
3. **Approval** to run the steps below on that host. These include requesting a certificate from Let's Encrypt: a public, rate-limited external service that records issued certificates in public Certificate Transparency logs.

## Certificate issuance and renewal

Any ACME client that produces PEM files works. These steps use certbot from the distribution's packages. It runs as root, outside the controller.

1. Open TCP 80 for the HTTP-01 challenge only while certbot runs, or use a DNS-01 plugin instead. Open the controller's listener port, `8443` in the [example configuration](../../deploy/controller/deployment.example.json). The canonical origin must name the port that browsers use, for example `https://control.<owner-domain>:8443`.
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

## Behind a reverse proxy

[ADR 0052](../decisions/0052-trusted-reverse-proxy.md) allows a proxy such as Caddy, nginx, Traefik or HAProxy to publish the panel on port 443. **The proxy host can then read passwords and sessions**, so use only a host you control. The public certificate belongs to the proxy; the steps above are not needed on the controller host.

1. Connect both hosts over a private network or tunnel, and let the controller's firewall accept the listener port from the proxy only. The examples use `10.66.0.1` for the proxy and `10.66.0.2` for the controller.
2. Create the certificate for the connection between them. `CA:FALSE` is required. The controller refuses a certificate that is valid for ten years or more:
   ```sh
   openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -days 1825 \
     -subj /CN=control.<owner-domain> -addext subjectAltName=DNS:control.<owner-domain> \
     -addext basicConstraints=critical,CA:FALSE -keyout private.pem -out rolvya.pem
   openssl x509 -in rolvya.pem -outform DER -out leaf.der
   openssl pkcs8 -topk8 -nocrypt -in private.pem -outform DER -out private.der
   ```
   Install both DER files for the service user with mode 0600 and delete `private.pem`. Copy only `rolvya.pem` to the proxy. Nothing renews this certificate: monitor `check-tls` and replace it on both hosts before it expires.
3. Configure the controller. The origin is the address in the browser, without a port for 443:
   ```json
   "canonical_origin": "https://control.<owner-domain>",
   "listen": "10.66.0.2:8443",
   "certificate_chain": ["/etc/rolvya/tls/leaf.der"],
   "reverse_proxy": { "trusted_addresses": ["10.66.0.1"] }
   ```
4. Configure the proxy. It must set `X-Forwarded-For` to the visitor's address alone, keep the original `Host`, verify the controller's certificate, and open a new connection for each request, because the controller closes idle ones after a few seconds.

   Caddy:
   ```
   control.<owner-domain> {
     reverse_proxy https://10.66.0.2:8443 {
       header_up Host {http.request.hostport}
       transport http {
         tls_server_name control.<owner-domain>
         tls_trust_pool file /etc/caddy/rolvya.pem
         keepalive off
       }
     }
   }
   ```
   nginx, inside the `server` block of the site. `$proxy_add_x_forwarded_for` does not work here, because it keeps what the visitor sent:
   ```nginx
   location / {
     proxy_pass https://10.66.0.2:8443;
     proxy_http_version 1.1;
     proxy_buffering off;
     proxy_ssl_verify on;
     proxy_ssl_trusted_certificate /etc/nginx/rolvya.pem;
     proxy_ssl_name control.<owner-domain>;
     proxy_ssl_server_name on;
     proxy_set_header Host $http_host;
     proxy_set_header Connection "";
     proxy_set_header X-Forwarded-For $remote_addr;
     proxy_set_header X-Forwarded-Proto $scheme;
   }
   ```
5. Check `https://control.<owner-domain>/health/live` through the proxy. The same request sent directly to the controller from another host must fail. A 401 through the proxy means that a forwarded header or `Host` is missing or wrong.

If another proxy or CDN stands in front of this one, all visitors appear with its address and share their limits. Use it only if this proxy restores the visitor address from the CDN's header, trusts that header from the CDN's published address ranges alone, and a firewall admits only those ranges. One installation runs this way. The CDN then also sees passwords and sessions, and must not change the pages: the panel's content security policy blocks scripts that a CDN adds.

Rehearsed on 2026-12-28 in containers with Caddy 2.11.9 and nginx 1.30.9. Traefik and HAProxy were not tried.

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
