//! RC-07 storage of the activity archive: Owner authority, resumable bounded copy,
//! budget pauses, integrity blocks, fencing and interruption.
use super::activity::{Archived, archived};
use super::*;
use crate::controller_keys::activity::{
    ActivityArchive, ActivityError, ActivitySigner, ActivityStore, Pace, StorageRequest,
    fixture::MemoryStore,
    storage::{ATTEMPTS, BASE_WAITS, jitter_bound},
};
use crate::controller_keys::human_auth::sessions::owner::{
    ActivityOwner, activity_owner_on_existing,
};
use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicI64, Ordering},
};

const SECONDARY: &str = "secondary";
type Faults = Mutex<VecDeque<ActivityError>>;

/// A write-once store whose next writes fail as scripted, and that declares a
/// cost per write.
#[derive(Default)]
struct Flaky {
    inner: MemoryStore,
    faults: Faults,
    puts: Mutex<Vec<String>>,
    exposure: (i64, i64),
    /// Writing the first name loses the second.
    lose: Mutex<Option<(String, String)>>,
    /// Writing the first name alters the second.
    alter: Mutex<Option<(String, String)>>,
}
impl ActivityStore for Flaky {
    fn put_new<'a>(
        &'a self,
        name: &'a str,
        bytes: &'a [u8],
    ) -> Pin<Box<dyn Future<Output = Result<(), ActivityError>> + Send + 'a>> {
        Box::pin(async move {
            if let Some(e) = self.faults.lock().unwrap().pop_front() {
                return Err(e);
            }
            self.puts.lock().unwrap().push(name.to_owned());
            let lost = self
                .lose
                .lock()
                .unwrap()
                .take_if(|(trigger, _)| trigger == name);
            if let Some((_, lost)) = lost {
                self.inner.0.lock().unwrap().remove(&lost);
            }
            let altered = self
                .alter
                .lock()
                .unwrap()
                .take_if(|(trigger, _)| trigger == name);
            if let Some((_, altered)) = altered {
                self.inner
                    .0
                    .lock()
                    .unwrap()
                    .insert(altered, b"altered".to_vec());
            }
            self.inner.put_new(name, bytes).await
        })
    }
    fn get<'a>(
        &'a self,
        name: &'a str,
        limit: usize,
    ) -> Pin<Box<dyn Future<Output = Result<Option<Vec<u8>>, ActivityError>> + Send + 'a>> {
        self.inner.get(name, limit)
    }
    fn independently_protected(&self) -> bool {
        false
    }
    fn exposure(&self, _: usize) -> (i64, i64) {
        self.exposure
    }
}
impl Flaky {
    fn fail(&self, errors: impl IntoIterator<Item = ActivityError>) {
        self.faults.lock().unwrap().extend(errors);
    }
    fn puts_of(&self, name: &str) -> usize {
        self.puts
            .lock()
            .unwrap()
            .iter()
            .filter(|n| *n == name)
            .count()
    }
    fn objects(&self) -> usize {
        self.inner.0.lock().unwrap().len()
    }
}

/// Manual time. Waiting jumps the clock; the largest permitted jitter is used.
struct Clock {
    now: AtomicI64,
    waits: Mutex<Vec<i64>>,
    /// On the first wait, another run takes the migration over.
    takeover: Mutex<Option<(sqlx::SqlitePool, String)>>,
    patient: bool,
    /// Offers a jitter far outside the permitted bound.
    wild: bool,
}
impl Clock {
    fn new() -> Self {
        Self {
            now: AtomicI64::new(now().unwrap()),
            waits: Mutex::new(Vec::new()),
            takeover: Mutex::new(None),
            patient: true,
            wild: false,
        }
    }
}
impl Pace for Clock {
    fn now(&self) -> i64 {
        self.now.load(Ordering::SeqCst)
    }
    fn jitter(&self, base: i64) -> i64 {
        if self.wild { 1000 } else { jitter_bound(base) }
    }
    fn wait(&self, until: i64) -> Pin<Box<dyn Future<Output = bool> + Send + '_>> {
        Box::pin(async move {
            if !self.patient {
                return false;
            }
            let takeover = self.takeover.lock().unwrap().take();
            if let Some((pool, id)) = takeover {
                sqlx::query(
                    "UPDATE activity_migrations SET generation=generation+1 WHERE migration_id=?",
                )
                .bind(id)
                .execute(&pool)
                .await
                .unwrap();
            }
            self.waits.lock().unwrap().push(until - self.now());
            self.now.fetch_max(until, Ordering::SeqCst);
            true
        })
    }
}

struct Migrating {
    a: Archived,
    signer: ActivitySigner,
    primary: Arc<MemoryStore>,
    target: Arc<Flaky>,
    archive: Arc<ActivityArchive>,
    owner: ActivityOwner,
}
/// Three checkpoints of history in `primary`, a second allowed target, and the
/// project's Owner.
async fn migrating(exposure: (i64, i64)) -> Migrating {
    let a = archived().await;
    let key = a.f.op.bootstrap.load_existing().await.unwrap();
    let seed = std::fs::read(&a.seed).unwrap();
    let signer = ActivitySigner::from_seed(&seed).unwrap();
    let primary = Arc::new(MemoryStore::default());
    let target = Arc::new(Flaky {
        exposure,
        ..Flaky::default()
    });
    let archive = Arc::new(
        ActivityArchive::new(primary.clone(), primary.clone(), signer.public(), &key)
            .with_target(SECONDARY, target.clone(), target.clone())
            .unwrap(),
    );
    let t = now().unwrap();
    for n in 0..3 {
        a.events("project-a", n * 2, 2, t - 10 + n).await;
        archive
            .archive(&a.f.op.store, &a.project, &signer, t - 10 + n)
            .await
            .unwrap();
    }
    let owner = activity_owner_on_existing(
        a.f.op.store.clone(),
        a.f.config.database.clone(),
        a.f.config.custody.clone(),
        a.project.clone(),
        archive.clone(),
    )
    .await;
    Migrating {
        a,
        signer,
        primary,
        target,
        archive,
        owner,
    }
}
fn migration() -> StorageRequest {
    StorageRequest::Migration {
        target: SECONDARY.into(),
    }
}
impl Migrating {
    fn pool(&self) -> &sqlx::SqlitePool {
        &self.a.f.op.store.pool
    }
    async fn run(&self, clock: &Clock) -> (String, Option<String>) {
        let report = self
            .archive
            .migrate(&self.a.f.op.store, clock)
            .await
            .unwrap();
        let last = report.last().unwrap();
        (last.state.clone(), last.reason.clone())
    }
    async fn scalar(&self, sql: &str) -> i64 {
        sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
            .fetch_one(self.pool())
            .await
            .unwrap()
    }
    async fn events(&self, kind: &str) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM activity_storage_events WHERE kind=?")
            .bind(kind)
            .fetch_one(self.pool())
            .await
            .unwrap()
    }
    async fn first_name(&self) -> String {
        sqlx::query_scalar("SELECT name FROM activity_migration_objects WHERE ordinal=0")
            .fetch_one(self.pool())
            .await
            .unwrap()
    }
    fn source(&self) -> std::collections::BTreeMap<String, Vec<u8>> {
        self.primary.0.lock().unwrap().clone()
    }
    async fn home(&self) -> String {
        self.owner.status().await["home"]
            .as_str()
            .unwrap()
            .to_owned()
    }
}

#[tokio::test]
async fn only_an_owner_approved_manifest_is_copied_verified_and_the_source_is_kept() {
    let m = migrating((0, 0)).await;
    let clock = Clock::new();
    let before = m.source();
    // Nothing approved: nothing runs, and staging alone authorizes nothing.
    assert!(
        m.archive
            .migrate(&m.a.f.op.store, &clock)
            .await
            .unwrap()
            .is_empty()
    );
    m.owner.stage_only(&migration()).await.unwrap();
    assert!(
        m.archive
            .migrate(&m.a.f.op.store, &clock)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(m.owner.editor_refused(&migration()).await);
    // Not allowed by the administrator, or already the home of history.
    for target in ["elsewhere", "primary"] {
        let r = StorageRequest::Migration {
            target: target.into(),
        };
        assert!(m.owner.apply(&r).await.is_err(), "{target}");
    }
    let (_, manifest) = m.owner.apply(&migration()).await.unwrap();
    let manifest = manifest.unwrap();
    assert_eq!((manifest.objects, manifest.ceiling), (9, 0));
    assert_eq!(manifest.source, "primary");
    // One unfinished migration per project.
    assert!(m.owner.apply(&migration()).await.is_err());
    assert_eq!(m.home().await, "primary");
    assert_eq!(m.run(&clock).await, ("completed_verified".into(), None));
    assert_eq!(m.target.objects(), 9);
    assert_eq!(m.source(), before, "the source is never changed or deleted");
    assert_eq!(m.home().await, SECONDARY);
    assert_eq!(m.events("object_verified").await, 9);
    // Reads now come from the new home; the chain still verifies there.
    let report = m
        .archive
        .verify(&m.a.f.op.store, &m.a.project)
        .await
        .unwrap();
    assert_eq!((report.checkpoints, report.problems.len()), (3, 0));
    m.primary.0.lock().unwrap().clear();
    let report = m
        .archive
        .verify(&m.a.f.op.store, &m.a.project)
        .await
        .unwrap();
    assert_eq!((report.checkpoints, report.problems.len()), (3, 0));
    // Finished: no further run, and the migration cannot be cancelled.
    assert!(
        m.archive
            .migrate(&m.a.f.op.store, &clock)
            .await
            .unwrap()
            .is_empty()
    );
    let id: String = sqlx::query_scalar("SELECT migration_id FROM activity_migrations")
        .fetch_one(m.pool())
        .await
        .unwrap();
    assert!(
        m.owner
            .apply(&StorageRequest::Cancel { migration: id })
            .await
            .is_err()
    );
    let status = m.owner.status().await;
    assert_eq!(status["migrations"][0]["verified"], 9);
    assert_eq!(status["migrations"][0]["sourceDeleted"], false);
}

#[tokio::test]
async fn a_target_choice_moves_only_new_writes_and_history_stays_readable() {
    let m = migrating((0, 0)).await;
    let before = m.source();
    let target = StorageRequest::Target {
        target: SECONDARY.into(),
    };
    m.owner.apply(&target).await.unwrap();
    assert!(m.owner.apply(&target).await.is_err(), "already the target");
    assert_eq!(m.target.objects(), 0, "a choice copies nothing");
    let t = now().unwrap();
    m.a.events("project-a", 100, 2, t).await;
    assert_eq!(
        m.archive
            .archive(&m.a.f.op.store, &m.a.project, &m.signer, t)
            .await
            .unwrap(),
        1
    );
    assert_eq!(m.source(), before, "new activity is not written to primary");
    assert_eq!(m.target.objects(), 3);
    let report = m
        .archive
        .verify(&m.a.f.op.store, &m.a.project)
        .await
        .unwrap();
    assert_eq!((report.checkpoints, report.problems.len()), (4, 0));
    let status = m.owner.status().await;
    assert_eq!(
        (status["write"].as_str(), status["home"].as_str()),
        (Some(SECONDARY), Some("primary"))
    );
}

#[tokio::test]
async fn transient_failures_wait_five_ten_twenty_seconds_and_a_provider_wait_is_a_floor() {
    for wild in [false, true] {
        let m = migrating((0, 0)).await;
        m.owner.apply(&migration()).await.unwrap();
        let first = m.first_name().await;
        m.target.fail([
            ActivityError::Storage,
            ActivityError::Throttled(90),
            ActivityError::Storage,
        ]);
        // A larger random addition than permitted is cut to its bound.
        let clock = Clock {
            wild,
            ..Clock::new()
        };
        assert_eq!(m.run(&clock).await.0, "completed_verified");
        let jittered: Vec<i64> = BASE_WAITS.iter().map(|b| b + jitter_bound(*b)).collect();
        assert_eq!(jittered, [6, 12, 24]);
        // The second wait honours the longer provider wait, never a shorter one.
        assert_eq!(*clock.waits.lock().unwrap(), [6, 90, 24]);
        assert_eq!(m.target.puts_of(&first), 1);
        assert_eq!(
            m.scalar("SELECT attempts FROM activity_migration_objects WHERE ordinal=0")
                .await,
            ATTEMPTS
        );
        assert_eq!(m.events("attempt_failed").await, 3);
    }
}

#[tokio::test]
async fn an_interrupted_fourth_attempt_is_never_followed_by_a_fifth() {
    let m = migrating((0, 0)).await;
    m.owner.apply(&migration()).await.unwrap();
    let first = m.first_name().await;
    // Three failed attempts, and a fourth that was interrupted while in flight.
    for n in 1..=ATTEMPTS {
        sqlx::query("UPDATE activity_migration_objects SET attempts=?,inflight=1 WHERE ordinal=0")
            .bind(n)
            .execute(m.pool())
            .await
            .unwrap();
        if n < ATTEMPTS {
            sqlx::query("UPDATE activity_migration_objects SET inflight=0 WHERE ordinal=0")
                .execute(m.pool())
                .await
                .unwrap();
        }
    }
    assert_eq!(
        m.run(&Clock::new()).await,
        ("blocked".into(), Some("retry_exhausted".into()))
    );
    assert_eq!(m.target.puts_of(&first), 0);
    assert_eq!(
        m.scalar("SELECT inflight FROM activity_migration_objects WHERE ordinal=0")
            .await,
        0
    );
}

#[tokio::test]
async fn a_fourth_failure_blocks_durably_and_a_fifth_attempt_never_happens() {
    let m = migrating((0, 0)).await;
    let (id, _) = m.owner.apply(&migration()).await.unwrap();
    m.target.fail([ActivityError::Storage; 4]);
    let clock = Clock::new();
    assert_eq!(
        m.run(&clock).await,
        ("blocked".into(), Some("retry_exhausted".into()))
    );
    assert_eq!(m.target.objects(), 0);
    for _ in 0..2 {
        // Restarts and further runs neither reset the count nor try again.
        let again = Clock::new();
        assert_eq!(m.run(&again).await.1.as_deref(), Some("retry_exhausted"));
        assert!(again.waits.lock().unwrap().is_empty());
    }
    assert_eq!(m.target.puts.lock().unwrap().len(), 0);
    assert_eq!(m.target.faults.lock().unwrap().len(), 0);
    assert_eq!(
        m.scalar("SELECT max(attempts) FROM activity_migration_objects")
            .await,
        4
    );
    assert!(
        sqlx::query("UPDATE activity_migration_objects SET attempts=0 WHERE ordinal=0")
            .execute(m.pool())
            .await
            .is_err(),
        "the count cannot be reset"
    );
    // A blocked migration holds the project until the Owner cancels it.
    assert!(m.owner.apply(&migration()).await.is_err());
    m.owner
        .apply(&StorageRequest::Cancel {
            migration: id.clone(),
        })
        .await
        .unwrap();
    assert_eq!(m.events("migration_cancelled").await, 1);
    assert!(
        m.archive
            .migrate(&m.a.f.op.store, &clock)
            .await
            .unwrap()
            .is_empty()
    );
    m.owner.apply(&migration()).await.unwrap();
    assert_eq!(m.run(&Clock::new()).await.0, "completed_verified");
}

#[tokio::test]
async fn insufficient_budget_pauses_and_an_owner_increase_resumes_without_recopying() {
    // Each attempt may cost 10 + 5; the Owner approves 4 × 9 × 15 = 540 at most.
    let m = migrating((10, 5)).await;
    m.owner.budget(0, 0, 45).await;
    let (id, manifest) = m.owner.apply(&migration()).await.unwrap();
    assert_eq!(manifest.unwrap().ceiling, 540);
    let clock = Clock::new();
    assert_eq!(
        m.run(&clock).await,
        ("paused_budget".into(), Some("budget".into()))
    );
    assert_eq!(m.target.objects(), 3);
    assert_eq!(m.events("paused_budget").await, 1);
    // Settled at the bound: nothing unaccounted, nothing still held.
    let snapshot =
        m.a.f
            .op
            .store
            .financial_snapshot(&m.a.project)
            .await
            .unwrap();
    assert_eq!(snapshot.settled.total().unwrap().minor_units(), 45);
    assert_eq!(snapshot.held.total().unwrap().minor_units(), 0);
    // A later run without more budget still pauses and writes nothing.
    assert_eq!(m.run(&clock).await.0, "paused_budget");
    assert_eq!(m.target.objects(), 3);
    m.owner.budget(1, 45, 500).await;
    assert_eq!(m.run(&clock).await.0, "completed_verified");
    assert_eq!(m.target.puts.lock().unwrap().len(), 9, "each object once");
    assert_eq!(m.events("resumed").await, 1);
    let snapshot =
        m.a.f
            .op
            .store
            .financial_snapshot(&m.a.project)
            .await
            .unwrap();
    assert_eq!(snapshot.settled.total().unwrap().minor_units(), 135);
    assert_eq!(
        m.scalar(&format!(
            "SELECT reserved FROM activity_migrations WHERE migration_id='{id}'"
        ))
        .await,
        135
    );
}

#[tokio::test]
async fn the_migration_ceiling_is_a_separate_bound_from_the_project_budget() {
    let m = migrating((10, 5)).await;
    m.owner.budget(0, 0, 10_000).await;
    m.owner.apply(&migration()).await.unwrap();
    // Headroom remains in the project, but not within what the Owner approved for
    // this migration (540): 530 + 15 would exceed it.
    sqlx::query("UPDATE activity_migrations SET reserved=530")
        .execute(m.pool())
        .await
        .unwrap();
    assert_eq!(
        m.run(&Clock::new()).await,
        ("paused_budget".into(), Some("migration_ceiling".into()))
    );
    assert_eq!(m.target.objects(), 0);
}

#[tokio::test]
async fn altered_destination_or_source_blocks_without_any_automatic_retry() {
    for altered in ["destination", "source"] {
        let m = migrating((0, 0)).await;
        m.owner.apply(&migration()).await.unwrap();
        let first = m.first_name().await;
        let (reason, attempts) = if altered == "destination" {
            m.target
                .inner
                .0
                .lock()
                .unwrap()
                .insert(first.clone(), b"forged".to_vec());
            ("destination_mismatch", 1)
        } else {
            m.primary
                .0
                .lock()
                .unwrap()
                .insert(first.clone(), b"changed".to_vec());
            ("source_changed", 1)
        };
        assert_eq!(
            m.run(&Clock::new()).await,
            ("blocked".into(), Some(reason.into())),
            "{altered}"
        );
        assert_eq!(m.target.puts_of(&first), 0, "{altered}");
        // Nothing after the altered object is copied, and it is not counted verified.
        assert_eq!(m.target.objects(), usize::from(altered == "destination"));
        assert_eq!(m.events("object_verified").await, 0, "{altered}");
        assert_eq!(
            m.scalar("SELECT attempts FROM activity_migration_objects WHERE ordinal=0")
                .await,
            attempts
        );
        assert_eq!(m.home().await, "primary", "{altered}");
    }
}

#[tokio::test]
async fn a_withdrawn_target_or_owner_blocks_the_resume() {
    for withdrawn in ["target", "owner"] {
        let m = migrating((0, 0)).await;
        m.owner.apply(&migration()).await.unwrap();
        m.target.fail([ActivityError::Storage]);
        let impatient = Clock {
            patient: false,
            ..Clock::new()
        };
        assert_eq!(m.run(&impatient).await.0, "paused_retryable");
        let archive = if withdrawn == "target" {
            let key = m.a.f.op.bootstrap.load_existing().await.unwrap();
            // The administrator no longer allows it; no other target is used.
            ActivityArchive::new(
                m.primary.clone(),
                m.primary.clone(),
                m.signer.public(),
                &key,
            )
        } else {
            m.owner.transfer_ownership().await;
            let key = m.a.f.op.bootstrap.load_existing().await.unwrap();
            ActivityArchive::new(
                m.primary.clone(),
                m.primary.clone(),
                m.signer.public(),
                &key,
            )
            .with_target(SECONDARY, m.target.clone(), m.target.clone())
            .unwrap()
        };
        let report = archive
            .migrate(&m.a.f.op.store, &Clock::new())
            .await
            .unwrap();
        let reason = if withdrawn == "target" {
            "target_not_allowed"
        } else {
            "owner_authority"
        };
        assert_eq!(report[0].state, "blocked", "{withdrawn}");
        assert_eq!(report[0].reason.as_deref(), Some(reason));
        assert_eq!(m.target.objects(), 0);
    }
}

#[tokio::test]
async fn a_stale_run_cannot_record_progress_after_another_run_took_over() {
    let m = migrating((0, 0)).await;
    let (id, _) = m.owner.apply(&migration()).await.unwrap();
    m.target.fail([ActivityError::Storage]);
    let clock = Clock::new();
    *clock.takeover.lock().unwrap() = Some((m.pool().clone(), id));
    let report = m.archive.migrate(&m.a.f.op.store, &clock).await.unwrap();
    assert_eq!(report[0].state, "paused_retryable");
    assert_eq!(report[0].verified, 0, "the stale run recorded nothing");
    assert_eq!(m.target.objects(), 0);
    assert_eq!(m.run(&Clock::new()).await.0, "completed_verified");
    assert_eq!(m.events("object_verified").await, 9);
}

#[tokio::test]
async fn evidence_that_no_longer_holds_is_copied_again_before_completion() {
    let m = migrating((0, 0)).await;
    m.owner.apply(&migration()).await.unwrap();
    let first = m.first_name().await;
    let last: String = sqlx::query_scalar(
        "SELECT name FROM activity_migration_objects ORDER BY ordinal DESC LIMIT 1",
    )
    .fetch_one(m.pool())
    .await
    .unwrap();
    // The destination loses the first, already verified object while the last one
    // is written.
    *m.target.lose.lock().unwrap() = Some((last, first.clone()));
    assert_eq!(m.run(&Clock::new()).await.0, "completed_verified");
    assert_eq!(m.target.puts_of(&first), 2);
    assert_eq!(m.target.objects(), 9);
    assert_eq!(
        m.scalar("SELECT attempts FROM activity_migration_objects WHERE ordinal=0")
            .await,
        2,
        "the second copy is counted"
    );
}

#[tokio::test]
async fn evidence_altered_at_the_target_before_completion_blocks_it() {
    let m = migrating((0, 0)).await;
    m.owner.apply(&migration()).await.unwrap();
    let first = m.first_name().await;
    let last: String = sqlx::query_scalar(
        "SELECT name FROM activity_migration_objects ORDER BY ordinal DESC LIMIT 1",
    )
    .fetch_one(m.pool())
    .await
    .unwrap();
    *m.target.alter.lock().unwrap() = Some((last, first.clone()));
    assert_eq!(
        m.run(&Clock::new()).await,
        ("blocked".into(), Some("destination_mismatch".into()))
    );
    assert_eq!(m.target.puts_of(&first), 1);
    assert_eq!(m.home().await, "primary");
}

/// The installed host command over local directories, interrupted at each durable
/// boundary by SIGKILL and run again.
async fn directories() -> (Archived, ActivityOwner) {
    let mut a = archived().await;
    for name in ["archive-b", "checkpoints-b"] {
        let p = a.f.root.path().join(name);
        std::fs::create_dir(&p).unwrap();
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    a.f.op.close().await;
    let activity = a.f.config.activity.as_mut().unwrap();
    activity.targets.push(ActivityTarget {
        id: SECONDARY.into(),
        archive: a.f.root.path().join("archive-b"),
        checkpoints: a.f.root.path().join("checkpoints-b"),
    });
    a.f.op = HostOperator::open(a.f.config.clone()).await.unwrap();
    let t = now().unwrap();
    for n in 0..2 {
        a.events("project-a", n * 2, 2, t).await;
        a.run().await.unwrap();
    }
    let owner = activity_owner_on_existing(
        a.f.op.store.clone(),
        a.f.config.database.clone(),
        a.f.config.custody.clone(),
        a.project.clone(),
        a.f.op.activity().await.unwrap().unwrap(),
    )
    .await;
    (a, owner)
}
#[tokio::test]
async fn migration_crash_child() {
    let Ok(path) = std::env::var("ROLVYA_MIGRATION_CHILD") else {
        return;
    };
    let op = HostOperator::open(DeploymentConfig::load(Path::new(&path)).unwrap())
        .await
        .unwrap();
    op.migrate_activity().await.unwrap();
    panic!("requested crash boundary was not reached");
}
#[tokio::test]
async fn sigkill_at_each_boundary_resumes_without_loss_or_duplication() {
    use std::io::{BufRead, BufReader};
    for stage in [
        "migration-intent",
        "migration-written",
        "migration-recorded",
        "migration-verified",
    ] {
        let (a, owner) = directories().await;
        let source: Vec<_> = ["archive", "checkpoints"]
            .into_iter()
            .flat_map(|d| a.files(d))
            .map(|p| (p.clone(), std::fs::read(&p).unwrap()))
            .collect();
        owner.apply(&migration()).await.unwrap();
        let path = a.f.root.path().join("config/deployment.json");
        write_private(&path, &canonical(&a.f.config).unwrap());
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "controller_keys::operations::tests::migration::migration_crash_child",
                "--nocapture",
            ])
            .env("ROLVYA_MIGRATION_CHILD", &path)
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
        let report = a.f.op.migrate_activity().await.unwrap();
        assert_eq!(report.len(), 1, "{stage}");
        assert_eq!(report[0].state, "completed_verified", "{stage}");
        let objects = report[0].objects;
        assert_eq!(objects, 6, "{stage}");
        assert_eq!(report[0].verified, objects, "{stage}");
        // Each object exactly once, and no half-written file.
        let copied: Vec<_> = ["archive-b", "checkpoints-b"]
            .into_iter()
            .flat_map(|d| a.files(d))
            .collect();
        assert_eq!(copied.len() as i64, objects, "{stage}");
        assert!(
            copied
                .iter()
                .all(|p| !p.file_name().unwrap().to_str().unwrap().starts_with('.')),
            "{stage}"
        );
        let verified: Vec<(i64, i64)> = sqlx::query_as("SELECT ordinal,count(*) FROM activity_storage_events WHERE kind='object_verified' GROUP BY ordinal")
            .fetch_all(&a.f.op.store.pool)
            .await
            .unwrap();
        assert_eq!(verified.len() as i64, objects, "{stage}");
        assert!(verified.iter().all(|(_, n)| *n == 1), "{stage}");
        for (p, bytes) in &source {
            assert_eq!(&std::fs::read(p).unwrap(), bytes, "{stage}: source kept");
        }
        assert_eq!(a.problems().await, [], "{stage}");
        let status = owner.status().await;
        assert_eq!(status["home"], SECONDARY, "{stage}");
    }
}

#[tokio::test]
async fn nothing_is_copied_while_a_restore_is_unreconciled() {
    let (a, owner) = directories().await;
    owner.apply(&migration()).await.unwrap();
    sqlx::query("INSERT INTO controller_restore_holds VALUES(?,?,?,?)")
        .bind("a".repeat(64))
        .bind("b".repeat(64))
        .bind("c".repeat(64))
        .bind(now().unwrap())
        .execute(&a.f.op.store.pool)
        .await
        .unwrap();
    assert_eq!(
        a.f.op.migrate_activity().await.err(),
        Some(OperationError::RecoveryRequired)
    );
    assert!(a.files("archive-b").is_empty());
    let state: String = sqlx::query_scalar("SELECT state FROM activity_migrations")
        .fetch_one(&a.f.op.store.pool)
        .await
        .unwrap();
    assert_eq!(state, "ready");
}

#[test]
fn allowed_targets_are_named_once_and_use_their_own_directories() {
    let mut c = config();
    let target = |id: &str, archive: &str, checkpoints: &str| ActivityTarget {
        id: id.into(),
        archive: archive.into(),
        checkpoints: checkpoints.into(),
    };
    let base = ActivityConfig {
        archive: "/srv/rv-archive".into(),
        checkpoints: "/srv/rv-checkpoints".into(),
        public_key: "/etc/rolvya/a.pub".into(),
        public_key_sha256: "0".repeat(64),
        targets: vec![target("secondary", "/srv/b-archive", "/srv/b-checkpoints")],
    };
    c.activity = Some(base.clone());
    c.validate().unwrap();
    for bad in [
        vec![target("primary", "/srv/b-archive", "/srv/b-checkpoints")],
        vec![target("Secondary", "/srv/b-archive", "/srv/b-checkpoints")],
        vec![target("", "/srv/b-archive", "/srv/b-checkpoints")],
        vec![
            target("b", "/srv/b-archive", "/srv/b-checkpoints"),
            target("b", "/srv/c-archive", "/srv/c-checkpoints"),
        ],
        vec![target("b", "/srv/rv-archive", "/srv/b-checkpoints")],
        vec![target("b", "/srv/b-archive", "/srv/b-archive/x")],
        vec![target("b", "/srv/b-archive", "/var/lib/rolvya")],
        vec![target("b", "relative", "/srv/b-checkpoints")],
        (0..9)
            .map(|n| {
                target(
                    &format!("t{n}"),
                    &format!("/srv/a{n}"),
                    &format!("/srv/c{n}"),
                )
            })
            .collect(),
    ] {
        c.activity = Some(ActivityConfig {
            targets: bad,
            ..base.clone()
        });
        assert_eq!(c.validate(), Err(OperationError::InvalidConfiguration));
    }
}
