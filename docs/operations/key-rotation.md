---
title: Controller Key Rotation
status: RC-08 implemented, merged in PR 81; no human security review recorded
issue: https://github.com/ygtdmr/rolvya/issues/52
---

# Controller key rotation (RC-08)

Implements staged rotation of the key-encryption key (KEK) under [ADR 0044](../decisions/0044-encrypted-sqlite-secret-storage.md), [0045](../decisions/0045-automatic-local-master-key-unlock.md), [0046](../decisions/0046-off-host-encrypted-master-key-recovery.md) and [0047](../decisions/0047-secret-broker-xchacha20-key-hierarchy.md).

## Owner decisions (2026-11-30)

- **Only the KEK rotates.** Version 1 stays on the host as the HMAC integrity root and as the content origin of every envelope.
- **Wrapped data keys are replaced in place**, in one transaction.
- **A verified recovery kit is required before activation.**
- **Host commands with the same prepare and SHA-256 confirmation as first setup.** No HTTP endpoint and no separate signature.

## What rotation does and does not do

It gives every data key a new wrapping key, so a copy of the new database cannot be opened with an older KEK that leaked.

It does **not**:

- revoke a provider API key, CLI session or any other upstream credential. Revoke those at the provider;
- change the data keys or re-encrypt content. A data key that already leaked still opens its record;
- protect older backups, which stay readable with the older key by design;
- cure a leak of version 1 for integrity. Version 1 remains the HMAC root, so an attacker who has it **and** can write to the database could still forge authenticated records;
- protect against a fully compromised controller host, which holds every retained key file.

## Design

| Piece | Location |
| --- | --- |
| Key loading, file format | `controller_keys.rs`, `custody.rs` |
| Moving every wrapped data key | `controller_keys/rewrap.rs` and its four record stores |
| Approved steps | `controller_keys/operations/rotation.rs` |
| Recovery kit format 2 | `controller_keys/operations/recovery.rs` |
| Versions, guards | migration 0027, `controller_kek_versions` |

Version 1 keeps the file `controller.kek`. Version *n* has its own file `controller.kek.v<n>` in the same protected directory. No key file is ever replaced or deleted by the controller.

Four kinds of record hold a wrapped data key: Broker secret versions, TOTP factors, protected AWS bootstrap proofs and protected verifier copies. All rows move, including revoked, superseded and consumed ones. Content, its nonce, its associated data and every stored MAC are unchanged; each record is opened before and after.

| Step | Durable state before the next step | Authoritative key |
| --- | --- | --- |
| `stage` | row `pending`, then key file, then row `staged` | older |
| `export-kit` | kit read back, its digest stored on the staged row | older |
| `activate` | one SQLite transaction: states, all data keys, audit event | newer after commit |

A process kill at any point leaves one valid key and every record readable. An interrupted `stage` resumes with a new approval: an unpublished temporary file is discarded, a published file is adopted. After `activate`, the write-ahead log is truncated and `secure_delete` overwrites freed pages, so the live database keeps no older wrapped key. `log_truncated: false` in the receipt means another process still had the database open; stop it and restart the controller.

Database guards (migration 0027):

- a version becomes `active` only with a stored kit digest; one version is active and at most one rotation is open;
- the immutability triggers allow one forward step of the wrapping columns to the active version, and nothing else. Once a row is at the active version, it cannot change again;
- a record wrapped under any other version cannot be inserted. A process that still holds the older key therefore fails closed: it cannot read moved records or add new ones.

Limits: versions 2 to 256, at most 65,536 wrapped records per rotation.

## Procedure

Stop the service first. Each approval is valid for ten minutes, works once, and is void if the rotation state changed in between.

```sh
rolvya-controller prepare-key-rotation CONFIG stage      # prints id and sha256
rolvya-controller rotate-key CONFIG < approval.json      # {"request":"ID","sha256":"SHA256"}
rolvya-controller export-kit CONFIG NEW_KIT_PATH < RECOVERY_SECRET_FILE
rolvya-controller prepare-key-rotation CONFIG activate
rolvya-controller rotate-key CONFIG < approval.json
```

Move the kit off the host and keep the recovery secret separately **before** activation. The command proves that the kit was written and can be read back; it cannot prove where it is stored.

Then start the service. Normal start needs no approval and no recovery secret. Take a new backup: its manifest names the key version that a kit must hold.

`prepare-key-rotation CONFIG abandon` gives up a staged key that wraps nothing, for example if its file was lost. Its number is not used again.

## Recovery

A kit holds version 1 and every staged, active and retired version. `recover-key` installs the versions that the restored database names:

| Backup from | Kit | Result |
| --- | --- | --- |
| before a rotation | any kit of that installation | restores with the older key |
| after a rotation | a kit made at or after its `stage` | restores with the newer key |
| after a rotation | an older kit | refused before any key file is written |

Kits in the earlier format (version 1 only) stay readable. If an older backup is restored and rotated again, its new version has the same number but a different key identifier; kits of the two histories are not interchangeable and are refused.

Keep kits and backups together by key version. If a retired key file is missing or damaged, `export-kit` fails, because the new kit would silently lose older backups.

A backup from an earlier schema, for example one taken before migration 0027, restores with the current controller ([#91](https://github.com/ygtdmr/rolvya/issues/91)). `restore-db` migrates it forward before activation; see [controller installation](controller-installation.md). The matching kit is still required. A backup from a newer controller is refused: downgrade restores are not supported.

## Evidence

`controller_keys/operations/tests/rotation.rs` runs against real SQLite, protected files and killed child processes: eighteen rotation boundaries, three recovery boundaries, approvals, kit matching, guards, older processes, damaged records and files, and a search of every file outside custody for key material. TOTP, AWS proof and verifier copies are covered in their own suites. The installed offline journey rotates a key and restores an earlier backup through host commands only.

Not established: independent off-host custody, an operator drill, power-loss behaviour, and the human security review.

Related: [controller installation](controller-installation.md), [backup and recovery](backup-recovery.md), [secrets](secrets.md).
