//! RC-06 activity archive: tampering, interruption, restore and storage contract.
use super::*;
use crate::controller_keys::activity::{fixture::MemoryStore, *};
use rolvya_domain::ids::ProjectId;
use std::sync::Arc;

const DAY: i64 = 86_400;

pub(super) struct Archived {
    pub(super) f: Fixture,
    pub(super) seed: PathBuf,
    pub(super) project: ProjectId,
}
/// A fixture with a configured archive and one project.
pub(super) async fn archived() -> Archived {
    let mut f = Fixture::new().await;
    f.initialize().await;
    f.op.close().await;
    for name in ["archive", "checkpoints", "signing"] {
        let p = f.root.path().join(name);
        std::fs::create_dir(&p).unwrap();
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let seed = f.root.path().join("signing/activity.seed");
    let public = f.root.path().join("config/activity.pub");
    let digest = HostOperator::generate_activity_key(&seed, &public).unwrap();
    f.config.activity = Some(ActivityConfig {
        archive: f.root.path().join("archive"),
        checkpoints: f.root.path().join("checkpoints"),
        public_key: public,
        public_key_sha256: digest,
        targets: Vec::new(),
    });
    f.op = HostOperator::open(f.config.clone()).await.unwrap();
    let project = ProjectId::new("project-a").unwrap();
    f.op.store
        .create_project(&project, &crate::PrincipalId::new("legacy").unwrap())
        .await
        .unwrap();
    Archived { f, seed, project }
}
impl Archived {
    fn pool(&self) -> &sqlx::SqlitePool {
        &self.f.op.store.pool
    }
    /// Routine and critical events of `project` at `at`.
    pub(super) async fn events(&self, project: &str, first: i64, count: i64, at: i64) {
        for n in first..first + count {
            sqlx::query("INSERT INTO scheduler_events(project_id,request_id,kind,actor,recorded_at,payload) VALUES(?,?,'validate','PRIVATE-actor',?,'{\"note\":\"PRIVATE-payload\"}')")
                .bind(project).bind(format!("s-{n}")).bind(at)
                .execute(self.pool()).await.unwrap();
            sqlx::query("INSERT INTO secret_events(project_id,request_id,connection_id,record_id,action,outcome,recorded_at) VALUES(?,?,'PRIVATE-connection','r',1,'accepted',?)")
                .bind(project).bind(format!("k-{n}")).bind(at)
                .execute(self.pool()).await.unwrap();
        }
    }
    pub(super) async fn run(&self) -> Result<usize, OperationError> {
        self.f.op.archive_activity(&self.seed).await
    }
    pub(super) async fn problems(&self) -> Vec<(Option<u64>, &'static str)> {
        let report = self.f.op.verify_activity().await.unwrap();
        assert_eq!(
            report.verified,
            report.projects.iter().all(|p| p.problems.is_empty())
        );
        assert!(!report.independently_protected, "a local directory");
        report
            .projects
            .iter()
            .flat_map(|p| p.problems.iter().map(|p| (p.checkpoint, p.reason)))
            .collect()
    }
    pub(super) fn files(&self, directory: &str) -> Vec<PathBuf> {
        let mut out: Vec<_> = std::fs::read_dir(self.f.root.path().join(directory))
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e != "lock"))
            .collect();
        out.sort();
        out
    }
    async fn count(&self, sql: &'static str) -> i64 {
        sqlx::query_scalar(sql)
            .fetch_one(self.pool())
            .await
            .unwrap()
    }
    /// Alters evidence that ordinary connections cannot: immutability triggers of
    /// the table are removed first, as an administrator could.
    async fn alter(&self, table: &str, sql: &str) {
        let triggers: Vec<String> = sqlx::query_scalar(
            "SELECT name FROM sqlite_schema WHERE type='trigger' AND tbl_name=?",
        )
        .bind(table)
        .fetch_all(self.pool())
        .await
        .unwrap();
        for t in triggers {
            sqlx::query(sqlx::AssertSqlSafe(format!("DROP TRIGGER {t}")))
                .execute(self.pool())
                .await
                .unwrap();
        }
        sqlx::query(sqlx::AssertSqlSafe(sql))
            .execute(self.pool())
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn activity_is_copied_signed_and_redacted_and_every_row_stays() {
    let a = archived().await;
    let t = now().unwrap();
    assert_eq!(
        a.f.op.readiness().await.unwrap().activity_checkpoint,
        "never"
    );
    assert_eq!(a.run().await.unwrap(), 0, "nothing to archive");
    a.events("project-a", 0, 3, t - 100 * DAY).await;
    assert_eq!(a.run().await.unwrap(), 1);
    assert_eq!(a.run().await.unwrap(), 0, "idempotent");
    a.events("project-a", 3, 2, t).await;
    assert_eq!(a.run().await.unwrap(), 1);
    assert_eq!(a.problems().await, []);
    assert_eq!(
        a.f.op.readiness().await.unwrap().activity_checkpoint,
        "recent"
    );
    // Copied, never moved.
    assert_eq!(a.count("SELECT count(*) FROM scheduler_events").await, 5);
    assert_eq!(a.count("SELECT count(*) FROM secret_events").await, 5);
    assert_eq!(
        a.count("SELECT count(*) FROM activity_checkpoints").await,
        2
    );
    for d in ["archive", "checkpoints"] {
        for path in a.files(d) {
            let text = String::from_utf8(std::fs::read(path).unwrap()).unwrap();
            assert!(!text.contains("PRIVATE-"), "{text}");
        }
    }
    let report = a.f.op.verify_activity().await.unwrap();
    assert_eq!(
        (
            report.projects[0].checkpoints,
            report.projects[0].entries,
            report.projects[0].uncovered
        ),
        (2, 10, 0)
    );
    a.events("project-a", 5, 1, t).await;
    let report = a.f.op.verify_activity().await.unwrap();
    assert_eq!(report.projects[0].uncovered, 2);
    // Retention ends one year (routine) or at least three years (critical) after
    // the last event, and deletes nothing.
    let archive = a.f.op.activity().await.unwrap().unwrap();
    let chain = archive.list(&a.f.op.store, &a.project).await.unwrap();
    let old = &chain[0].checkpoint.objects;
    assert_eq!(old[&Class::Routine].retain_until, t - 100 * DAY + 365 * DAY);
    assert!(old[&Class::Critical].retain_until >= t - 100 * DAY + 3 * 365 * DAY);
}

#[tokio::test]
async fn altered_or_removed_records_and_rows_break_verification() {
    let t = now().unwrap();
    let case = async |change: &dyn Fn(&Archived), sql: Option<(&str, &str)>| {
        let a = archived().await;
        a.events("project-a", 0, 3, t - 100 * DAY).await;
        a.run().await.unwrap();
        a.events("project-a", 3, 1, t).await;
        a.run().await.unwrap();
        assert_eq!(a.problems().await, []);
        change(&a);
        if let Some((table, sql)) = sql {
            a.alter(table, sql).await;
        }
        let problems = a.problems().await;
        // No run continues over evidence that does not verify, except for rows,
        // which only their own checkpoint covers.
        (problems, a)
    };
    let none = |_: &Archived| {};
    let overwrite = |path: &Path, f: &dyn Fn(String) -> String| {
        let text = String::from_utf8(std::fs::read(path).unwrap()).unwrap();
        let changed = f(text.clone());
        assert_ne!(text, changed);
        std::fs::write(path, changed).unwrap();
    };
    // Archived segments.
    let (p, _) = case(
        &|a| std::fs::remove_file(&a.files("archive")[0]).unwrap(),
        None,
    )
    .await;
    assert_eq!(p.len(), 1);
    assert_eq!(p[0].1, "segment_missing");
    let (p, _) = case(
        &|a| {
            overwrite(&a.files("archive")[0], &|t| {
                t.replace("\"sequence\":", "\"sequence\":9")
            })
        },
        None,
    )
    .await;
    assert_eq!(p[0].1, "segment_altered");
    // Checkpoints.
    let (p, a) = case(
        &|a| {
            overwrite(&a.files("checkpoints")[0], &|t| {
                t.replace("\"entries\":3", "\"entries\":2")
            })
        },
        None,
    )
    .await;
    assert_eq!(p, [(Some(1), "checkpoint_signature")]);
    assert_eq!(a.run().await, Err(OperationError::Integrity));
    let (p, a) = case(
        &|a| std::fs::remove_file(a.files("checkpoints").last().unwrap()).unwrap(),
        None,
    )
    .await;
    assert_eq!(p, [(Some(2), "checkpoint_missing")]);
    assert_eq!(a.run().await, Err(OperationError::Integrity));
    // The complete local history replaced, under another key.
    let (p, _) = case(
        &|a| {
            for path in a.files("checkpoints") {
                std::fs::remove_file(path).unwrap();
            }
        },
        None,
    )
    .await;
    assert!(p.contains(&(Some(1), "checkpoint_missing")));
    // Rows behind an unchanged archive.
    for (sql, reason) in [
        (
            "UPDATE scheduler_events SET payload='{}' WHERE sequence=1",
            "rows_altered",
        ),
        (
            "UPDATE scheduler_events SET recorded_at=recorded_at+1 WHERE sequence=1",
            "rows_altered",
        ),
        (
            "UPDATE scheduler_events SET actor='other' WHERE sequence=2",
            "rows_altered",
        ),
        (
            "DELETE FROM scheduler_events WHERE sequence=2",
            "rows_missing_or_added",
        ),
        ("DELETE FROM scheduler_events", "rows_missing_or_added"),
    ] {
        let (p, _) = case(&none, Some(("scheduler_events", sql))).await;
        assert_eq!(p[0], (Some(1), reason), "{sql}");
    }
    let (p, _) = case(
        &none,
        Some((
            "secret_events",
            "UPDATE secret_events SET outcome='denied' WHERE sequence=1",
        )),
    )
    .await;
    assert_eq!(p, [(Some(1), "rows_altered")]);
    // The database's own memory of the chain.
    let (p, _) = case(
        &none,
        Some((
            "activity_checkpoints",
            "UPDATE activity_checkpoints SET digest=replace(hex(zeroblob(32)),'0','a') WHERE number=1",
        )),
    )
    .await;
    assert_eq!(p, [(Some(1), "checkpoint_replaced")]);
    let (p, a) = case(
        &none,
        Some((
            "activity_checkpoints",
            "DELETE FROM activity_checkpoints WHERE number=2",
        )),
    )
    .await;
    assert_eq!(p, [(Some(2), "checkpoint_not_recorded")]);
    // True evidence that the database forgot is recorded again.
    assert_eq!(a.run().await, Ok(0));
    assert_eq!(a.problems().await, []);
    // Rolled-back rows make the same evidence false.
    let (_, a) = case(
        &none,
        Some((
            "activity_checkpoints",
            "DELETE FROM activity_checkpoints WHERE number=2",
        )),
    )
    .await;
    a.alter(
        "scheduler_events",
        "DELETE FROM scheduler_events WHERE sequence=4",
    )
    .await;
    assert_eq!(a.run().await, Err(OperationError::Integrity));
}

#[tokio::test]
async fn another_key_project_or_installation_is_never_accepted() {
    let t = now().unwrap();
    let a = archived().await;
    a.events("project-a", 0, 1, t).await;
    a.run().await.unwrap();
    // Another seed, and a seed inside a configured directory.
    let other = a.f.root.path().join("signing/other.seed");
    HostOperator::generate_protection_secret(&other).unwrap();
    assert_eq!(
        a.f.op.archive_activity(&other).await,
        Err(OperationError::Integrity)
    );
    let inside = a.f.config.backup_destination.join("activity.seed");
    HostOperator::generate_protection_secret(&inside).unwrap();
    assert_eq!(
        a.f.op.archive_activity(&inside).await,
        Err(OperationError::UnsafeFilesystem)
    );
    // A forged history, completely consistent under the attacker's key.
    let forger = ActivitySigner::from_seed(&[7; 32]).unwrap();
    let key = a.f.op.bootstrap.load_existing().await.unwrap();
    let objects: Arc<dyn ActivityStore> = Arc::new(MemoryStore::default());
    let forged: Arc<dyn ActivityStore> = Arc::new(MemoryStore::default());
    let theirs = ActivityArchive::new(objects.clone(), forged.clone(), forger.public(), &key);
    sqlx::query("DROP TABLE activity_checkpoints")
        .execute(a.pool())
        .await
        .unwrap();
    sqlx::raw_sql(include_str!(
        "../../../../migrations/0026_activity_archive.sql"
    ))
    .execute(a.pool())
    .await
    .unwrap();
    theirs
        .archive(&a.f.op.store, &a.project, &forger, t)
        .await
        .unwrap();
    let trusted = std::fs::read(&a.f.config.activity.as_ref().unwrap().public_key).unwrap();
    let ours = ActivityArchive::new(objects, forged, trusted, &key);
    let report = ours.verify(&a.f.op.store, &a.project).await.unwrap();
    assert_eq!(report.problems[0].reason, "checkpoint_signature");
    assert!(
        ours.list(&a.f.op.store, &a.project).await.is_err(),
        "nothing is shown from it"
    );
    // A changed public key no longer matches the configured digest.
    let path = &a.f.config.activity.as_ref().unwrap().public_key;
    std::fs::write(path, forger.public()).unwrap();
    assert!(matches!(
        a.f.op.verify_activity().await,
        Err(OperationError::Unauthorized)
    ));
}

#[tokio::test]
async fn both_storage_adapters_meet_the_same_write_once_contract() {
    let a = archived().await;
    let directory =
        super::super::activity::DirectoryStore::open(&a.f.root.path().join("archive")).unwrap();
    let memory = MemoryStore::default();
    let stores: [&dyn ActivityStore; 2] = [&directory, &memory];
    for s in stores {
        assert_eq!(s.get("absent", 10).await, Ok(None));
        s.put_new("object", b"content").await.unwrap();
        s.put_new("object", b"content").await.unwrap();
        for other in [&b"changed"[..], b"longer content", b""] {
            assert_eq!(
                s.put_new("object", other).await,
                Err(ActivityError::Conflict)
            );
        }
        assert_eq!(s.get("object", 7).await, Ok(Some(b"content".to_vec())));
        assert_eq!(
            s.get("object", 6).await,
            Err(ActivityError::Unverified("object_oversized"))
        );
    }
    assert!(!directory.independently_protected());
    // The same archive logic over the second adapter.
    let t = now().unwrap();
    a.events("project-a", 0, 2, t).await;
    let signer = ActivitySigner::from_seed(&std::fs::read(&a.seed).unwrap()).unwrap();
    let key = a.f.op.bootstrap.load_existing().await.unwrap();
    let archive = ActivityArchive::new(
        Arc::new(MemoryStore::default()),
        Arc::new(MemoryStore::default()),
        signer.public(),
        &key,
    );
    assert!(archive.independently_protected());
    assert_eq!(
        archive
            .archive(&a.f.op.store, &a.project, &signer, t)
            .await
            .unwrap(),
        1
    );
    let report = archive.verify(&a.f.op.store, &a.project).await.unwrap();
    assert!(report.problems.is_empty());
    assert!(
        archive
            .read(&a.f.op.store, &a.project, 2, Class::Routine)
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn projects_have_separate_chains_and_large_histories_are_bounded() {
    let t = now().unwrap();
    let a = archived().await;
    let other = ProjectId::new("project-b").unwrap();
    a.f.op
        .store
        .create_project(&other, &crate::PrincipalId::new("legacy").unwrap())
        .await
        .unwrap();
    a.events("project-a", 0, 1, t).await;
    a.events("project-b", 1, 1, t).await;
    let mut tx = a.pool().begin().await.unwrap();
    for n in 0..4500 {
        sqlx::query("INSERT INTO scheduler_events(project_id,request_id,kind,actor,recorded_at,payload) VALUES('project-b',?,'validate','x',?,'{}')")
            .bind(format!("many-{n}")).bind(t).execute(&mut *tx).await.unwrap();
    }
    tx.commit().await.unwrap();
    assert_eq!(
        a.run().await.unwrap(),
        4,
        "one, then three bounded segments"
    );
    assert_eq!(a.problems().await, []);
    let archive = a.f.op.activity().await.unwrap().unwrap();
    let read = archive
        .read(&a.f.op.store, &a.project, 1, Class::Routine)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(read.len(), 1, "no entry of the other project");
    // The other project's checkpoint and segments in this project's place.
    let chain = |p: &str| {
        a.files("checkpoints")
            .into_iter()
            .filter(|f| {
                String::from_utf8(std::fs::read(f).unwrap())
                    .unwrap()
                    .contains(&format!("\"project\":\"{p}\""))
            })
            .collect::<Vec<_>>()
    };
    let (theirs, ours) = (chain("project-b"), chain("project-a"));
    std::fs::write(&ours[0], std::fs::read(&theirs[0]).unwrap()).unwrap();
    assert!(a.problems().await.contains(&(Some(1), "checkpoint_chain")));
}

#[tokio::test]
async fn a_restored_database_continues_in_a_new_epoch_without_losing_old_evidence() {
    let t = now().unwrap();
    let a = archived().await;
    a.events("project-a", 0, 2, t - 200 * DAY).await;
    a.run().await.unwrap();
    // What a backup holds, then activity that the restore loses.
    let snapshot: Vec<(i64, String)> =
        sqlx::query_as("SELECT sequence,request_id FROM scheduler_events")
            .fetch_all(a.pool())
            .await
            .unwrap();
    a.events("project-a", 2, 2, t - 100 * DAY).await;
    a.run().await.unwrap();
    for (table, sql) in [
        (
            "scheduler_events",
            "DELETE FROM scheduler_events WHERE sequence>2",
        ),
        (
            "secret_events",
            "DELETE FROM secret_events WHERE sequence>2",
        ),
        (
            "activity_checkpoints",
            "DELETE FROM activity_checkpoints WHERE number>1",
        ),
    ] {
        a.alter(table, sql).await;
    }
    assert_eq!(snapshot.len(), 2);
    // Without a recorded restore this is a rollback.
    assert_eq!(a.run().await, Err(OperationError::Integrity));
    assert_eq!(a.problems().await[0], (Some(2), "checkpoint_not_recorded"));
    sqlx::query("INSERT INTO controller_restore_holds VALUES(?,?,?,?)")
        .bind("a".repeat(64))
        .bind("b".repeat(64))
        .bind("c".repeat(64))
        .bind(t)
        .execute(a.pool())
        .await
        .unwrap();
    // Reused sequences with new content belong to the new epoch.
    a.events("project-a", 10, 1, t).await;
    assert_eq!(a.run().await.unwrap(), 1);
    assert_eq!(a.problems().await, []);
    let archive = a.f.op.activity().await.unwrap().unwrap();
    let chain = archive.list(&a.f.op.store, &a.project).await.unwrap();
    assert_eq!(chain.len(), 3);
    assert_eq!(chain[2].checkpoint.epoch, "a".repeat(64));
    // Lost rows are still readable from the archive.
    let lost = archive
        .read(&a.f.op.store, &a.project, 2, Class::Routine)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(lost.len(), 2);
    assert_eq!(a.run().await.unwrap(), 0);
    a.alter(
        "scheduler_events",
        "UPDATE scheduler_events SET payload='{}' WHERE sequence=1",
    )
    .await;
    assert_eq!(a.problems().await, [(Some(3), "rows_altered")]);
    // A database from before the restore must not continue this chain.
    a.alter("activity_checkpoints", "DELETE FROM activity_checkpoints")
        .await;
    a.alter(
        "controller_restore_holds",
        "DELETE FROM controller_restore_holds",
    )
    .await;
    let archive = a.f.op.activity().await.unwrap().unwrap();
    let signer = ActivitySigner::from_seed(&std::fs::read(&a.seed).unwrap()).unwrap();
    // Only the restored checkpoint is unknown; the earlier two are recorded again
    // in a database that still has their rows.
    for (n, v) in chain.iter().take(2).enumerate() {
        sqlx::query("INSERT INTO activity_checkpoints VALUES('project-a',?,'initial',?,'{}',0)")
            .bind(n as i64 + 1)
            .bind(hex(&Sha256::digest(
                std::fs::read(&a.files("checkpoints")[n]).unwrap(),
            )))
            .execute(a.pool())
            .await
            .unwrap();
        assert_eq!(v.checkpoint.number, n as u64 + 1);
    }
    assert_eq!(
        archive.archive(&a.f.op.store, &a.project, &signer, t).await,
        Err(ActivityError::Unverified("checkpoint_ahead"))
    );
}

#[tokio::test]
async fn activity_crash_child() {
    let Some(path) = std::env::var_os("ROLVYA_ACTIVITY_CHILD") else {
        return;
    };
    let path = PathBuf::from(path);
    let op = HostOperator::open(DeploymentConfig::load(&path).unwrap())
        .await
        .unwrap();
    let seed = path
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("signing/activity.seed");
    op.archive_activity(&seed).await.unwrap();
    panic!("requested crash boundary was not reached");
}
#[tokio::test]
async fn sigkill_during_archival_leaves_the_old_or_the_new_state() {
    use std::io::{BufRead, BufReader};
    for (stage, checkpoints, recorded) in [
        ("activity-segments", 0, 0),
        ("activity-checkpoint", 1, 0),
        ("activity-recorded", 1, 1),
        // Half-written files, as an interruption inside a write leaves.
        ("partial", 0, 0),
    ] {
        let t = now().unwrap();
        let a = archived().await;
        a.events("project-a", 0, 2, t).await;
        if stage == "partial" {
            // The names of the next run are known only after it; learn them.
            a.run().await.unwrap();
            let names: Vec<_> = ["archive", "checkpoints"]
                .into_iter()
                .flat_map(|d| a.files(d))
                .collect();
            for path in names {
                let name = path.file_name().unwrap().to_str().unwrap().to_owned();
                std::fs::remove_file(&path).unwrap();
                write_private(&path.with_file_name(format!(".{name}.pending")), b"{\"hal");
            }
            a.alter("activity_checkpoints", "DELETE FROM activity_checkpoints")
                .await;
        } else {
            let path = a.f.root.path().join("config/deployment.json");
            write_private(&path, &canonical(&a.f.config).unwrap());
            let mut child = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "controller_keys::operations::tests::activity::activity_crash_child",
                    "--nocapture",
                ])
                .env("ROLVYA_ACTIVITY_CHILD", &path)
                .env("ROLVYA_OPS_TEST_STOP", stage)
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::null())
                .spawn()
                .unwrap();
            let reached = BufReader::new(child.stdout.take().unwrap())
                .lines()
                .map_while(Result::ok)
                .any(|l| l == format!("ops-barrier:{stage}"));
            child.kill().unwrap();
            assert!(!child.wait().unwrap().success());
            assert!(reached, "{stage}");
        }
        let count = a
            .files("checkpoints")
            .iter()
            .filter(|f| f.extension().is_some_and(|e| e == "checkpoint"))
            .count();
        assert_eq!(count, checkpoints, "{stage}");
        assert_eq!(
            a.count("SELECT count(*) FROM activity_checkpoints").await,
            recorded,
            "{stage}"
        );
        // The next run completes exactly one history.
        a.run().await.unwrap();
        assert_eq!(a.problems().await, [], "{stage}");
        let report = a.f.op.verify_activity().await.unwrap();
        assert_eq!(report.projects[0].checkpoints, 1, "{stage}");
        assert_eq!(report.projects[0].entries, 4, "{stage}");
        assert_eq!(report.projects[0].uncovered, 0, "{stage}");
    }
}

#[test]
fn archive_configuration_must_be_separate_from_every_other_directory() {
    let mut c = config();
    let activity = |archive: &str, checkpoints: &str, key: &str, digest: String| ActivityConfig {
        archive: archive.into(),
        checkpoints: checkpoints.into(),
        public_key: key.into(),
        public_key_sha256: digest,
        targets: Vec::new(),
    };
    let (a, k, p) = (
        "/srv/rv-archive",
        "/srv/rv-checkpoints",
        "/etc/rolvya/a.pub",
    );
    let d = || "0".repeat(64);
    c.activity = Some(activity(a, k, p, d()));
    c.validate().unwrap();
    for bad in [
        activity(a, a, p, d()),
        activity("/var/lib/rolvya", k, p, d()),
        activity("/srv/rolvya-backups/x", k, p, d()),
        activity(a, "/opt/rolvya", p, d()),
        activity(a, k, "/srv/rv-archive/a.pub", d()),
        activity(a, k, "relative", d()),
        activity(a, k, p, "short".into()),
    ] {
        c.activity = Some(bad);
        assert_eq!(c.validate(), Err(OperationError::InvalidConfiguration));
    }
}
