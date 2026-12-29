//! Restoring a backup written at an earlier schema with the current controller (#91).
//!
//! The fixture turns a real verified backup into one taken just before the newest
//! migration. It applies the earlier embedded migrations to an empty reference database and
//! requires every object they create to be identical in the backup, except tables the newest
//! migration extended with `ADD COLUMN`. Then it removes the objects and columns the newest
//! migration added and its history row, and requires the result to match the reference. A newest
//! migration that alters an existing object in any other way cannot be reversed like this: the
//! fixture then fails and must be updated.
use super::super::backup::inventory;
use super::*;
use sqlx::{ConnectOptions, Connection};
use std::{
    io::{BufRead, BufReader, Write},
    process::{Command, Stdio},
    time::Duration,
};

fn current() -> i64 {
    crate::MIGRATOR.iter().last().unwrap().version
}
fn previous() -> i64 {
    let all: Vec<_> = crate::MIGRATOR.iter().collect();
    all[all.len() - 2].version
}
async fn connect(path: &Path, create: bool) -> sqlx::SqliteConnection {
    sqlx::sqlite::SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(create)
        .foreign_keys(false)
        .disable_statement_logging()
        .connect()
        .await
        .unwrap()
}
async fn objects(c: &mut sqlx::SqliteConnection) -> Vec<(String, String, Option<String>)> {
    sqlx::query_as(
        "SELECT type,name,sql FROM sqlite_schema WHERE name NOT LIKE 'sqlite_%' \
         AND name<>'_sqlx_migrations' ORDER BY rowid",
    )
    .fetch_all(c)
    .await
    .unwrap()
}
fn empty(path: &Path) -> bool {
    std::fs::read_dir(path).unwrap().next().is_none()
}
fn untouched(c: &DeploymentConfig) {
    assert!(empty(c.database.parent().unwrap()), "target data changed");
    assert!(empty(&c.custody), "target keys changed");
}

async fn columns(c: &mut sqlx::SqliteConnection, table: &str) -> Vec<String> {
    sqlx::query_scalar("SELECT name FROM pragma_table_info(?) ORDER BY cid")
        .bind(table)
        .fetch_all(c)
        .await
        .unwrap()
}
/// What the newest migration added: new objects, and columns appended to existing tables.
struct Added {
    objects: Vec<(String, String)>,
    columns: Vec<(String, String)>,
    /// The schema one migration earlier, which the downgrade must reproduce.
    earlier: Vec<(String, String, Option<String>)>,
}
/// The newest migration's additions, after checking it only adds objects and columns.
async fn added_by_newest(f: &Fixture, db: &Path) -> Added {
    let reference = f.root.path().join("reference.sqlite");
    let mut r = connect(&reference, true).await;
    for m in crate::MIGRATOR.iter().filter(|m| m.version <= previous()) {
        sqlx::raw_sql(m.sql.clone()).execute(&mut r).await.unwrap();
    }
    let earlier = objects(&mut r).await;
    let mut c = connect(db, false).await;
    let now = objects(&mut c).await;
    let mut added_columns = Vec::new();
    for object in &earlier {
        if now.contains(object) {
            continue;
        }
        // Only a table the newest migration extended with ADD COLUMN may differ.
        let extended =
            object.0 == "table" && now.iter().any(|o| o.0 == object.0 && o.1 == object.1);
        let (before, after) = if extended {
            (
                columns(&mut r, &object.1).await,
                columns(&mut c, &object.1).await,
            )
        } else {
            (Vec::new(), Vec::new())
        };
        assert!(
            extended && after.len() > before.len() && after.starts_with(&before),
            "migration {} changes {} {}; update this fixture",
            current(),
            object.0,
            object.1
        );
        for column in &after[before.len()..] {
            added_columns.push((object.1.clone(), column.clone()));
        }
    }
    r.close().await.unwrap();
    std::fs::remove_file(&reference).unwrap();
    c.close().await.unwrap();
    let names: Vec<_> = earlier.iter().map(|o| (&o.0, &o.1)).collect();
    Added {
        objects: now
            .into_iter()
            .filter(|o| !names.contains(&(&o.0, &o.1)))
            .map(|(kind, name, _)| (kind, name))
            .collect(),
        columns: added_columns,
        earlier,
    }
}
fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// Publishes a verified backup of `f` as it would have been written one migration earlier.
/// `before_manifest` runs on that database before its manifest is fixed; `after_manifest`
/// runs afterwards, so its change is not reflected in the authenticated inventory.
async fn older_backup(f: &Fixture, before_manifest: &str, after_manifest: &str) -> String {
    let point = f.op.backup(BackupClass::Daily).await.unwrap();
    let destination = FilesystemDestination::open(&f.config.backup_destination).unwrap();
    let key = backup::BackupKey::load(&f.config.backup_key).unwrap();
    let (mut manifest, db) =
        backup::decode(&key, &backup::stored(&destination, &point.id).await).unwrap();
    let path = f.root.path().join("older.sqlite");
    write_private(&path, &db);
    downgrade(f, &path, before_manifest).await;
    let (schema, tables) = backup::older_inventory(&path).await.unwrap();
    assert_eq!(schema, previous());
    if !after_manifest.is_empty() {
        let mut c = connect(&path, false).await;
        sqlx::raw_sql(sqlx::AssertSqlSafe(after_manifest))
            .execute(&mut c)
            .await
            .unwrap();
        c.close().await.unwrap();
    }
    let db = std::fs::read(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    manifest.id = random_id().unwrap();
    manifest.schema = schema;
    manifest.tables = tables;
    manifest.database_bytes = db.len() as u64;
    manifest.database_sha256 = hex(&Sha256::digest(&db));
    seal_point(&key, &destination, &manifest, &db).await;
    manifest.id
}
/// Rewrites the database at `path` to its state one migration earlier.
async fn downgrade(f: &Fixture, path: &Path, before_manifest: &str) {
    let added = added_by_newest(f, path).await;
    assert!(!added.objects.is_empty() || !added.columns.is_empty());
    let mut c = connect(path, false).await;
    // Objects first: a new trigger or index may name a new column.
    for (kind, name) in added.objects.iter().rev() {
        let q = quoted(name);
        if kind == "table" {
            let rows: i64 =
                sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT count(*) FROM {q}")))
                    .fetch_one(&mut c)
                    .await
                    .unwrap();
            assert_eq!(rows, 0, "{name} holds rows the earlier schema cannot keep");
        }
        sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
            "DROP {} IF EXISTS {q}",
            kind.to_uppercase()
        )))
        .execute(&mut c)
        .await
        .unwrap();
    }
    for (table, column) in added.columns.iter().rev() {
        let (t, col) = (quoted(table), quoted(column));
        let values: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            "SELECT count(*) FROM {t} WHERE {col} IS NOT NULL"
        )))
        .fetch_one(&mut c)
        .await
        .unwrap();
        assert_eq!(
            values, 0,
            "{table}.{column} holds values the earlier schema cannot keep"
        );
        sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
            "ALTER TABLE {t} DROP COLUMN {col}"
        )))
        .execute(&mut c)
        .await
        .unwrap();
    }
    // The same objects with the same definitions; a backup may list them in another order.
    let (mut now, mut earlier) = (objects(&mut c).await, added.earlier);
    now.sort();
    earlier.sort();
    assert!(
        now == earlier,
        "the downgrade does not reproduce the earlier schema: {:?}",
        now.iter()
            .filter(|o| !earlier.contains(o))
            .map(|o| &o.1)
            .collect::<Vec<_>>()
    );
    sqlx::query("DELETE FROM _sqlx_migrations WHERE version>?")
        .bind(previous())
        .execute(&mut c)
        .await
        .unwrap();
    sqlx::raw_sql(sqlx::AssertSqlSafe(before_manifest))
        .execute(&mut c)
        .await
        .unwrap();
    c.close().await.unwrap();
}
async fn seal_point(
    key: &backup::BackupKey,
    destination: &FilesystemDestination,
    manifest: &backup::BackupManifest,
    db: &[u8],
) {
    let metadata = canonical(manifest).unwrap();
    let mut plain = Zeroizing::new(Vec::new());
    plain.extend((metadata.len() as u32).to_be_bytes());
    plain.extend(&metadata);
    plain.extend(db);
    let envelope = backup::seal(key, envelope::BACKUP_DOMAIN_V1, &plain).unwrap();
    destination
        .put(&manifest.id, &mut &envelope[..])
        .await
        .unwrap();
}
async fn restore_point(
    f: &Fixture,
    c: &DeploymentConfig,
    id: &str,
) -> Result<RestoreReceipt, OperationError> {
    let source = FilesystemDestination::open(&f.config.backup_destination).unwrap();
    HostOperator::restore_database(c, &source, id).await
}

#[tokio::test]
async fn an_older_schema_backup_is_migrated_forward_and_keeps_every_restore_guarantee() {
    let f = Fixture::new().await;
    f.initialize().await;
    let user = f.enroll().await;
    let id = older_backup(&f, "", "").await;
    let source = FilesystemDestination::open(&f.config.backup_destination).unwrap();
    let key = backup::BackupKey::load(&f.config.backup_key).unwrap();
    let (older, _) = backup::decode(&key, &backup::stored(&source, &id).await).unwrap();
    let recovery = Zeroizing::new([0x61; 32]);
    let kit = f.root.path().join("kit/upgrade.rvkit");
    f.op.export_recovery_kit(&kit, &*recovery).await.unwrap();
    let (_target, c) = f.restored_config().await;

    let receipt = restore_point(&f, &c, &id).await.unwrap();
    assert_eq!(receipt.schema, current());
    assert_eq!(receipt.upgraded_from, Some(previous()));
    assert!(receipt.external_reconciliation_required);
    assert!(!receipt.key_recovered);
    assert!(empty(&c.scratch), "scratch copy left behind");
    assert!(empty(&c.custody), "key material written before recovery");
    let (schema, tables) = inventory(&c.database).await.unwrap();
    assert_eq!(schema, current());
    // Every table the backup held is carried over unchanged; only the history grows.
    for table in older.tables.iter().filter(|t| t.name != "_sqlx_migrations") {
        let restored = tables.iter().find(|t| t.name == table.name).unwrap();
        assert!(
            restored == table
                || table.name == "controller_restore_holds"
                || table.name == "controller_operation_events",
            "{} changed during the upgrade",
            table.name
        );
    }

    let op = HostOperator::open(c.clone()).await.unwrap();
    assert!(op.bootstrap.load_existing().await.is_err());
    let holds: i64 =
        sqlx::query_scalar("SELECT count(*) FROM controller_restore_holds WHERE backup_id=?")
            .bind(&id)
            .fetch_one(&op.store.pool)
            .await
            .unwrap();
    assert_eq!(holds, 1);
    let destkit = c
        .identity_verifier_key
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("kit/upgrade.rvkit");
    write_private(&destkit, &files::private_file(&kit, 4096).unwrap());
    let recovered = op
        .recover_controller_key(&destkit, &*recovery)
        .await
        .unwrap();
    assert!(recovered.key_recovered);
    assert_eq!(recovered.schema, current());
    assert!(op.bootstrap.load_existing().await.is_ok());
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT user_id FROM human_users")
            .fetch_one(&op.store.pool)
            .await
            .unwrap(),
        user.as_str()
    );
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
    assert!(!op.readiness().await.unwrap().billable_execution_allowed);
    op.close().await;
    f.op.close().await;
}

#[tokio::test]
async fn a_newer_schema_backup_is_refused_before_the_target_changes() {
    let f = Fixture::new().await;
    f.initialize().await;
    let point = f.op.backup(BackupClass::Daily).await.unwrap();
    let destination = FilesystemDestination::open(&f.config.backup_destination).unwrap();
    let key = backup::BackupKey::load(&f.config.backup_key).unwrap();
    let (mut manifest, db) =
        backup::decode(&key, &backup::stored(&destination, &point.id).await).unwrap();
    // A later controller recorded one more migration than this build knows.
    let path = f.root.path().join("newer.sqlite");
    write_private(&path, &db);
    let mut c = connect(&path, false).await;
    sqlx::query(
        "INSERT INTO _sqlx_migrations(version,description,installed_on,success,checksum,execution_time) \
         VALUES(?,'future',CURRENT_TIMESTAMP,1,zeroblob(48),0)",
    )
    .bind(current() + 1)
    .execute(&mut c)
    .await
    .unwrap();
    c.close().await.unwrap();
    let db = std::fs::read(&path).unwrap();
    manifest.id = random_id().unwrap();
    manifest.schema = current() + 1;
    manifest.database_bytes = db.len() as u64;
    manifest.database_sha256 = hex(&Sha256::digest(&db));
    seal_point(&key, &destination, &manifest, &db).await;
    let (_target, c) = f.restored_config().await;
    assert_eq!(
        restore_point(&f, &c, &manifest.id).await.err(),
        Some(OperationError::Integrity)
    );
    untouched(&c);
    assert!(empty(&c.scratch));
    f.op.close().await;
}

#[tokio::test]
async fn an_older_backup_with_a_different_history_or_inventory_is_refused() {
    let f = Fixture::new().await;
    f.initialize().await;
    let (_target, c) = f.restored_config().await;
    for tamper in [
        "UPDATE _sqlx_migrations SET checksum=zeroblob(48) WHERE version=1",
        "UPDATE _sqlx_migrations SET success=0 WHERE version=1",
        "DELETE FROM _sqlx_migrations WHERE version=2",
        // The history is intact but the data no longer matches the authenticated inventory.
        "CREATE TABLE unexpected(x INTEGER)",
    ] {
        let id = older_backup(&f, "", tamper).await;
        assert_eq!(
            restore_point(&f, &c, &id).await.err(),
            Some(OperationError::Integrity),
            "{tamper}"
        );
        untouched(&c);
        assert!(empty(&c.scratch), "{tamper}");
    }
    f.op.close().await;
}

#[tokio::test]
async fn a_failing_migration_is_refused_and_leaves_no_partial_target() {
    let f = Fixture::new().await;
    f.initialize().await;
    // Something the newest migration creates already exists, so that migration fails.
    let point = f.op.backup(BackupClass::Daily).await.unwrap();
    let destination = FilesystemDestination::open(&f.config.backup_destination).unwrap();
    let key = backup::BackupKey::load(&f.config.backup_key).unwrap();
    let (_, db) = backup::decode(&key, &backup::stored(&destination, &point.id).await).unwrap();
    let probe = f.root.path().join("probe.sqlite");
    write_private(&probe, &db);
    let added = added_by_newest(&f, &probe).await;
    std::fs::remove_file(&probe).unwrap();
    // A table or column the newest migration adds is already there.
    let conflict = if let Some((_, table)) = added.objects.iter().find(|(kind, _)| kind == "table")
    {
        format!("CREATE TABLE {}(conflict INTEGER)", quoted(table))
    } else if let Some((table, column)) = added.columns.first() {
        format!(
            "ALTER TABLE {} ADD COLUMN {} BLOB",
            quoted(table),
            quoted(column)
        )
    } else {
        panic!("the newest migration adds no table or column; update this test")
    };
    let id = older_backup(&f, &conflict, "").await;
    let (_target, c) = f.restored_config().await;
    assert_eq!(
        restore_point(&f, &c, &id).await.err(),
        Some(OperationError::Integrity)
    );
    untouched(&c);
    assert!(empty(&c.scratch));
    f.op.close().await;
}

#[tokio::test]
async fn an_interrupted_upgrade_leaves_no_partial_target_and_a_retry_completes() {
    for stage in ["restore-upgrade-verified", "restore-upgraded"] {
        let f = Fixture::new().await;
        f.initialize().await;
        let id = older_backup(&f, "", "").await;
        let (_target, c) = f.restored_config().await;
        let configuration = c
            .identity_verifier_key
            .parent()
            .unwrap()
            .join("deployment.json");
        write_private(&configuration, &canonical(&c).unwrap());
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "controller_keys::operations::tests::crashes::operations_crash_child",
                "--nocapture",
            ])
            .env("ROLVYA_OPS_CHILD_CONFIG", &configuration)
            .env("ROLVYA_OPS_TEST_STOP", stage)
            .env("ROLVYA_OPS_SOURCE", &f.config.backup_destination)
            .env("ROLVYA_OPS_BACKUP", &id)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(&[0; 32]).unwrap();
        let stdout = child.stdout.take().unwrap();
        let (send, receive) = std::sync::mpsc::channel();
        let reader = std::thread::spawn(move || {
            for l in BufReader::new(stdout).lines() {
                if l.unwrap() == format!("ops-barrier:{stage}") {
                    let _ = send.send(());
                    break;
                }
            }
        });
        if receive.recv_timeout(Duration::from_secs(60)).is_err() {
            child.kill().unwrap();
            panic!("child did not reach {stage}");
        }
        child.kill().unwrap();
        child.wait().unwrap();
        reader.join().unwrap();
        untouched(&c);
        assert!(
            !empty(&c.scratch),
            "{stage}: the interrupted copy stays in scratch"
        );
        let receipt = restore_point(&f, &c, &id).await.unwrap();
        assert_eq!(receipt.upgraded_from, Some(previous()), "{stage}");
        assert!(empty(&c.scratch), "{stage}");
        let op = HostOperator::open(c.clone()).await.unwrap();
        op.store.check_integrity().await.unwrap();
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
        op.close().await;
        f.op.close().await;
    }
}

#[tokio::test]
async fn backups_need_the_exact_history_and_restores_accept_only_a_successful_prefix() {
    let f = Fixture::new().await;
    f.initialize().await;
    let point = f.op.backup(BackupClass::Daily).await.unwrap();
    let destination = FilesystemDestination::open(&f.config.backup_destination).unwrap();
    let key = backup::BackupKey::load(&f.config.backup_key).unwrap();
    let (_, db) = backup::decode(&key, &backup::stored(&destination, &point.id).await).unwrap();
    let path = f.root.path().join("history.sqlite");
    write_private(&path, &db);
    downgrade(&f, &path, "").await;
    // A backup is always taken at the exact current history.
    assert_eq!(
        inventory(&path).await.err(),
        Some(OperationError::Integrity)
    );
    assert_eq!(backup::older_inventory(&path).await.unwrap().0, previous());
    let mut c = connect(&path, false).await;
    sqlx::raw_sql("UPDATE _sqlx_migrations SET success=0 WHERE version=1")
        .execute(&mut c)
        .await
        .unwrap();
    c.close().await.unwrap();
    assert_eq!(
        backup::older_inventory(&path).await.err(),
        Some(OperationError::Integrity)
    );
    f.op.close().await;
}
