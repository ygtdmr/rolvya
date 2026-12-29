//! ADR 0015 as amended on 2026-12-27: unchanged databases and hourly thinning.
use super::*;

async fn points(f: &Fixture) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM controller_backup_points")
        .fetch_one(&f.op.store.pool)
        .await
        .unwrap()
}
async fn execute(f: &Fixture, sql: &'static str) {
    sqlx::raw_sql(sql).execute(&f.op.store.pool).await.unwrap();
}
/// Moves every recorded point and check `seconds` into the past.
async fn age(f: &Fixture, seconds: i64) {
    let mut c = f.op.store.pool.acquire().await.unwrap();
    let trigger: String =
        sqlx::query_scalar("SELECT sql FROM sqlite_schema WHERE name='controller_backup_update'")
            .fetch_one(&mut *c)
            .await
            .unwrap();
    for sql in [
        "DROP TRIGGER controller_backup_update".to_owned(),
        format!("UPDATE controller_backup_points SET recorded_at=recorded_at-{seconds}"),
        format!("UPDATE controller_backup_check SET checked_at=checked_at-{seconds}"),
        trigger,
    ] {
        sqlx::raw_sql(sqlx::AssertSqlSafe(sql))
            .execute(&mut *c)
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn a_frequent_backup_is_skipped_only_while_nothing_changed() {
    let f = Fixture::new().await;
    f.initialize().await;
    let frequent = || f.op.scheduled_backup(BackupClass::Frequent);
    assert!(!f.op.backup_current().await.unwrap());
    frequent().await.unwrap();
    assert_eq!(points(&f).await, 1);
    // Not due yet, whatever changed.
    execute(&f, "CREATE TABLE first(x)").await;
    frequent().await.unwrap();
    assert_eq!(points(&f).await, 1);
    age(&f, 901).await;
    assert!(!f.op.backup_current().await.unwrap());
    frequent().await.unwrap();
    assert_eq!(points(&f).await, 2);

    // The control loop's liveness is not a change. The point stays current for readiness.
    execute(&f, "INSERT INTO controller_runtime_heartbeat VALUES(1,'00000000000000000000000000000000','closed','running',1,1,0,0,NULL)").await;
    for _ in 0..3 {
        age(&f, 901).await;
        assert!(!f.op.backup_current().await.unwrap());
        frequent().await.unwrap();
        assert_eq!(points(&f).await, 2);
        assert!(f.op.backup_current().await.unwrap());
    }
    // The check itself counts for the schedule, so the next one is a full interval later.
    execute(&f, "INSERT INTO first VALUES(1)").await;
    frequent().await.unwrap();
    assert_eq!(points(&f).await, 2);
    age(&f, 901).await;
    frequent().await.unwrap();
    assert_eq!(points(&f).await, 3);

    // Same row count, other content.
    execute(&f, "UPDATE first SET x=2").await;
    age(&f, 901).await;
    frequent().await.unwrap();
    assert_eq!(points(&f).await, 4);
    // A host operation that only leaves an event.
    f.op.event("kit", "key_export_prepared", &[1; 32], None)
        .await
        .unwrap();
    age(&f, 901).await;
    frequent().await.unwrap();
    assert_eq!(points(&f).await, 5);
    // An explicit backup never depends on changes.
    f.op.backup(BackupClass::Frequent).await.unwrap();
    assert_eq!(points(&f).await, 6);
    f.op.close().await;
}
/// Two one-minute loops follow the schedule: the backup itself and its copy off the host.
/// Both must fit before the point is 15 minutes old, so readiness never sees a gap either.
#[tokio::test]
async fn the_next_frequent_backup_starts_early_enough_for_its_copy() {
    let f = Fixture::new().await;
    f.initialize().await;
    f.op.scheduled_backup(BackupClass::Frequent).await.unwrap();
    execute(&f, "CREATE TABLE first(x)").await;
    age(&f, 700).await;
    f.op.scheduled_backup(BackupClass::Frequent).await.unwrap();
    assert_eq!(points(&f).await, 1);
    age(&f, 80).await;
    assert!(f.op.backup_current().await.unwrap());
    f.op.scheduled_backup(BackupClass::Frequent).await.unwrap();
    assert_eq!(points(&f).await, 2);
    f.op.close().await;
}
#[tokio::test]
async fn a_damaged_or_missing_point_is_replaced_although_nothing_changed() {
    let f = Fixture::new().await;
    f.initialize().await;
    for (expected, damage) in [(2, true), (3, false)] {
        let point = f.op.backup(BackupClass::Frequent).await.unwrap();
        let path = f
            .config
            .backup_destination
            .join(format!("{}.rvbackup", point.id));
        if damage {
            let mut bytes = std::fs::read(&path).unwrap();
            *bytes.last_mut().unwrap() ^= 1;
            std::fs::write(&path, bytes).unwrap();
        } else {
            std::fs::remove_file(&path).unwrap();
        }
        assert!(!f.op.backup_current().await.unwrap());
        assert!(!f.op.unchanged_since_backup().await.unwrap());
        age(&f, 901).await;
        f.op.scheduled_backup(BackupClass::Frequent).await.unwrap();
        assert!(f.op.backup_current().await.unwrap());
        assert!(points(&f).await >= expected);
    }
    assert_eq!(points(&f).await, 4);
    f.op.close().await;
}
#[tokio::test]
async fn a_daily_backup_is_taken_without_changes_and_covers_the_frequent_one() {
    let f = Fixture::new().await;
    f.initialize().await;
    f.op.scheduled_backup(BackupClass::Daily).await.unwrap();
    f.op.scheduled_backup(BackupClass::Daily).await.unwrap();
    assert_eq!(points(&f).await, 1);
    // An identical daily point exists, so no frequent copy is needed.
    f.op.scheduled_backup(BackupClass::Frequent).await.unwrap();
    assert_eq!(points(&f).await, 1);
    age(&f, 86401).await;
    f.op.scheduled_backup(BackupClass::Daily).await.unwrap();
    assert_eq!(points(&f).await, 2);
    f.op.close().await;
}
#[tokio::test]
async fn frequent_points_older_than_a_day_are_thinned_to_the_newest_of_each_hour() {
    let f = Fixture::new().await;
    f.initialize().await;
    let source = f.op.backup(BackupClass::Frequent).await.unwrap().id;
    let hour = now().unwrap() / 3600 * 3600;
    let mut at = std::collections::BTreeMap::new();
    for (name, class, hours, minutes) in [
        ("today-a", BackupClass::Frequent, 3, 0),
        ("today-b", BackupClass::Frequent, 3, 15),
        ("old-a", BackupClass::Frequent, 30, 0),
        ("old-b", BackupClass::Frequent, 30, 15),
        ("old-c", BackupClass::Frequent, 30, 45),
        ("lone", BackupClass::Frequent, 40, 30),
        ("week-a", BackupClass::Frequent, 6 * 24, 0),
        ("week-b", BackupClass::Frequent, 6 * 24, 59),
        ("expired", BackupClass::Frequent, 8 * 24, 0),
    ] {
        let recorded = hour - hours * 3600 + minutes * 60;
        at.insert(name, aged_point(&f, class, &source, recorded).await);
    }
    let path = |id: &str| f.config.backup_destination.join(format!("{id}.rvbackup"));
    // A damaged keeper blocks the deletion of the points it would replace.
    let keeper = path(&at["old-c"]);
    let intact = std::fs::read(&keeper).unwrap();
    std::fs::write(&keeper, b"damaged").unwrap();
    assert!(f.op.retain_backups().await.is_err());
    assert!(path(&at["old-a"]).exists() && path(&at["old-b"]).exists());
    std::fs::write(&keeper, intact).unwrap();

    assert_eq!(f.op.retain_backups().await, Ok(4));
    let left: Vec<_> = at.iter().filter(|(_, id)| path(id).exists()).collect();
    let left: Vec<_> = left.iter().map(|(name, _)| **name).collect();
    assert_eq!(left, ["lone", "old-c", "today-a", "today-b", "week-b"]);
    assert!(path(&source).exists());
    assert_eq!(f.op.retain_backups().await, Ok(0));
    f.op.close().await;
}
