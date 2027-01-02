# Controller installation and recovery

G1-10 implements `apps/controller` and `controller_keys::operations`. This is a direct-TLS human-panel service, not a paid execution launcher. Real first-human evidence, public PKI, a qualified mail provider, independent off-host key custody and external-effect reconciliation remain operational prerequisites. Private TLS/identity/mail fixtures do not qualify those prerequisites.

## Build and install

Build on Linux from a reviewed clean commit using Rust 1.99.1 and the committed npm lockfile:

```sh
scripts/package-controller.sh /absolute/new/distribution
```

The distribution includes the optimized controller, exactly four web files, a nonsecret configuration example, a systemd unit and `SOURCE.json` with source/binary/web commitments. Node and Vite are build tools only. Install under `/opt/rolvya`; provision a dedicated non-root `rolvya` service identity. Review [the unit](../../deploy/controller/rolvya.service) against the actual host. It allows writes only to database, scratch and backup directories; custody/configuration/application files remain read-only during normal service. Core dumps, new privileges, capabilities, device access and namespace creation are restricted. This unit does not qualify AWS isolation.

Create private service-owned directories with mode 0700 for database, scratch, key custody, backup destination, and backup-key custody. Configuration, DER certificate chain/private key, enrollment public key and protection-secret files must be service-owned regular files with mode 0600. Ancestors must satisfy existing custody ownership/write restrictions; no symlink/hardlink adoption. Public assets may be root-owned and read-only. Use separate normalized absolute paths as illustrated in [the configuration](../../deploy/controller/deployment.example.json); replace every example pin and UID. The service requires recognized persistent ext4/XFS/Btrfs for authoritative database/key storage and the configured filesystem backup destination; overlay/tmpfs fixture acceptance is not production qualification.

Pin the complete audited browser build (the core shell files plus reviewed brand and locale files) with `rolvya-controller asset-digest /opt/rolvya/web`. Configure the canonical HTTPS origin and matching unprivileged listener port. Supply leaf/intermediate DER certificates and a matching DER private key. A `certificate_chain` file may hold several certificates back to back; at most eight are served in total. Production preparation verifies hostname, time validity and the public trust chain. No forwarded-header proxy trust is installed by default. Do not terminate TLS at an arbitrary proxy; the one supported way is a [trusted reverse proxy](public-tls-and-storage.md#behind-a-reverse-proxy) (ADR 0052). Issue and renew the public certificate, check renewed files with `check-tls` before a restart, and record storage evidence with `qualify-storage`, as described in [public TLS and qualified storage](public-tls-and-storage.md).

The same distribution is also available as a [container image](container-image.md). On a small host prefer the package: it needs no Docker daemon.

For a reviewed distribution, a host administrator installs the public executable/assets as root-owned read-only files, then provisions service-owned private state separately (replace the distribution path and complete account/configuration review first):

```sh
install -d -o root -g root -m 0755 /opt/rolvya/bin /opt/rolvya/web
install -o root -g root -m 0555 DISTRIBUTION/bin/rolvya-controller /opt/rolvya/bin/
install -o root -g root -m 0444 DISTRIBUTION/web/* /opt/rolvya/web/
install -d -o rolvya -g rolvya -m 0700 /var/lib/rolvya /var/lib/rolvya-scratch /var/lib/rolvya-keys /var/lib/rolvya-backup-keys /srv/rolvya-backups /etc/rolvya
```

Provision the completed configuration and referenced TLS/enrollment files with service ownership and mode 0600 through the protected host channel. Do not copy example placeholders into an enabled service. Install the reviewed unit under systemd only after setup and validation; use `systemctl start/stop rolvya` for normal lifecycle. Ordinary upgrades stop the unit before explicit migration and replacement. A read-only package directory is not itself a configured service.

## Deliberate setup

Run host commands as the dedicated identity through protected administrative access. No setup HTTP route exists. `inspect CONFIG` opens/inspects the host installation; on genuinely empty database/custody directories the host tool may create the initial database. `serve` never creates or upgrades it. `prepare-setup CONFIG` records a ten-minute installation/UID/request-bound approval. Review its nonsecret payload and commitment; deliver the exact `{ "request": "…", "sha256": "…" }` via a restricted input descriptor to `initialize CONFIG`. No key is printed. Repeated, ambiguous or interrupted setup must be investigated; never delete evidence to force fresh eligibility.

Normal `serve CONFIG` only loads the existing current schema and matching key. Missing keys are errors, not regeneration instructions. Before a reviewed upgrade, stop the service, verify backups and run explicit `migrate CONFIG`; unknown versions/checksums fail. Published migrations never change; each upgrade only adds new ones.

## First human and initial project binding

Before first-human enrollment, create a verified pre-enrollment backup and separate kit. An interrupted pending enrollment is not reset automatically; use the protected isolated restore procedure with that point and a fresh independently signed request.

Host administration is not human identity or project ownership. Provision an independently controlled Ed25519 enrollment verifier public key and its SHA-256 pin through the protected host boundary. The controller includes no production signing service or self-attestation switch. A real issuer must independently establish the intended identity/mailbox and retain the evidence; an email string, operator UID or fixture signature cannot establish that fact.

`prepare-human CONFIG` accepts bounded strict JSON through a restricted descriptor: `spec` contains email, allowed primary methods and email-login policy; `password` is included only in this private input. The recorded request contains a keyed password/policy commitment, never a password. Password-only operation is supported after legitimate enrollment. Do not put these inputs in shell history, argv or tracked files.

The independent issuer signs the exact serialized `EnrollmentStatement` with Ed25519 over `rolvya/independent-first-human/v1` followed by a NUL byte and the Rust canonical JSON bytes. The statement binds version 1, request ID/commitment, installation, recipient, evidence SHA-256, verification time and expiry (at most ten minutes). `SignedEnrollment` contains this statement and a standard-base64 signature. `enroll-human CONFIG PROOF_FILE` requires the same password on a restricted stdin descriptor. A private proof file and pinned external verification key are mandatory. The canonical signed statement, verifier public key and domain-separated digest are retained as immutable host evidence; both existing enrollment transactions require that exact receipt. No project role is created by enrollment; voluntary TOTP and existing primary-proof rules remain unchanged. Actual issuer qualification is still required for deployment.

The first human creates new projects in the panel and becomes their Owner ([ADR 0054](../decisions/0054-project-creation.md)); no host command is needed.

For an existing project, `prepare-binding CONFIG` reads strict `{project,human,legacy}` input through a protected descriptor. It verifies the exact existing actor and active human and records a short-lived keyed approval. The intended human must then authenticate normally and affirm the approval through the same-origin CSRF-protected `POST /api/control/v1/auth/project-binding` with `{approval,confirm:true}`. This endpoint accepts no caller-selected project/human/role. It invokes existing `bind_existing_project` authority, preserving conflict and last-Owner protection. There is no public ownership claim, bulk adoption or budget change. Current browser enrollment/binding guidance is operator-assisted; no general administration console is exposed.

## GitHub App credentials

`github-app-intake CONFIG` stores one GitHub App's private key and webhook secret in the encrypted Secret Broker for one existing project. It contacts no remote and activates nothing: GitHub access also needs the project Owner's consent to the exact record versions in the panel and the `github` configuration section below.

Put both secrets in separate files on the controller host, owned by the service identity with mode 0600, in a directory with mode 0700 that is outside every controller directory (database, custody, scratch, assets, backups, archive). The key file is the PKCS#1 PEM file exactly as GitHub issues it; the command converts it to PKCS#8 in memory. The webhook secret is 32 to 128 printable characters **without a trailing line break**. The command reads strict JSON on stdin that names the files and never contains a secret:

```json
{ "project": "PROJECT", "request": "intake-1", "app_id": 123, "private_key_file": "/etc/rolvya/github/private-key.pem", "webhook_secret_file": "/etc/rolvya/github/webhook-secret" }
```

It prints the App ID and the two record references (`signing_key`, `webhook_secret`) for the repository binding, and no secret. Everything is checked before the first write. If the command is interrupted, repeat it with the same `request` and the same files; a different request does not overwrite. To replace both secrets, add `"replace": { "signing_key": 1, "webhook_secret": 1 }` with the current versions and use a new `request`. Consent to the earlier versions stops working at once, so the Owner must consent again. The command is refused while a restore hold exists.

The command cannot check that the key belongs to the App ID; GitHub does that at first use. After a successful intake, remove the plaintext files from the host, and keep any other copy only in protected custody. Replacing a record here does not delete the old key at GitHub.

## Model account

Without a `model` section in the controller configuration there is no model account, and the panel shows nothing about it. The section names exactly one account and up to eight models whose prices the controller knows (`claude-haiku-5-5`, `claude-sonnet-5-6`, `claude-opus-5-6`):

```json
"model": { "provider": "anthropic", "account": "main", "models": ["claude-haiku-5-5"] }
```

`account` is your own name for it: up to 40 lower-case letters, digits and hyphens. Use another name for another account; the key of each account is stored separately.

Before you store a key, create it at the provider for this purpose only and set a low spending limit there. That limit is the only protection if somebody takes over this host. Use an ordinary API key whose scope is one workspace; a key for the whole organization needs an additional header that the controller does not send. Admin keys are refused.

`model-key-intake CONFIG` stores the key encrypted for one existing project. It contacts nobody and permits nothing. Put the key on one line in a file that belongs to the service identity, with mode 0600 in a directory with mode 0700 outside every controller directory, as for the [GitHub App](#github-app-credentials). Then give the command strict JSON on stdin:

```json
{ "project": "PROJECT", "request": "model-key-1", "key_file": "/etc/rolvya/model/api-key" }
```

It prints provider, account and key version, never the key. If it is interrupted, repeat it with the same `request` and file. To replace the key, add `"replace": 1` with the current version and use a new `request`; approval, check and permit of the old version stop working at once. Remove the plaintext file afterwards. Replacing a key here does not delete the old one at the provider.

In the panel an Owner then sees the card **Paid model calls**: approve the account with the password, run the free check, and give a [permit](../decisions/0059-model-call-permit.md) with models, total and end. Starting workers stays closed, so a permit alone leads to no call in this version.

## GitHub access gate

Without a `github` section in the controller configuration, no GitHub client exists. The section names exactly one App, installation and repository, and a mode without a default:

```json
"github": { "app_id": 123, "installation_id": 456, "repository_id": 789, "mode": "read_only" }
```

`read_only` lets the controller request tokens with read permissions only. `publish` also permits isolated `rolvya/…` attempt branches and draft pull requests, and never a merge. Enabling `publish` is a live Git write and needs the Owner's explicit approval first. The gate only narrows access: current Owner consent, accepted work and the restore hold are still checked, and a binding for another App, installation or repository is refused before the App key is opened.

`github-inspect CONFIG` reads `{ "project": "PROJECT" }` on stdin and makes one read-only check: installation, exact permissions, repository identity and the head of the source branch. It signs an App JWT with the stored key and requests one read token, which GitHub expires after an hour. It prints no secret. `serve` does not use the GitHub client yet; it only receives webhooks, as described next.

### Owner consent

With the `github` section and the stored keys in place, every Owner sees the card **GitHub repository** in the panel: on a project without a plan at the top of the page, otherwise in Connections. It shows the App, installation and repository of this configuration. The Owner enters the repository name, the source branch and the folders that may change, chooses how long the consent lasts and confirms it with the password. Consent to anything else than the configured identities has no effect. Then `github-inspect` can check the connection.

### Webhook

While the `github` section exists, `serve` accepts GitHub's messages at `POST https://CONTROLLER/hooks/github`. In the settings of the App, enter this address and the stored webhook secret, choose the content type `application/json`, and **subscribe to no events**. GitHub always reports changes of the installation itself. Every other message about the repository also ends the consent, so a subscription would only stop work.

- The signature over the body is the only authority. Unsigned, altered or browser requests are refused, and nothing of them is stored.
- A suspended or deleted installation, a removed repository, or changed permissions end the consent of every project that uses this repository, until its Owner consents again. No message can grant or restore access.
- The message is an early signal only. GitHub does not repeat a failed delivery by itself, so the controller also checks the installation at GitHub before it requests a token.
- A CDN or firewall in front of the controller must let `POST /hooks/github` through without a browser check. Everything else can keep that check.

## Listener for workers

**Not needed today:** the listener admits no worker while production launch is closed. [ADR 0057](../decisions/0057-worker-listener.md) explains the rules. Do not open the port before a worker network exists.

1. Create the certificate for the address that workers will use. `CA:FALSE` is required, and ten years or more are refused. For a DNS name write `DNS:` instead of `IP:`.
   ```sh
   openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -days 1825 \
     -subj /CN=rolvya-workers -addext subjectAltName=IP:2001:db8::1 \
     -addext basicConstraints=critical,CA:FALSE -keyout private.pem -out worker.pem
   openssl x509 -in worker.pem -outform DER -out worker.der
   openssl pkcs8 -topk8 -nocrypt -in private.pem -outform DER -out worker-key.der
   ```
   Install both DER files for the service user with mode 0600 and delete `private.pem`. Do not reuse the panel's certificate.
2. Configure the controller. `origin` and `listen` must name the same port, and it must not be the panel's:
   ```json
   "worker_listener": {
     "listen": "[2001:db8::1]:8444",
     "origin": "https://[2001:db8::1]:8444",
     "certificate": "/etc/rolvya/tls/worker.der",
     "tls_key": "/etc/rolvya/tls/worker-key.der",
     "allowed_networks": ["2001:db8:1::/56"]
   }
   ```
3. Run `check-tls CONFIG`. It reports the certificate under `worker_listener`.
4. Let the host's firewall accept the port from the same networks only, then restart the service. A wrong address or certificate stops the start, including the panel.

Workers must reach the port without a proxy, CDN or load balancer that ends TLS. Replace the certificate only while no worker runs.

## Service, mail and readiness

`serve CONFIG` starts the existing rustls/Axum human panel and bounded backup scheduler, and drains on SIGTERM/SIGINT. Database pool size remains four. Public `/health/live` reports process liveness; `/health/ready` reports a bounded database-serving check only. Host-only `readiness CONFIG` distinguishes schema/key/auth, persistent storage, recent verified backup, restore completion and external reconciliation. Its pre-listener `browser_https_ready` is false. Billable execution is always false in this executable; no Boolean config flag enables workers/providers.

Since RC-02, `serve` also runs the R06/R08/R09 control loop in **closed** mode: it examines activated plans but admits nothing, and records a liveness heartbeat (forward migration 0025, so run `migrate CONFIG` before `serve`). `readiness CONFIG` reports `control_loop_running` (heartbeat `running` and at most 60 s old) and `control_loop_mode`. A crashed process reads as not running once its heartbeat is stale. See [installed runtime composition](../development/installed-runtime.md).

The implicit-TLS SMTP adapter implements fixed-host authentication, bounded protocol handling and one-shot dispatch through existing HumanAuth challenges. SMTP 250 acceptance is not delivery. A separately controlled Ed25519 delivery signer must bind operation, keyed message commitment, provider, installation and chronology; durable replay checks precede redemption. No real provider qualification is installed, so production email login/recovery remains unavailable. Do not claim mail was sent or offer a usable reset link when unavailable. A support URL is displayed only when actually configured. The test provider exercises SMTP TLS and signed delivery without external messages.

RC-06 adds forward migration 0026 (run `migrate CONFIG` before `serve`) and an optional activity archive with signed checkpoints. Its archival runs only as a scheduled host command; see [activity archive](../development/activity-archive.md).

RC-07 adds forward migration 0028, optional further archive targets under `activity.targets`, and the scheduled host command `migrate-activity CONFIG`, which copies Owner-approved archive history between targets and deletes nothing; see [storage targets and migration](activity-storage-migration.md).

## Backups and retention

`generate-secret NEW_PRIVATE_PATH` publishes 32 OS-random bytes once, without printing them. Use distinct backup and emergency recovery secrets with separate custody. Normal startup never asks for the recovery secret.

`backup CONFIG frequent` and `backup CONFIG daily` use the existing consistent SQLite snapshot, integrity/foreign-key/schema verification and complete bounded table inventory. The service checks every minute whether one is due: a frequent backup 13 minutes after the last one, a daily one after 86400 seconds. The two minutes below 15 leave room for the minute between checks and the minute until the copy outside the host, so both normally exist before the last one is 15 minutes old. This is a schedule, not an approved RPO guarantee: a long backup or a failing network takes longer.

When a frequent backup is due, the service first compares every table of the database with the manifest of the newest backup of either class at the destination. If nothing changed and that backup still verifies, no new one is written; the time of the check is recorded (`controller_backup_check`, forward migration 0031, so run `migrate CONFIG` before `serve`) and `readiness` accepts the backup as current for another 15 minutes. The control loop's heartbeat and the records of backups themselves do not count as changes. Every sign-in does. Daily backups and an explicit `backup CONFIG …` are never skipped.

The database is capped at 256 MiB. A larger installation needs a separately reviewed storage extension, not truncation. Backup, verification and restore work in chunks, so their memory use does not grow with the database; see [small hosts](#small-hosts).

Backup envelopes use existing XChaCha20-Poly1305 with a distinct 256-bit backup key, random 192-bit nonce and version/domain-separated authenticated content. The encrypted payload contains the manifest and database.

Since format version 2 (`ROLVYAOP2`) the payload is split into 256 KiB chunks with the STREAM construction: each chunk has its own authentication tag, and its nonce holds 19 random bytes, the chunk number and a mark for the last chunk. A reordered, repeated, missing, foreign or appended chunk and a truncated file are refused. A restore authenticates the whole envelope before its first write, then reads it again and requires the same SHA-256. Version 1 envelopes, one authenticated message, stay readable but need memory for the whole database while they are read. Earlier controllers cannot read version 2.

Destination readback, authenticated decryption and SHA-256 verification precede the durable successful receipt. The filesystem destination uses exclusive staged publication and fsync; this is not independently protected off-host storage. A copy outside this host needs the [optional section below](#copies-outside-this-host). Internal artifacts reside in SQLite; external Git/provider resources are represented by identity records, not backed-up remote content.

`retention CONFIG` (also run by `serve` every minute) reads stored points only when one is due for deletion. It retains every frequent point of the last 24 hours, then the newest one of each hour until seven days, and daily points for thirty days, preserving at least one verified usable point in each class. It verifies the replacement before deleting an older point. Cleanup intent precedes unlink, final receipt follows directory fsync; restart may complete this exact recorded cleanup. Corruption blocks deletion. Filesystem publication and SQLite commit are separate boundaries, not a distributed atomic transaction.

## Copies outside this host

Without the `offsite_backup` section every backup stays on this host, and losing its disk loses them all. The section names one bucket of an S3-compatible service ([ADR 0055](../decisions/0055-offsite-backup-copies.md)):

```json
"offsite_backup": { "endpoint": "https://ACCOUNT.r2.cloudflarestorage.com", "region": "auto", "bucket": "BUCKET", "credential_file": "/etc/rolvya/offsite.json" }
```

Choose where backups are kept:

| Kept | Configuration |
| --- | --- |
| On this host only | no `offsite_backup` section |
| On this host and in the bucket | the section as shown; recommended |
| In the bucket only | the section with `"keep_local": false` |

In the last case a backup is still written to `backup_destination` first and removed within about a minute after its copy was verified. While the bucket cannot be reached, backups stay here for their normal period. Recovery then always needs the network and the bucket, and `restore-db` needs `offsite-fetch` first.

`credential_file` is owned by the service identity with mode 0600 and holds `{ "access_key_id": "…", "secret_access_key": "…" }`. Prepare the bucket first:

- Keep it private. Give the credentials read and write access to this bucket only.
- Add lifecycle rules: delete objects under `frequent/` after 8 days and under `daily/` after 31 days. The controller deletes nothing there, so without these rules the bucket grows forever.
- Add a retention lock if the service has one: 7 days for `frequent/` and 30 days for `daily/`. Then stolen credentials cannot remove these copies.

Then run `migrate CONFIG` (forward migration 0033), `offsite-copy CONFIG` for a first check, and start the service. `serve` looks every minute for new points. `readiness CONFIG` reports `offsite_backup` as `not_configured`, `never`, `recent` or `stale`; `stale` means that a point is older than 15 minutes and still has no copy. `Unauthorized` in the log means wrong credentials, missing permission or a wrong clock on this host. New credentials can need a few seconds before the service accepts them.

Every new point is uploaded once and downloaded once for the check. At most about 112 points a day are created, so a 2 MB database moves up to about 225 MB a day in each direction and stores up to about 1.9 GB. Check the prices of the service, also for downloads and requests.

The bucket never holds a key. Keep a copy of the **backup key**, the **recovery kit** and the **recovery secret** outside this host too, or the copies cannot be opened. Keep them apart from the bucket and its credentials.

To restore on a new host, install the controller with the configuration, the backup key and bucket credentials, then:

```sh
rolvya-controller offsite-list CONFIG
rolvya-controller offsite-fetch CONFIG BACKUP_ID NEW_PRIVATE_DIRECTORY
rolvya-controller restore-db CONFIG NEW_PRIVATE_DIRECTORY BACKUP_ID
```

The first two need no database. `offsite-fetch` authenticates the whole download with the backup key and removes it when that fails. Continue with `recover-key` as described [below](#separate-emergency-kit-and-isolated-restore). For a restore drill, use credentials that can only read, or remove the section before the drill host runs `serve`: otherwise it uploads its own backups to the same bucket.

## Small hosts

The controller is meant to run on a host with 512 MB of memory. Agents run on remote workers, not on this host, and the distribution is built elsewhere: compiling Rust needs far more memory.

| Measured 2026-12-27, x86-64 container | Peak resident memory |
| --- | --- |
| Packaged controller through the installed journey, small database (CI) | 91 MiB |
| Backup of a 240 MB database, release build | 38 MiB (7.4 s) |
| Restore of the same database, release build | 45 MiB (7.5 s) |
| The same backup before format version 2, test build | 1021 MiB |

Backup and restore ran in one process under a hard 200 MB limit without swap. No real host has been measured yet, and the operating system needs memory too. The [unit](../../deploy/controller/rolvya.service) limits the service to 384 MB (`MemoryMax`). On a 512 MB host, also provide a small swap file, for example 512 MB, for package updates and certbot. Restoring a version 1 backup needs memory for its whole database. A database near the 256 MiB limit needs free disk space for its snapshot in the scratch directory and for every retained backup: at most about 285 full copies (111 of the last day, 144 hourly, 30 daily), so about 5.7 GB for a 20 MB database. Quiet periods need less.

Work repeats at these intervals: a comparison every 13 minutes, with a full backup only after a change, a full backup every day, and a retention check every minute that reads no backup unless one is due for deletion.

## Separate emergency kit and isolated restore

`export-kit CONFIG NEW_KIT_PATH` reads exactly 32 high-entropy recovery-secret bytes from a restricted descriptor. It encrypts every retained controller key version and the installation/key-version metadata using XChaCha20-Poly1305 with an independent domain and nonce. It rejects reuse of the backup key or controller key. This implementation deliberately uses an OS-generated secret, not a human password; no password-derived KDF is offered. Store the encrypted kit off-host apart from ordinary backups, and the recovery secret separately again. Path separation alone does not prove independent failure domains.

On a clean isolated destination, provision protected directories, compatible configuration and the matching backup key. With the service stopped:

```sh
rolvya-controller restore-db CONFIG SOURCE_DIRECTORY BACKUP_ID
rolvya-controller recover-key CONFIG KIT_PATH < RECOVERY_SECRET_FILE
rolvya-controller readiness CONFIG
```

`restore-db` authenticates/decrypts the backup, verifies schema/digest/table inventory, stages it and commits a permanent restore/reconciliation hold before publishing the database. It refuses an active destination or partial evidence. A backup written by an earlier controller is accepted when its migration history is an exact prefix of this build's embedded migrations: same versions, same checksums, all successful. Its inventory is verified against the authenticated manifest in the private scratch directory. Only the embedded migrations are then applied there, before the target data or key directory is written. The receipt reports `upgraded_from` with the backup's schema. A newer schema, a different or failed migration history, an inventory mismatch or a failing migration is refused with the target untouched. An interrupted upgrade leaves only a scratch copy, which the next attempt discards. Downgrade restores are not supported. `recover-key` authenticates the separately encrypted kit against that database, refuses healthy-key overwrite, opens every wrapped record, and durably completes recovery. Interrupted matching publication can resume; unknown/corrupt files are not automatically adopted.

Old sessions, primary proofs, pending host approvals and recovery codes are revoked/restricted; active voluntary TOTP remains enrolled with a replay floor. Legitimate users authenticate afresh. Original memberships, frozen DAG, accepted artifacts, approvals, held/settled/unknown financial records and Git identities remain. Every authorized project role receives a historical-state notice in all five sections. The hold blocks admission, worker/model/provider authority and remote Git writes without releasing money or pretending old external tasks stopped. No host command releases it.

### Releasing the hold

An Owner of each project releases it in the panel ([ADR 0056](../decisions/0056-restore-hold-release.md)). The project shows the card **Restored from a backup** with the time of the backup and of the restore, and what is still open:

1. Check your model provider, cloud account and GitHub for anything that was started, spent or written for this project after the backup. Rolvya cannot see it.
2. An open item in the card refuses the release: unfinished work, a cloud task not confirmed as stopped, a cost that is not final, or an unconfirmed GitHub write. Such a project stays held.
3. Confirm the statement, prepare the release, enter the password again and release the project.

The release is recorded permanently and starts nothing by itself. A change of the project in between needs a new release, and a later restore holds every project again. Run `migrate CONFIG` (forward migration 0034) before `serve` on an updated host.

Keep multiple compatible recovery points and verify a kit before relying on it. Key rotation is a separate procedure: see [key rotation](key-rotation.md). A host compromise can expose loaded keys/plaintext memory; zeroization and backup encryption do not protect against a fully compromised controller. Backup-key compromise exposes backup contents and permits forged backup envelopes; a matching kit verifies key identity, not externally current ledger history. Recovery-secret compromise with its kit exposes the controller key. Joint custody compromise remains outside these protections.

## Evidence and release gates

Tests use actual SQLite, protected files, Argon2id, rustls HTTPS, subprocess SIGKILL/reopen, signed private identity/mail fixtures and production web assets in browser CI. Process-death tests do not establish physical power-loss guarantees. Runtime measurements and exact-head CI are recorded in the PR, including the distinction between unique tests and nested crash cases.

Public domain/PKI, independently verified first-human issuer, qualified mail receipts, authorized off-host destination, real restore reconciliation, effective AWS isolation, provider entitlements and external spending boundaries remain unqualified. Dependency alert #1 remains inaccessible and separate from the full-lock rsa/RustSec advisory. Routine merge smoke requires Owner-controlled re-verification under the [existing procedure](../development/pull-request-integration.md); this work changes no protections or smoke receipts. Final PWA icons and physical-device/screen-reader certification are still release gates.
