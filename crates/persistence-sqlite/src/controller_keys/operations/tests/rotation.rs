use super::super::super::{encode, rewrap, secret_broker};
use super::super::rotation::switch;
use super::*;
use crate::{BeginImmediate as _, PrincipalId, ProjectId};
use secret_broker::{
    AccountId, ConnectionId, ConnectionScope, ProviderId, ProviderMode, RecordId, RecordScope,
    SecretPurpose, SecretValue,
};
use std::{
    io::{BufRead, BufReader, Read, Write},
    process::{Command, Stdio},
    time::Duration,
};

const KIT_SECRET: [u8; 32] = [0x57; 32];
const SECRETS: i64 = 3;

/// Publishes, stages and activates the next key without the host approval steps.
/// For fixtures of other modules that hold records this module cannot create.
pub(in crate::controller_keys) async fn rotate_fixture(bootstrap: &ControllerBootstrap) -> u64 {
    let key = bootstrap.load_existing().await.unwrap();
    let pool = &bootstrap.store.pool;
    let version = key.wrapping().key_version as i64 + 1;
    let mut metadata = key.metadata.clone();
    metadata.key_version = version as u64;
    let mut material = Zeroizing::new([0; 32]);
    getrandom::fill(&mut *material).unwrap();
    getrandom::fill(&mut metadata.key.0).unwrap();
    use hmac::Mac;
    let verifier = super::super::super::verifier(&metadata, &material)
        .unwrap()
        .finalize()
        .into_bytes();
    bootstrap
        .directory
        .publish(
            version as u64,
            &super::super::super::encode_parts(&metadata, &material),
            |_| Ok(()),
        )
        .unwrap();
    sqlx::query("INSERT INTO controller_kek_versions(key_version,state) VALUES(?,'pending')")
        .bind(version)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE controller_kek_versions SET state='staged',key_id=?,verifier=? WHERE key_version=?",
    )
    .bind(metadata.key.0.as_slice())
    .bind(verifier.as_slice())
    .bind(version)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query("UPDATE controller_kek_versions SET kit_sha256=zeroblob(32) WHERE key_version=?")
        .bind(version)
        .execute(pool)
        .await
        .unwrap();
    let guarded = guards(bootstrap, version).await;
    let mut tx = pool.begin_immediate().await.unwrap();
    let (_, moved) = switch(&mut tx, bootstrap, &key, version).await.unwrap();
    tx.commit().await.unwrap();
    let key = bootstrap.load_existing().await.unwrap();
    assert_eq!(key.wrapping().key_version, version as u64);
    let mut c = pool.acquire().await.unwrap();
    assert_eq!(rewrap::all(&mut c, &key, None).await.unwrap(), moved);
    assert_eq!(guarded, moved);
    moved
}
/// With the staged key active but nothing moved yet, every column that is not part of
/// the wrapping must stay immutable even in an otherwise valid move. Rolled back.
async fn guards(bootstrap: &ControllerBootstrap, version: i64) -> u64 {
    let mut tx = bootstrap.store.pool.begin_immediate().await.unwrap();
    for sql in [
        "UPDATE controller_kek_versions SET state='retired' WHERE state='active'",
        "UPDATE controller_kek_versions SET state='active' WHERE state='staged'",
    ] {
        sqlx::query(sql).execute(&mut *tx).await.unwrap();
    }
    let id = format!("(SELECT key_id FROM controller_kek_versions WHERE key_version={version})");
    let mut moved = 0;
    for (table, number, name, wrapped) in [
        (
            "secret_versions",
            "wrap_key_version",
            Some("wrap_key_id"),
            "wrapped_dek",
        ),
        (
            "human_factors",
            "key_version",
            Some("key_id"),
            "wrapped_dek",
        ),
        (
            "aws_protected_challenges",
            "key_version",
            Some("key_id"),
            "wrapped_dek",
        ),
        (
            "aws_verifier_bootstrap",
            "wrap_key_version",
            None,
            "wrapped",
        ),
    ] {
        let mut step = format!(
            "UPDATE {table} SET {number}={version},wrap_nonce=randomblob(24),{wrapped}=randomblob(48)"
        );
        let foreign = name.map(|name| format!("{step},{name}=randomblob(16)"));
        if let Some(name) = name {
            step += &format!(",{name}={id}");
        }
        let count: i64 =
            sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT count(*) FROM {table}")))
                .fetch_one(&mut *tx)
                .await
                .unwrap();
        if count == 0 {
            continue;
        }
        // A process with the older key cannot add a record under it.
        let error = sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO {table} SELECT * FROM {table} ORDER BY rowid LIMIT 1"
        )))
        .execute(&mut *tx)
        .await
        .unwrap_err()
        .to_string();
        assert!(error.contains("stale wrapping key"), "{table}: {error}");
        let columns: Vec<(String, String)> =
            sqlx::query_as("SELECT name,type FROM pragma_table_info(?)")
                .bind(table)
                .fetch_all(&mut *tx)
                .await
                .unwrap();
        for (column, kind) in columns {
            if [Some(number), name, Some("wrap_nonce"), Some(wrapped)]
                .contains(&Some(column.as_str()))
            {
                continue;
            }
            let change = match kind.as_str() {
                "INTEGER" => format!("coalesce({column},0)+1"),
                "TEXT" => format!("coalesce({column},'')||'x'"),
                _ => format!("randomblob(length({column}))"),
            };
            let error = sqlx::query(sqlx::AssertSqlSafe(format!("{step},{column}={change}")))
                .execute(&mut *tx)
                .await
                .unwrap_err()
                .to_string();
            assert!(
                [
                    "immutable encrypted version",
                    "invalid factor transition",
                    "AWS proof lifecycle rejected",
                    "immutable verifier custody",
                ]
                .iter()
                .any(|m| error.contains(m)),
                "{table}.{column}: {error}"
            );
        }
        // The right number with another key identifier.
        if let Some(foreign) = foreign {
            assert!(
                sqlx::query(sqlx::AssertSqlSafe(foreign.as_str()))
                    .execute(&mut *tx)
                    .await
                    .is_err()
            );
        }
        // The same move without the extra change is what a rotation does.
        let done = sqlx::query(sqlx::AssertSqlSafe(step.as_str()))
            .execute(&mut *tx)
            .await
            .unwrap();
        assert_eq!(done.rows_affected(), count as u64);
        assert!(
            sqlx::query(sqlx::AssertSqlSafe(step.as_str()))
                .execute(&mut *tx)
                .await
                .is_err()
        );
        moved += done.rows_affected();
    }
    tx.rollback().await.unwrap();
    moved
}

fn scope(n: i64) -> RecordScope {
    RecordScope {
        connection: ConnectionScope {
            project: ProjectId::new("rotation").unwrap(),
            connection: ConnectionId::new(format!("connection-{n}")).unwrap(),
            account: AccountId::new(format!("account-{n}")).unwrap(),
            provider: ProviderId::new("synthetic").unwrap(),
            mode: ProviderMode::ApiKey,
        },
        record: RecordId::new("record").unwrap(),
        purpose: SecretPurpose::new("model-access").unwrap(),
    }
}
/// Three Broker records; the last connection is revoked and must move too.
async fn secrets(f: &Fixture) {
    f.op.store
        .create_project(
            &ProjectId::new("rotation").unwrap(),
            &PrincipalId::new("owner").unwrap(),
        )
        .await
        .unwrap();
    for n in 0..SECRETS {
        add(&f.op, n).await.unwrap();
    }
    sqlx::query("UPDATE secret_connections SET state='revoked',revision=2 WHERE connection_id=?")
        .bind(format!("connection-{}", SECRETS - 1))
        .execute(&f.op.store.pool)
        .await
        .unwrap();
}
async fn add(op: &HostOperator, n: i64) -> Result<(), secret_broker::BrokerError> {
    let key = op.bootstrap.load_existing().await.unwrap();
    let mut tx = op.store.pool.begin_immediate().await.unwrap();
    secret_broker::fixture_record(
        &mut tx,
        &key,
        &scope(n),
        &SecretValue::new(format!("synthetic-rotation-secret-{n}").into_bytes()).unwrap(),
    )
    .await?;
    tx.commit().await.unwrap();
    Ok(())
}
async fn run(op: &HostOperator, step: RotationStep) -> Result<RotationReceipt, OperationError> {
    let r = op.prepare_key_rotation(step).await?;
    op.rotate_key(&r.id, &r.sha256).await
}
fn kit(f: &Fixture, name: &str) -> std::path::PathBuf {
    f.root.path().join("kit").join(name)
}
async fn rotate(f: &Fixture, name: &str) -> RotationReceipt {
    run(&f.op, RotationStep::Stage).await.unwrap();
    f.op.export_recovery_kit(&kit(f, name), &KIT_SECRET)
        .await
        .unwrap();
    run(&f.op, RotationStep::Activate).await.unwrap()
}
async fn ready() -> Fixture {
    let f = Fixture::new().await;
    f.initialize().await;
    secrets(&f).await;
    f
}
/// Version of the key that wraps, and how many records open under it.
async fn opened(op: &HostOperator) -> (u64, u64) {
    let key = op.bootstrap.load_existing().await.unwrap();
    let mut c = op.store.pool.acquire().await.unwrap();
    (
        key.wrapping().key_version,
        rewrap::all(&mut c, &key, None).await.unwrap(),
    )
}
async fn rows(op: &HostOperator) -> Vec<(i64, Vec<u8>, Vec<u8>, Vec<u8>, i64)> {
    sqlx::query_as("SELECT wrap_key_version,wrapped_dek,ciphertext,data_nonce,origin_key_version FROM secret_versions ORDER BY connection_id")
        .fetch_all(&op.store.pool)
        .await
        .unwrap()
}
fn key_file(c: &DeploymentConfig, version: u64) -> std::path::PathBuf {
    c.custody.join(if version == 1 {
        "controller.kek".to_owned()
    } else {
        format!("controller.kek.v{version}")
    })
}
fn every_file(root: &Path, out: &mut Vec<(std::path::PathBuf, Vec<u8>)>) {
    for e in std::fs::read_dir(root).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            every_file(&p, out);
        } else {
            out.push((p.clone(), std::fs::read(&p).unwrap()));
        }
    }
}
fn contains(bytes: &[u8], needle: &[u8]) -> bool {
    bytes.windows(needle.len()).any(|w| w == needle)
}

#[tokio::test]
async fn rotation_moves_every_data_key_and_retains_every_key_version() {
    let f = ready().await;
    let first = std::fs::read(key_file(&f.config, 1)).unwrap();
    let before = rows(&f.op).await;
    let receipt = rotate(&f, "two.rvkit").await;
    assert_eq!(
        (
            receipt.key_version,
            receipt.rewrapped,
            receipt.log_truncated
        ),
        (2, SECRETS as u64, true)
    );
    let after = rows(&f.op).await;
    for (old, new) in before.iter().zip(&after) {
        assert_eq!((old.0, new.0), (1, 2));
        assert_ne!(old.1, new.1);
        // Content, its nonce and its origin are untouched.
        assert_eq!((&old.2, &old.3, old.4), (&new.2, &new.3, new.4));
    }
    assert_eq!(opened(&f.op).await, (2, SECRETS as u64));
    // New records use the new key; a second rotation moves old and new alike.
    add(&f.op, SECRETS).await.unwrap();
    assert_eq!(rows(&f.op).await.last().unwrap().0, 2);
    let second = std::fs::read(key_file(&f.config, 2)).unwrap();
    assert_eq!(
        rotate(&f, "three.rvkit").await.rewrapped,
        SECRETS as u64 + 1
    );
    assert_eq!(opened(&f.op).await, (3, SECRETS as u64 + 1));
    assert_eq!(std::fs::read(key_file(&f.config, 1)).unwrap(), first);
    assert_eq!(std::fs::read(key_file(&f.config, 2)).unwrap(), second);
    let states: Vec<(i64, String)> = sqlx::query_as(
        "SELECT key_version,state FROM controller_kek_versions ORDER BY key_version",
    )
    .fetch_all(&f.op.store.pool)
    .await
    .unwrap();
    assert_eq!(
        states,
        [(2, "retired".to_owned()), (3, "active".to_owned())]
    );
    // Ordinary restart: no approval, no recovery secret.
    f.op.store.check_integrity().await.unwrap();
    f.op.close().await;
    let reopened = HostOperator::open_existing(f.config.clone()).await.unwrap();
    assert_eq!(opened(&reopened).await, (3, SECRETS as u64 + 1));
    assert_eq!(reopened.state().await.unwrap(), "Initialized");
    reopened.close().await;
}
#[tokio::test]
async fn no_key_material_or_older_wrapped_key_remains_outside_custody() {
    let f = ready().await;
    f.enroll().await;
    let old: Vec<Vec<u8>> = rows(&f.op).await.into_iter().map(|r| r.1).collect();
    let receipt = rotate(&f, "leak.rvkit").await;
    let report = format!(
        "{receipt:?}{}{:?}",
        serde_json::to_string(&receipt).unwrap(),
        f.op.bootstrap.load_existing().await.unwrap()
    );
    let materials: Vec<Vec<u8>> = [1, 2]
        .map(|v| std::fs::read(key_file(&f.config, v)).unwrap()[52..].to_vec())
        .into();
    let mut files = Vec::new();
    every_file(f.root.path(), &mut files);
    assert!(
        files
            .iter()
            .any(|(p, _)| p.ends_with("data/controller.sqlite"))
    );
    for (path, bytes) in &files {
        let custody = path.starts_with(&f.config.custody);
        for m in &materials {
            let digest = hex(m);
            assert!(custody || !contains(bytes, m), "{}", path.display());
            assert!(!contains(bytes, digest.as_bytes()), "{}", path.display());
            assert!(!report.contains(&digest));
        }
        // The whole database file, including free space, and its log.
        for w in &old {
            assert!(!contains(bytes, w), "{}", path.display());
        }
    }
    let names: Vec<_> = std::fs::read_dir(&f.config.custody)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(names.len(), 2, "{names:?}");
}
#[tokio::test]
async fn activation_requires_a_verified_kit_that_holds_the_staged_key() {
    let f = ready().await;
    assert!(
        f.op.prepare_key_rotation(RotationStep::Activate)
            .await
            .is_err()
    );
    f.op.export_recovery_kit(&kit(&f, "early.rvkit"), &KIT_SECRET)
        .await
        .unwrap();
    run(&f.op, RotationStep::Stage).await.unwrap();
    // A kit from before the stage does not count.
    assert_eq!(
        run(&f.op, RotationStep::Activate).await.unwrap_err(),
        OperationError::Conflict
    );
    assert!(
        sqlx::query("UPDATE controller_kek_versions SET state='active' WHERE key_version=2")
            .execute(&f.op.store.pool)
            .await
            .is_err()
    );
    // Neither the staged key nor the backup key may protect its own kit.
    let staged = std::fs::read(key_file(&f.config, 2)).unwrap()[52..].to_vec();
    let backup = files::private_file(&f.config.backup_key, 32).unwrap();
    for secret in [&staged[..], &backup[..]] {
        assert_eq!(
            f.op.export_recovery_kit(&kit(&f, "reuse.rvkit"), secret)
                .await,
            Err(OperationError::Unauthorized)
        );
    }
    assert!(!kit(&f, "reuse.rvkit").exists());
    assert_eq!(opened(&f.op).await, (1, SECRETS as u64));
    f.op.export_recovery_kit(&kit(&f, "staged.rvkit"), &KIT_SECRET)
        .await
        .unwrap();
    run(&f.op, RotationStep::Activate).await.unwrap();
    assert_eq!(opened(&f.op).await, (2, SECRETS as u64));
}
#[tokio::test]
async fn an_approval_is_exact_one_use_and_void_after_any_state_change() {
    let f = ready().await;
    let r =
        f.op.prepare_key_rotation(RotationStep::Stage)
            .await
            .unwrap();
    assert_eq!(
        f.op.rotate_key(&r.id, &"00".repeat(32)).await.unwrap_err(),
        OperationError::Unauthorized
    );
    let unused =
        f.op.prepare_key_rotation(RotationStep::Stage)
            .await
            .unwrap();
    f.op.rotate_key(&r.id, &r.sha256).await.unwrap();
    for used in [&r, &unused] {
        assert!(f.op.rotate_key(&used.id, &used.sha256).await.is_err());
    }
    f.op.export_recovery_kit(&kit(&f, "a.rvkit"), &KIT_SECRET)
        .await
        .unwrap();
    let stale =
        f.op.prepare_key_rotation(RotationStep::Activate)
            .await
            .unwrap();
    // Another kit replaces the approved one.
    f.op.export_recovery_kit(&kit(&f, "b.rvkit"), &KIT_SECRET)
        .await
        .unwrap();
    assert_eq!(
        f.op.rotate_key(&stale.id, &stale.sha256).await.unwrap_err(),
        OperationError::Unauthorized
    );
    // A request of another kind, and an expired one.
    let other =
        f.op.prepare_enrollment(
            &EnrollmentSpec {
                email: "owner@example.test".into(),
                methods: vec!["password".into()],
                email_login: false,
            },
            Some(
                &super::super::super::human_auth::Password::new(
                    b"offline-unique-human-password".to_vec(),
                )
                .unwrap(),
            ),
        )
        .await
        .unwrap();
    assert_eq!(
        f.op.rotate_key(&other.id, &other.sha256).await.unwrap_err(),
        OperationError::Unauthorized
    );
    let mut expired =
        f.op.prepare_key_rotation(RotationStep::Activate)
            .await
            .unwrap();
    let key = f.op.bootstrap.load_existing().await.unwrap();
    expired.id = random_id().unwrap();
    expired.created_at -= 601;
    expired.expires_at -= 601;
    expired.sha256 = String::new();
    let tag = key.coding_record_seal(b"ops/operator-request", &canonical(&expired).unwrap());
    sqlx::query("INSERT INTO controller_operator_requests VALUES(?,?,?,?,?,?,?)")
        .bind(&expired.id)
        .bind(&expired.kind)
        .bind(String::from_utf8(canonical(&expired.payload).unwrap()).unwrap())
        .bind(tag.as_slice())
        .bind(i64::from(f.config.service_uid))
        .bind(expired.created_at)
        .bind(expired.expires_at)
        .execute(&f.op.store.pool)
        .await
        .unwrap();
    assert_eq!(
        f.op.rotate_key(&expired.id, &hex(&tag)).await.unwrap_err(),
        OperationError::Unauthorized
    );
    assert_eq!(opened(&f.op).await, (1, SECRETS as u64));
    // Custody in use elsewhere: refused without consuming the approval.
    let last =
        f.op.prepare_key_rotation(RotationStep::Activate)
            .await
            .unwrap();
    let directory = f.op.bootstrap.directory.reopen().unwrap();
    let lock = directory.lock().unwrap();
    assert_eq!(
        f.op.rotate_key(&last.id, &last.sha256).await.unwrap_err(),
        OperationError::Conflict
    );
    drop(lock);
    // Two simultaneous runs of one approval: at most one takes effect.
    let (a, b) = tokio::join!(
        f.op.rotate_key(&last.id, &last.sha256),
        f.op.rotate_key(&last.id, &last.sha256)
    );
    assert_eq!(usize::from(a.is_ok()) + usize::from(b.is_ok()), 1);
    assert_eq!(opened(&f.op).await, (2, SECRETS as u64));
}
#[tokio::test]
async fn a_process_with_the_older_key_fails_closed_after_activation() {
    let f = ready().await;
    let stale = f.op.bootstrap.load_existing().await.unwrap();
    rotate(&f, "stale.rvkit").await;
    let mut c = f.op.store.pool.acquire().await.unwrap();
    assert!(rewrap::all(&mut c, &stale, None).await.is_err());
    drop(c);
    let mut tx = f.op.store.pool.begin_immediate().await.unwrap();
    assert!(
        secret_broker::fixture_record(
            &mut tx,
            &stale,
            &scope(SECRETS),
            &SecretValue::new(b"never-stored".to_vec()).unwrap()
        )
        .await
        .is_err()
    );
    tx.rollback().await.unwrap();
    assert_eq!(opened(&f.op).await, (2, SECRETS as u64));
    add(&f.op, SECRETS).await.unwrap();
}
#[tokio::test]
async fn a_failed_activation_changes_nothing() {
    let f = ready().await;
    run(&f.op, RotationStep::Stage).await.unwrap();
    f.op.export_recovery_kit(&kit(&f, "tamper.rvkit"), &KIT_SECRET)
        .await
        .unwrap();
    let before = rows(&f.op).await;
    // Only the last record is damaged, so every earlier one was already moved.
    sqlx::query("DROP TRIGGER secret_version_no_update")
        .execute(&f.op.store.pool)
        .await
        .unwrap();
    let damage = async |value: &[u8]| {
        sqlx::query("UPDATE secret_versions SET ciphertext=? WHERE connection_id=?")
            .bind(value)
            .bind(format!("connection-{}", SECRETS - 1))
            .execute(&f.op.store.pool)
            .await
            .unwrap();
    };
    let original = before.last().unwrap().2.clone();
    let mut changed = original.clone();
    changed[0] ^= 1;
    damage(&changed).await;
    assert_eq!(
        run(&f.op, RotationStep::Activate).await.unwrap_err(),
        OperationError::Integrity
    );
    damage(&original).await;
    assert_eq!(rows(&f.op).await, before);
    assert_eq!(opened(&f.op).await, (1, SECRETS as u64));
    run(&f.op, RotationStep::Activate).await.unwrap();
    assert_eq!(opened(&f.op).await, (2, SECRETS as u64));
}
#[tokio::test]
async fn a_lost_staged_key_is_abandoned_and_never_blocks_the_active_one() {
    let f = ready().await;
    run(&f.op, RotationStep::Stage).await.unwrap();
    std::fs::remove_file(key_file(&f.config, 2)).unwrap();
    assert_eq!(opened(&f.op).await, (1, SECRETS as u64));
    assert_eq!(
        f.op.export_recovery_kit(&kit(&f, "lost.rvkit"), &KIT_SECRET)
            .await,
        Err(OperationError::RecoveryRequired)
    );
    assert!(
        f.op.prepare_key_rotation(RotationStep::Stage)
            .await
            .is_err()
    );
    run(&f.op, RotationStep::Abandon).await.unwrap();
    assert_eq!(rotate(&f, "next.rvkit").await.key_version, 3);
    assert!(
        f.op.prepare_key_rotation(RotationStep::Abandon)
            .await
            .is_err()
    );
    assert_eq!(opened(&f.op).await, (3, SECRETS as u64));
}
#[tokio::test]
async fn a_missing_replaced_or_unsafe_active_key_blocks_without_regeneration() {
    let f = ready().await;
    rotate(&f, "active.rvkit").await;
    let path = key_file(&f.config, 2);
    let good = std::fs::read(&path).unwrap();
    let first = std::fs::read(key_file(&f.config, 1)).unwrap();
    let mut flipped = good.clone();
    flipped[60] ^= 1;
    for bytes in [None, Some(&flipped), Some(&first)] {
        std::fs::remove_file(&path).unwrap();
        if let Some(b) = bytes {
            write_private(&path, b);
        }
        assert!(f.op.bootstrap.load_existing().await.is_err());
        assert!(f.op.state().await.is_err());
        assert!(
            f.op.prepare_key_rotation(RotationStep::Stage)
                .await
                .is_err()
        );
        assert_eq!(path.exists(), bytes.is_some());
        if bytes.is_none() {
            write_private(&path, &good);
        } else {
            std::fs::remove_file(&path).unwrap();
            write_private(&path, &good);
        }
    }
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
    assert!(f.op.bootstrap.load_existing().await.is_err());
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(opened(&f.op).await, (2, SECRETS as u64));
}
#[tokio::test]
async fn a_foreign_file_at_the_next_key_name_is_never_adopted_or_replaced() {
    let f = ready().await;
    let other = Fixture::new().await;
    other.initialize().await;
    run(&other.op, RotationStep::Stage).await.unwrap();
    let foreign = std::fs::read(key_file(&other.config, 2)).unwrap();
    write_private(&key_file(&f.config, 2), &foreign);
    assert_eq!(
        run(&f.op, RotationStep::Stage).await.unwrap_err(),
        OperationError::RecoveryRequired
    );
    assert_eq!(std::fs::read(key_file(&f.config, 2)).unwrap(), foreign);
    assert_eq!(opened(&f.op).await, (1, SECRETS as u64));
    run(&f.op, RotationStep::Abandon).await.unwrap();
    assert_eq!(rotate(&f, "own.rvkit").await.key_version, 3);
}
#[tokio::test]
async fn database_guards_allow_one_forward_step_of_the_wrapping_columns_only() {
    let f = ready().await;
    let pool = &f.op.store.pool;
    let denied = async |sql: &str| {
        assert!(
            sqlx::query(sqlx::AssertSqlSafe(sql))
                .execute(pool)
                .await
                .is_err(),
            "{sql}"
        );
    };
    let wrap = "wrap_key_version=2,wrap_key_id=(SELECT key_id FROM controller_kek_versions WHERE key_version=2),wrap_nonce=randomblob(24),wrapped_dek=randomblob(48)";
    denied("INSERT INTO controller_kek_versions(key_version,state) VALUES(3,'pending')").await;
    denied("INSERT INTO controller_kek_versions(key_version,state,key_id,verifier,kit_sha256) VALUES(2,'active',randomblob(16),randomblob(32),randomblob(32))").await;
    run(&f.op, RotationStep::Stage).await.unwrap();
    denied(&format!("UPDATE secret_versions SET {wrap}")).await;
    denied("UPDATE controller_kek_versions SET key_id=randomblob(16)").await;
    denied("UPDATE controller_kek_versions SET state='pending',key_id=NULL,verifier=NULL").await;
    denied("DELETE FROM controller_kek_versions").await;
    f.op.export_recovery_kit(&kit(&f, "guard.rvkit"), &KIT_SECRET)
        .await
        .unwrap();
    assert_eq!(guards(&f.op.bootstrap, 2).await, SECRETS as u64);
    run(&f.op, RotationStep::Activate).await.unwrap();
    denied(&format!("UPDATE secret_versions SET {wrap}")).await;
    denied("UPDATE secret_versions SET wrap_key_version=1").await;
    denied("DELETE FROM secret_versions").await;
    denied("UPDATE controller_kek_versions SET state='retired'").await;
    denied("UPDATE controller_kek_versions SET state='abandoned'").await;
    denied("DELETE FROM controller_kek_versions").await;
    assert_eq!(opened(&f.op).await, (2, SECRETS as u64));
}

/// Restores `backup` with `kit` into an empty host. Returns the wrapping version.
async fn restore(
    f: &Fixture,
    backup: &str,
    kit: &Path,
) -> Result<(u64, u64), (OperationError, Vec<String>)> {
    let (root, c) = f.restored_config().await;
    let source = FilesystemDestination::open(&f.config.backup_destination).unwrap();
    HostOperator::restore_database(&c, &source, backup)
        .await
        .unwrap();
    let target = root.path().join("kit/restore.rvkit");
    write_private(&target, &files::private_file(kit, 65536).unwrap());
    let op = HostOperator::open(c.clone()).await.unwrap();
    assert!(op.bootstrap.load_existing().await.is_err());
    assert!(
        op.recover_controller_key(&target, &[0x58; 32])
            .await
            .is_err()
    );
    if let Err(e) = op.recover_controller_key(&target, &KIT_SECRET).await {
        assert!(op.bootstrap.load_existing().await.is_err());
        let names = std::fs::read_dir(&c.custody)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        return Err((e, names));
    }
    let result = opened(&op).await;
    let mut tx = op.store.pool.begin().await.unwrap();
    assert!(
        !external_authority_available(
            &mut tx,
            &rolvya_domain::ids::ProjectId::new("project-a").unwrap()
        )
        .await
        .unwrap()
    );
    tx.commit().await.unwrap();
    op.store.check_integrity().await.unwrap();
    op.close().await;
    // Later restarts need neither the kit nor its secret.
    let again = HostOperator::open_existing(c).await.unwrap();
    assert_eq!(opened(&again).await, result);
    again.close().await;
    Ok(result)
}
#[tokio::test]
async fn backups_restore_across_rotations_with_every_matching_kit_and_no_other() {
    let f = ready().await;
    f.enroll().await;
    let old_kit = kit(&f, "one.rvkit");
    f.op.export_recovery_kit(&old_kit, &KIT_SECRET)
        .await
        .unwrap();
    let b1 = f.op.backup(BackupClass::Frequent).await.unwrap().id;
    run(&f.op, RotationStep::Stage).await.unwrap();
    let staged = f.op.backup(BackupClass::Frequent).await.unwrap().id;
    f.op.export_recovery_kit(&kit(&f, "two.rvkit"), &KIT_SECRET)
        .await
        .unwrap();
    run(&f.op, RotationStep::Activate).await.unwrap();
    let b2 = f.op.backup(BackupClass::Frequent).await.unwrap().id;
    add(&f.op, SECRETS).await.unwrap();
    rotate(&f, "three.rvkit").await;
    let b3 = f.op.backup(BackupClass::Frequent).await.unwrap().id;
    let n = SECRETS as u64;
    let (two, three) = (kit(&f, "two.rvkit"), kit(&f, "three.rvkit"));
    for (backup, kit, expected) in [
        // Taken before any rotation; restores with its own kit and with later ones.
        (&b1, &old_kit, (1, n)),
        (&b1, &two, (1, n)),
        (&b1, &three, (1, n)),
        // Taken between stage and activation; an older kit only lacks an unused key.
        (&staged, &old_kit, (1, n)),
        (&staged, &three, (1, n)),
        (&b2, &two, (2, n)),
        (&b2, &three, (2, n)),
        (&b3, &three, (3, n + 1)),
    ] {
        assert_eq!(restore(&f, backup, kit).await.unwrap(), expected);
    }
    // A kit that lacks the version the backup needs is refused before any write.
    for (backup, kit) in [(&b2, &old_kit), (&b3, &old_kit), (&b3, &two)] {
        assert_eq!(
            restore(&f, backup, kit).await.unwrap_err(),
            (OperationError::Integrity, Vec::new())
        );
    }
    // The manifest names the key version a kit must hold.
    let key = backup::BackupKey::load(&f.config.backup_key).unwrap();
    let source = FilesystemDestination::open(&f.config.backup_destination).unwrap();
    let mut versions = Vec::new();
    for id in [&b1, &staged, &b2, &b3] {
        versions.push(
            backup::decode(&key, &backup::stored(&source, id).await)
                .unwrap()
                .0
                .key_version,
        );
    }
    assert_eq!(versions, [1, 1, 2, 3]);
    // Same version numbers, another installation.
    let other = ready().await;
    rotate(&other, "foreign.rvkit").await;
    assert_eq!(
        restore(&f, &b2, &kit(&other, "foreign.rvkit"))
            .await
            .unwrap_err(),
        (OperationError::Integrity, Vec::new())
    );
}
#[tokio::test]
async fn a_restored_older_database_can_rotate_again_beside_the_abandoned_timeline() {
    let f = ready().await;
    f.enroll().await;
    let backup = f.op.backup(BackupClass::Frequent).await.unwrap().id;
    rotate(&f, "first.rvkit").await;
    let later = f.op.backup(BackupClass::Frequent).await.unwrap().id;
    let (root, c) = f.restored_config().await;
    let source = FilesystemDestination::open(&f.config.backup_destination).unwrap();
    HostOperator::restore_database(&c, &source, &backup)
        .await
        .unwrap();
    let target = root.path().join("kit/restore.rvkit");
    write_private(
        &target,
        &files::private_file(&kit(&f, "first.rvkit"), 65536).unwrap(),
    );
    let op = HostOperator::open(c.clone()).await.unwrap();
    op.recover_controller_key(&target, &KIT_SECRET)
        .await
        .unwrap();
    // The kit holds a version 2 that this database never used; it is not installed.
    assert!(!key_file(&c, 2).exists());
    run(&op, RotationStep::Stage).await.unwrap();
    let again = root.path().join("kit/second.rvkit");
    op.export_recovery_kit(&again, &KIT_SECRET).await.unwrap();
    run(&op, RotationStep::Activate).await.unwrap();
    assert_eq!(opened(&op).await, (2, SECRETS as u64));
    op.close().await;
    // Both kits hold a version 2, but not the same key.
    let copy = kit(&f, "second.rvkit");
    write_private(&copy, &files::private_file(&again, 65536).unwrap());
    assert_eq!(
        restore(&f, &later, &copy).await.unwrap_err(),
        (OperationError::Integrity, Vec::new())
    );
}
#[tokio::test]
async fn a_kit_written_before_rotation_existed_still_recovers() {
    let f = ready().await;
    f.enroll().await;
    let backup = f.op.backup(BackupClass::Frequent).await.unwrap().id;
    let key = f.op.bootstrap.load_existing().await.unwrap();
    // The exact published version 1 format.
    let metadata = canonical(&serde_json::json!({
        "version":1,"installation":key.coding_installation(),
        "key_id":hex(&key.metadata.key.0),"key_version":1,"created_at":now().unwrap()
    }))
    .unwrap();
    let mut plain = Zeroizing::new(Vec::new());
    plain.extend((metadata.len() as u32).to_be_bytes());
    plain.extend(&metadata);
    plain.extend(encode(&key).as_slice());
    let protect = backup::BackupKey::from_bytes(&KIT_SECRET).unwrap();
    let envelope = backup::seal(
        &protect,
        b"rolvya/emergency-kek-recovery/xchacha20poly1305/v1\0",
        &plain,
    )
    .unwrap();
    let path = kit(&f, "legacy.rvkit");
    write_private(&path, &envelope);
    assert_eq!(
        restore(&f, &backup, &path).await.unwrap(),
        (1, SECRETS as u64)
    );
    // Old content under the new domain, and new content under the old one, are refused.
    let confused = kit(&f, "confused.rvkit");
    write_private(
        &confused,
        &backup::seal(
            &protect,
            b"rolvya/emergency-kek-recovery/xchacha20poly1305/v2\0",
            &plain,
        )
        .unwrap(),
    );
    assert_eq!(
        restore(&f, &backup, &confused).await.unwrap_err(),
        (OperationError::Integrity, Vec::new())
    );
    let current = kit(&f, "current.rvkit");
    f.op.export_recovery_kit(&current, &KIT_SECRET)
        .await
        .unwrap();
    let mut bytes = files::private_file(&current, 65536).unwrap().to_vec();
    let n = bytes.len() - 20;
    bytes[n] ^= 1;
    let damaged = kit(&f, "damaged.rvkit");
    write_private(&damaged, &bytes);
    assert_eq!(
        restore(&f, &backup, &damaged).await.unwrap_err(),
        (OperationError::Integrity, Vec::new())
    );
}

#[tokio::test]
async fn rotation_crash_child() {
    let Some(config) = std::env::var_os("ROLVYA_ROTATION_CHILD_CONFIG") else {
        return;
    };
    let config = DeploymentConfig::load(Path::new(&config)).unwrap();
    let op = HostOperator::open(config.clone()).await.unwrap();
    match std::env::var("ROLVYA_ROTATION_CHILD_STEP")
        .unwrap()
        .as_str()
    {
        "stage" => drop(run(&op, RotationStep::Stage).await),
        "activate" => drop(run(&op, RotationStep::Activate).await),
        step => {
            let mut secret = Zeroizing::new([0; 32]);
            std::io::stdin().read_exact(&mut *secret).unwrap();
            let path = config
                .custody
                .parent()
                .unwrap()
                .join("kit/rotation-crash.rvkit");
            if step == "kit" {
                let _ = op.export_recovery_kit(&path, &*secret).await;
            } else {
                drop(op.recover_controller_key(&path, &*secret).await);
            }
        }
    }
    panic!("requested crash boundary was not reached");
}
fn kill_at(configuration: &Path, step: &str, stage: &str) {
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "controller_keys::operations::tests::rotation::rotation_crash_child",
            "--nocapture",
        ])
        .env("ROLVYA_ROTATION_CHILD_CONFIG", configuration)
        .env("ROLVYA_ROTATION_CHILD_STEP", step)
        .env("ROLVYA_OPS_TEST_STOP", stage)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(&KIT_SECRET).unwrap();
    let stdout = child.stdout.take().unwrap();
    let (send, receive) = std::sync::mpsc::channel();
    let barrier = format!("ops-barrier:{stage}");
    let reader = std::thread::spawn(move || {
        for l in BufReader::new(stdout).lines() {
            if l.unwrap() == barrier {
                let _ = send.send(());
                break;
            }
        }
    });
    let reached = receive.recv_timeout(Duration::from_secs(60));
    child.kill().unwrap();
    child.wait().unwrap();
    reader.join().unwrap();
    assert!(reached.is_ok(), "child did not reach {stage}");
}
fn configuration(c: &DeploymentConfig) -> std::path::PathBuf {
    let path = c.identity_verifier_key.parent().unwrap().join("crash.json");
    write_private(&path, &canonical(c).unwrap());
    path
}
#[tokio::test]
async fn sigkill_at_every_rotation_boundary_keeps_one_valid_key_and_every_secret() {
    let n = SECRETS as u64;
    for (step, stage) in [
        ("stage", "rotation-pending"),
        ("stage", "rotation-temporary"),
        ("stage", "rotation-written"),
        ("stage", "rotation-synced"),
        ("stage", "rotation-unpublished"),
        ("stage", "rotation-published"),
        ("stage", "rotation-stage-before-commit"),
        ("stage", "rotation-stage-after-commit"),
        ("kit", "kit-intent"),
        ("kit", "kit-published"),
        ("kit", "kit-before-commit"),
        ("activate", "rotation-switched"),
        ("activate", "rotation-broker"),
        ("activate", "rotation-factors"),
        ("activate", "rotation-challenges"),
        ("activate", "rotation-verifiers"),
        ("activate", "rotation-before-commit"),
        ("activate", "rotation-after-commit"),
    ] {
        let f = ready().await;
        if step != "stage" {
            run(&f.op, RotationStep::Stage).await.unwrap();
        }
        if step == "activate" {
            f.op.export_recovery_kit(&kit(&f, "before.rvkit"), &KIT_SECRET)
                .await
                .unwrap();
        }
        let published = std::fs::read(key_file(&f.config, 2)).ok();
        f.op.close().await;
        let path = configuration(&f.config);
        kill_at(&path, step, stage);
        // The killed process held the writer lock at some stages; SQLite recovers it.
        let op = HostOperator::open_existing(f.config.clone()).await.unwrap();
        op.store.check_integrity().await.unwrap();
        let activated = stage == "rotation-after-commit";
        assert_eq!(
            opened(&op).await,
            (if activated { 2 } else { 1 }, n),
            "{stage}"
        );
        if let Some(published) = published {
            assert_eq!(std::fs::read(key_file(&f.config, 2)).unwrap(), published);
        }
        // The rotation completes from wherever it stopped.
        if !activated {
            if step == "stage" && stage != "rotation-stage-after-commit" {
                let adopted = std::fs::read(key_file(&f.config, 2)).ok();
                run(&op, RotationStep::Stage).await.unwrap();
                if let Some(adopted) = adopted {
                    assert_eq!(std::fs::read(key_file(&f.config, 2)).unwrap(), adopted);
                }
            }
            if step != "activate" {
                // An interrupted export never counts as a verified kit.
                assert!(
                    op.prepare_key_rotation(RotationStep::Activate)
                        .await
                        .is_err(),
                    "{stage}"
                );
                op.export_recovery_kit(&kit(&f, "after.rvkit"), &KIT_SECRET)
                    .await
                    .unwrap();
            }
            run(&op, RotationStep::Activate).await.unwrap();
        }
        assert_eq!(opened(&op).await, (2, n), "{stage}");
        let mut names: Vec<_> = std::fs::read_dir(&f.config.custody)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert_eq!(names, ["controller.kek", "controller.kek.v2"], "{stage}");
        op.close().await;
    }
}
#[tokio::test]
async fn sigkill_while_recovering_several_keys_resumes_from_the_same_kit() {
    let f = ready().await;
    f.enroll().await;
    rotate(&f, "two.rvkit").await;
    rotate(&f, "three.rvkit").await;
    let backup = f.op.backup(BackupClass::Frequent).await.unwrap().id;
    for stage in ["recovery-key-1", "recovery-key-2", "recovery-key-3"] {
        let (root, c) = f.restored_config().await;
        let source = FilesystemDestination::open(&f.config.backup_destination).unwrap();
        HostOperator::restore_database(&c, &source, &backup)
            .await
            .unwrap();
        let target = root.path().join("kit/rotation-crash.rvkit");
        write_private(
            &target,
            &files::private_file(&kit(&f, "three.rvkit"), 65536).unwrap(),
        );
        kill_at(&configuration(&c), "recover", stage);
        let op = HostOperator::open(c).await.unwrap();
        assert_eq!(
            op.bootstrap.load_existing().await.is_ok(),
            stage == "recovery-key-3"
        );
        op.recover_controller_key(&target, &KIT_SECRET)
            .await
            .unwrap();
        assert_eq!(opened(&op).await, (3, SECRETS as u64));
        op.close().await;
    }
}
