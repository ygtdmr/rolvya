---
title: Activity Archive and Audit Checkpoints
status: RC-06 implemented, merged in PR 80
issue: https://github.com/ygtdmr/rolvya/issues/50
---

# Activity archive and audit checkpoints (RC-06)

Implements part of [ADR 0030](../decisions/0030-project-activity-audit-log.md): archival of project activity, signed checkpoints outside SQLite, verification and Owner retrieval.

## Owner decisions (2026-11-30)

- **Copy, never delete.** Event tables are immutable by trigger and referenced by other tables. Rows stay; lawful deletion is a separate later decision.
- **A separate Ed25519 key** signs checkpoints. It is not derived from the controller key.
- **A host command** archives and signs. The web service never loads the signing key.
- **A pluggable storage interface and a local directory adapter.** Owner selection among administrator-allowed targets and migration of history between them are RC-07: see [storage targets and migration](../operations/activity-storage-migration.md).

## Design

| Piece | Location |
| --- | --- |
| Archive, chain, verification | `controller_keys/activity.rs` |
| Directory adapter, host commands, readiness | `controller_keys/operations/activity.rs` |
| Owner reads | `human_auth/sessions/owner/activity.rs`, `https/activity.rs` |
| Database memory of checkpoints | migration 0026, `activity_checkpoints` (append-only, not a trust root) |

One run covers every event that no checkpoint covers yet, not only old ones, so that recent history is protected as well. For each project it writes content-addressed **segments** (one per retention class, at most 2,000 entries per checkpoint) and then one signed **checkpoint** that names the previous checkpoint's digest, the covered range of every source, and the segments. Finally it records the checkpoint in SQLite, after checking again that the rows match.

A segment entry holds source, sequence, event kind, time and a SHA-256 digest over the complete row. It holds no actor, payload, reference or credential. Segments are not compressed (no compression library is in the reviewed dependency set) and not encrypted.

Sources: scheduler, worker and publication (routine, 1 year); activation, finance, governance, provider, secret and worker security (critical, at least 3 years). The class is fixed server policy. `retainUntil` is recorded; nothing expires or is deleted.

The panel hides an event only if it is older than 90 days **and** covered by a recorded checkpoint **and** an archive is configured. Plan activations have no recorded time and are never hidden.

## Commands

```bash
rolvya-controller generate-activity-key /private/new.seed /private/activity.pub   # prints the digest for the configuration
rolvya-controller archive-activity CONFIG /private/new.seed
rolvya-controller verify-activity CONFIG                                          # non-zero exit if anything does not verify
```

Configuration (optional; absent means nothing is archived or hidden):

```json
"activity": {"archive": "/srv/…", "checkpoints": "/srv/…", "public_key": "/etc/…", "public_key_sha256": "…"}
```

Both directories are private, distinct from every other configured directory, and refused otherwise. The seed must be outside all of them. `readiness` reports `activity_checkpoint` as `not_configured`, `never`, `stale` (older than 48 hours) or `recent`; that is freshness, not verification. Unlike backups, which the service also schedules, archival runs **only** when an administrator schedules the command.

Owner-only HTTPS: `GET …/projects/{project}/activity-archive` (verified checkpoints) and `…/activity-archive/{checkpoint}/{routine|critical}` (entries). The caller is authorized before and after storage is read, and no transaction is held during it. Evidence that does not verify returns `409 archive_unverified` and no entries. There is no panel view yet.

## What is detected

- A changed or missing segment or checkpoint, another key, installation, project or order, and a broken link.
- A changed, removed or added row in a covered range, and a replaced or forgotten database record.
- A checkpoint chain shorter than the database remembers, and rolled-back rows.

Archival stops for a project whose chain does not verify, or whose unrecorded checkpoint is not true of the rows. It does not recheck older rows; `verify-activity` does.

**After a restore**, the recorded restore starts a new epoch: ranges begin again, the chain continues from the last stored checkpoint, and segments from before the restore stay readable. Without a recorded restore, the same state is reported as `checkpoint_not_recorded` and archival is refused.

**Interruption:** a kill before the checkpoint leaves the old state and possibly an unreferenced segment; a kill after it leaves a complete checkpoint, which the next run verifies and records. Half-written files are never read and are replaced by the next run.

## Limits

- **A local directory is not an independent trust root.** Whoever controls the host, the directories and the seed can rewrite everything, including truncating the newest checkpoints together with the database's memory of them. Reports say `independentlyProtected: false`. Keeping the seed off the host between runs, and real off-host storage (PROD-03), reduce this. No such adapter exists.
- The host command runs as the service user, so separation of the seed is by location and procedure, not by operating-system identity.
- Installation-wide events (human security, sessions, controller operations), AWS execution journals and coding evidence are not archived here.
- Events after the last checkpoint are not protected until the next run. Key rotation for checkpoints is not implemented.
- Verification reads the whole chain and all segments; retrieval reads the whole chain.
- Since RC-07, reads try the project's home target first, then its write targets, then `primary`. Every object is still checked by digest and signature.

## Evidence

`operations::tests::activity` (9 tests, one of them a child entry point: tampering, forged keys and histories, two storage adapters under one contract, project separation, restore epochs, SIGKILL at each boundary and half-written files, configuration), `archived_activity_is_owner_only_project_scoped_and_never_shown_unverified`, `activity::tests` (correctly signed but inconsistent checkpoints and segments), `only_canonical_archive_paths_parse`, `v25_activity_checkpoint_upgrade_preserves_plans_and_rolls_back_failed_schema`, and two stages of the installed offline journey.

Mutation checks: 28 of 28 are caught, covering signature, chain, scope and row checks, the remembered chain, adoption, restore epochs, retention classes, Owner and repeated authorization, the panel window, and storage. Eight initially survived and their tests were added; a ninth exposed a redundant key-identifier check, which was removed.
