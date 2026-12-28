# ADR 0055 — Copies of backups outside the controller host

Status: **Approved** by the Owner's merge of PR #121 (2026-12-29); point 8 was requested by the Owner on 2026-12-29
Date: 2026-12-28

## Context

[ADR 0015](0015-backup-recovery.md) requires encrypted backups on storage independent of the controller host, and [ADR 0016](0016-s3-first-backup-adapter.md) selects an S3-compatible adapter first. Until now every backup stayed on the disk of the controller: losing that disk lost the database and all its backups.

## Decision

1. **The local backup stays the recorded backup.** A separate task copies its encrypted envelope to one bucket. A slow or failing network never delays or fails a local backup.
2. **Every minute the newest point of each class is copied if it has no recorded copy.** Points missed during an outage are not sent later, because the newest ones contain their data. After a failure the task waits 1, 2, 4 and 8 minutes, then 15.
3. **A copy counts only after readback.** The controller authenticates the local envelope, uploads it with its SHA-256, downloads the stored object and compares the digest. Only then it records the copy in SQLite (migration 0033).
4. **The controller creates objects and never deletes or replaces them.** Uploads use `If-None-Match: *`. Retention is the bucket's lifecycle rule for each prefix (`frequent/`, `daily/`). A retention lock on the bucket also protects copies from somebody who took over the controller or its credentials.
5. **The credentials are a private file on the host**, not a Secret Broker record: a new host needs them before it has a database.
6. **The bucket receives ciphertext only.** The backup key, the controller key and the recovery kit are never uploaded.
7. **Configuring a bucket is the administrator's authorization to use it.** Without the section there is no client. The controller cannot see the provider's prices, so it enforces no spending limit here; the operations guide states the expected volume.
8. **The administrator chooses where backups are kept:** on this host only (no section), on both (default with a section), or outside only (`"keep_local": false`). In the last case a backup is still written here first and removed after its copy was read back and recorded. A point without a copy stays here for its normal period, so an outage loses nothing.

`aws-sigv4`, already in the dependency tree through the AWS SDK, signs the requests. The full S3 SDK is not added: the adapter needs three request types.

## Consequences

- Without new daily points, the lifecycle rule eventually removes every remote copy. `readiness` reports `stale` when a point stays uncopied for longer than 15 minutes, but nothing sends an alert yet.
- A provider must support `If-None-Match: *` on uploads and must verify `x-amz-content-sha256`. Otherwise uploads fail instead of overwriting.
- With outside-only backups, recovery always needs the network, the bucket credentials and the provider. The check for changes then trusts the recorded copy and does not download it again.
- Turning local copies off removes the local points that are already copied. Older points without a copy expire normally.
- One bucket is supported. A second destination needs a further change.
- The provider sees object names (class, time, random backup ID), sizes and access times.

Related: [installation guide](../operations/controller-installation.md#copies-outside-this-host), [backup and recovery](../operations/backup-recovery.md), [#56](https://github.com/ygtdmr/rolvya/issues/56).
