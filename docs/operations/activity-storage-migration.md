---
title: Activity Archive Storage Targets and Migration
status: RC-07 implemented, merged in PR 83
issue: https://github.com/ygtdmr/rolvya/issues/51
---

# Activity archive storage targets and migration (RC-07)

Implements, for the [activity archive](../development/activity-archive.md), the storage-target and historical-migration parts of [ADR 0030](../decisions/0030-project-activity-audit-log.md) and the approved resumable, bounded-retry policy of 2026-10-22. The [state machine document](../architecture/storage-migration-state-machine.md) records which of its proposed details this implements.

## Owner decisions (2026-12-02)

- **The administrator allows, the project Owner chooses.** Targets are listed in the controller configuration. The Owner approves an exact proposal over HTTPS with the existing fresh-proof exact-action ceremony.
- **Two separate actions.** Choosing where *new* checkpoints are written moves no history. Copying history is a separately approved migration of an exact manifest. Reads switch to the new target only after the migration is completed and verified.
- **Declared exposure is reserved.** Each storage adapter declares the most one write may cost. Every attempt reserves it in the project ledger first. If the project budget or the migration's approved ceiling cannot cover it, the migration pauses.
- **A host command copies.** `migrate-activity` runs when an administrator schedules it. The web service never copies.

## Configuration

```json
"activity": {
  "archive": "/srv/…", "checkpoints": "/srv/…", "public_key": "/etc/…", "public_key_sha256": "…",
  "targets": [{"id": "secondary", "archive": "/srv/…", "checkpoints": "/srv/…"}]
}
```

`primary` is the pair of directories above `targets`. A target `id` is 1–32 lowercase letters, digits or hyphens and starts with a letter. At most eight more targets are allowed. Every directory is private and separate from every other configured directory. Listing a target copies nothing. Removing it from the list makes migrations to it stop as `blocked` (`target_not_allowed`), and the archive no longer reads it. There is no fallback to another target.

## Owner HTTPS

| Request | Effect |
| --- | --- |
| `GET …/projects/{project}/activity-storage` | Allowed targets, the write target, the home of history, and the last 20 migrations with state, reason, verified objects, next eligible attempt, ceiling and reservation. Owner only. |
| `POST …/activity-storage/prepare` with `{"request":{"kind":"target","target":"…"},"confirm":true}` | Stages a choice of write target. |
| `POST …/activity-storage/prepare` with `{"request":{"kind":"migration","target":"…"},"confirm":true}` | Reads the verified history and stages its manifest: source, SHA-256, object count, bytes and ceiling. |
| `POST …/activity-storage/prepare` with `{"request":{"kind":"cancel","migration":"…"},"confirm":true}` | Stages cancellation of the unfinished migration. |
| `POST …/activity-storage` | The exact-action ceremony (`prepare`, `password`, `execute`) for a staged proposal. |
| `GET …/activity-storage/{action}` | Status of that Owner action. |

A staged proposal expires after 10 minutes and is applied once. An Editor, Viewer or worker cannot stage, approve or read any of these. A target that is not allowed, already in use, or a second unfinished migration is refused. A blocked migration holds the project until the Owner cancels it. There is no panel view yet.

## Host command

```bash
rolvya-controller migrate-activity CONFIG    # JSON report; non-zero exit while a migration is blocked
```

It takes the same lock as `archive-activity`. For each unfinished migration it:

1. Takes the next run generation. An older run can then record nothing.
2. Closes any attempt that a crash interrupted: its reservation is settled at the full declared bound, because an unknown charge is never assumed to be zero.
3. Checks that the approving Owner still holds the role, that the target is still allowed and that the stored manifest still has its approved digest.
4. For each object not yet verified, in order: refuses a fifth attempt, waits until the attempt is eligible, reserves the exposure and counts the attempt in one transaction, and then transfers:
   - the destination is read first. Identical content is accepted without writing; different content blocks the migration;
   - otherwise the source is read, checked against the manifest, written once and read back.
5. Reads every object back from the target alone and verifies the whole signed checkpoint chain there. A missing object is copied again. Only then is the migration recorded `completed_verified`, and the target becomes the home that reads use first.

It refuses to run (`RecoveryRequired`) while a restore is unreconciled.

## Retries

Four attempts per object in total. After a transient failure the next attempt is eligible after 5, 10 and then 20 seconds, plus a random 0 to one fifth of that wait. A wait that the provider requires is a floor. The host command waits for at most one minute; a longer wait ends the run as `paused_retryable`, and the next scheduled run continues. A failure of the fourth attempt ends as `blocked` (`retry_exhausted`). The attempt count survives restarts and cannot be reset or skipped: migration 0028 enforces it.

| Failure | Result |
| --- | --- |
| Storage error or provider throttling | Retried within the four attempts |
| Destination holds different content | `blocked`, `destination_mismatch`; no retry |
| Source missing or different from the manifest | `blocked`, `source_missing` or `source_changed`; no retry |
| Signed chain does not verify at the target | `blocked`, `checkpoint_unverified` |
| Project budget or migration ceiling insufficient | `paused_budget`; continues after an Owner increase |
| Approving Owner lost the role | `blocked`, `owner_authority` |
| Target no longer allowed | `blocked`, `target_not_allowed` |

## What is never done

- Nothing is deleted or overwritten, in the source or the target. Completion is not a deletion grant; source cleanup is not implemented.
- History in the source is never changed, so a backup restored to an earlier state still reads it.

## Interaction with backups and restore

Migration state is in SQLite and is part of every backup. A database restored to before a completed migration reads from the earlier home again; the copies at the target stay and are harmless. A new migration accepts them as already present without writing them again.

## Limits

- Only the local directory adapter exists. It declares zero cost and is not an independent trust root. Paid and independently protected targets, and their real billing evidence, are not implemented.
- A reservation is settled at its declared bound, not from a provider invoice.
- The order of reads after a completed migration affects availability only: every object is checked by digest and signature.
- Verification reads at completion are not counted as attempts. A failing read ends the run as `paused_retryable` (`verification_unavailable`).
- The host command runs as the service user. Separation is by procedure, not by operating-system identity.

## Evidence

`operations::tests::migration` (16 tests, one of them a child entry point): Owner-only approval and refusals, a write-target choice that moves no history, the 5/10/20-second schedule with a provider floor and bounded jitter, exhausted attempts including an interrupted fourth one, budget and ceiling pauses with resume, altered source and destination, withdrawn target and Owner, a stale run after a takeover, a lost object copied again, an object altered at the target before completion, a restore hold, configuration, and SIGKILL at four boundaries of the host command. `v27_activity_storage_upgrade_preserves_checkpoints_and_rolls_back_failed_schema` covers migration 0028. The installed offline journey stage `activity-history-migrated-by-owner-approval` runs it over HTTPS and the host command.
