# ADR 0056 — Releasing a restore hold

Status: **Proposed**; approved by the Owner's merge of its pull request
Date: 2026-12-29
Owner instruction: The Owner chose these rules on 2026-12-29: a project Owner releases the hold in the panel after entering the password again; unfinished work, uncertain spending or unconfirmed GitHub writes refuse the release with the reason; who released it, when and on what evidence is recorded permanently. The scope per project and the details below were chosen during implementation.

## Context

`restore-db` records a permanent hold ([ADR 0015](0015-backup-recovery.md), [ADR 0046](0046-off-host-encrypted-master-key-recovery.md)). While it exists, the controller admits no work, reserves no budget, gives workers no authority and signs nothing for GitHub. A backup is older than reality: work may have been started, money spent or a branch written after it. Until now nothing could end the hold, so a restored controller could only be read.

## Decision

1. **The hold is released per project, by an Owner of that project.** Owner is a project role ([ADR 0024](0024-project-human-roles.md)), so one Owner's decision never covers another project. No host command, option or configuration releases a hold.
2. **The release is an exact action with a fresh proof**, like a budget increase: prepare, password (and the enrolled second factor), then commit. The proof covers one digest of the current reconciliation.
3. **Rolvya refuses while its own records leave anything open** and shows which of these:
   - *work*: an admitted attempt, or a dispatch that is not finished;
   - *cloud*: a cloud task not confirmed as stopped, read from the authenticated launch journal;
   - *spending*: a cost record that is not final;
   - *GitHub*: a branch or pull request write that was prepared, sent or unknown and not confirmed. A prepared write counts, because it may have been sent after the backup.
4. **The Owner states what Rolvya cannot check**: that nothing was started, spent or written for this project after the backup that is missing in it. The panel shows the time of the backup and of the restore for this. The statement is part of the recorded evidence. It is not independent proof.
5. **The hold row stays.** Forward migration 0034 adds append-only releases with the Owner, the time, the consumed action, the evidence and its digest. SQLite itself refuses a release without a proven matching action, and one while an attempt is admitted.
6. **A later restore holds again.** Every restore has a new ID. A project is free only when every hold has a release for it. One release covers all holds that the reviewed evidence names.
7. **Any change invalidates a prepared release**: another restore, or a new financial, scheduling, worker, cloud or GitHub record.
8. **A release starts nothing and approves nothing.** Budgets, plan approval, provider consent and every other gate stay as they were. `readiness` reports `external_reconciliation_required` until every project is released.

## Consequences

- An open GitHub write cannot be cleared under the hold, because reading GitHub also needs a signed token. The same is true for cloud tasks and costs whose evidence can only come from outside. Such a project stays held. A read-only external check under the hold needs its own decision; today the production planner, workers and publication are closed, so no installation can have such records.
- An archive copy job of a held project waits. Jobs of other projects continue.
- A project created after the restore is held too, until its Owner releases it.
- A separate coding recovery hold of a project is not affected.
- Somebody who can write the database file could also remove the hold itself. This was so before; the release adds no protection against a controller takeover.

Related: [installation guide](../operations/controller-installation.md#separate-emergency-kit-and-isolated-restore), [backup and recovery](../operations/backup-recovery.md), [#56](https://github.com/ygtdmr/rolvya/issues/56).
