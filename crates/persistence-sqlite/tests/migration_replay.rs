mod common;
use common::*;
use rolvya_domain::ids::ProjectId;
use rolvya_persistence_sqlite::finance::{
    EvidenceRef, FinancialCommand, FinancialRequest, OwnerProof,
};
use rolvya_persistence_sqlite::*;
use rolvya_plan_validator::Limits;
use sqlx::migrate::Migrator;

#[tokio::test]
async fn migrations_replay_reopen_and_consistent_snapshot_restore() {
    let f = Fixture::new().await;
    let receipt = f.activate().await.unwrap();
    let snapshot = f.directory.path().join("snapshot.sqlite");
    f.store.snapshot(&snapshot).await.unwrap();
    assert_eq!(
        f.store.snapshot(&snapshot).await.unwrap_err(),
        StoreError::SnapshotExists
    );
    let restored = PlanStore::open(&snapshot).await.unwrap();
    restored.check_integrity().await.unwrap();
    let plan = restored
        .load(&f.content.key, &SyntheticPolicy, Limits::default())
        .await
        .unwrap();
    assert!(plan.active);
    assert_eq!(plan.revision, f.revision);
    assert_eq!(
        restored
            .activate(
                &f.revision,
                &request(),
                &owner(),
                &OwnerPolicy,
                &SyntheticPolicy,
                Limits::default()
            )
            .await
            .unwrap(),
        receipt
    );
    restored.close().await;
    let reopened = PlanStore::open(&snapshot).await.unwrap();
    reopened.check_integrity().await.unwrap();
    let raw = f.raw().await;
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM _sqlx_migrations WHERE success=1")
            .fetch_one(&raw)
            .await
            .unwrap(),
        36
    );
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT sqlite_version()")
            .fetch_one(&raw)
            .await
            .unwrap()
            .split('.')
            .next(),
        Some("3")
    );
}
#[tokio::test]
async fn checksum_mismatch_and_unknown_migration_versions_fail_without_resetting_data() {
    for alteration in [
        "UPDATE _sqlx_migrations SET checksum=X'00'",
        "UPDATE _sqlx_migrations SET version=999 WHERE version=1",
    ] {
        let f = Fixture::new().await;
        let raw = f.raw().await;
        sqlx::query(alteration).execute(&raw).await.unwrap();
        raw.close().await;
        f.store.close().await;
        assert_eq!(
            PlanStore::open(&f.path).await.unwrap_err(),
            StoreError::Migration
        );
        let raw = f.raw().await;
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM tasks")
                .fetch_one(&raw)
                .await
                .unwrap(),
            3
        );
    }
}
#[tokio::test]
async fn unknown_schema_is_not_silently_adopted() {
    let f = Fixture::new().await;
    f.store.close().await;
    let raw = f.raw().await;
    sqlx::query("DROP TABLE _sqlx_migrations")
        .execute(&raw)
        .await
        .unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, String>("PRAGMA journal_mode=DELETE")
            .fetch_one(&raw)
            .await
            .unwrap(),
        "delete"
    );
    raw.close().await;
    assert_eq!(
        PlanStore::open(&f.path).await.unwrap_err(),
        StoreError::UnknownDatabase
    );
    let raw = f.raw().await;
    assert_eq!(
        sqlx::query_scalar::<_, String>("PRAGMA journal_mode")
            .fetch_one(&raw)
            .await
            .unwrap(),
        "delete",
        "refusing an unrelated schema must not convert its journal"
    );
}

#[tokio::test]
async fn failed_migration_rolls_back_ddl_and_data() {
    let f = Fixture::new().await;
    let raw = f.raw().await;
    let scripts = tempfile::tempdir().unwrap();
    std::fs::write(scripts.path().join("0037_injected_failure.sql"),"CREATE TABLE should_rollback(value TEXT); INSERT INTO should_rollback VALUES ('temporary'); SELECT absent_column FROM absent_table;").unwrap();
    // Replay real migrations, then verify failing v29 executes and rolls back atomically.
    std::fs::write(
        scripts.path().join("0001_plan_store.sql"),
        include_str!("../migrations/0001_plan_store.sql"),
    )
    .unwrap();
    std::fs::write(
        scripts.path().join("0002_financial_ledger.sql"),
        include_str!("../migrations/0002_financial_ledger.sql"),
    )
    .unwrap();
    std::fs::write(
        scripts.path().join("0003_scheduler_admission.sql"),
        include_str!("../migrations/0003_scheduler_admission.sql"),
    )
    .unwrap();
    std::fs::write(
        scripts.path().join("0004_durable_worker_control.sql"),
        include_str!("../migrations/0004_durable_worker_control.sql"),
    )
    .unwrap();
    std::fs::write(
        scripts.path().join("0005_synthetic_orchestration.sql"),
        include_str!("../migrations/0005_synthetic_orchestration.sql"),
    )
    .unwrap();
    std::fs::write(
        scripts.path().join("0006_controller_key_bootstrap.sql"),
        include_str!("../migrations/0006_controller_key_bootstrap.sql"),
    )
    .unwrap();
    std::fs::write(
        scripts.path().join("0007_secret_broker.sql"),
        include_str!("../migrations/0007_secret_broker.sql"),
    )
    .unwrap();
    std::fs::write(
        scripts.path().join("0008_human_primary_authentication.sql"),
        include_str!("../migrations/0008_human_primary_authentication.sql"),
    )
    .unwrap();
    std::fs::write(
        scripts.path().join("0009_human_sessions_totp.sql"),
        include_str!("../migrations/0009_human_sessions_totp.sql"),
    )
    .unwrap();
    std::fs::write(
        scripts.path().join("0010_human_owner_authorization.sql"),
        include_str!("../migrations/0010_human_owner_authorization.sql"),
    )
    .unwrap();
    std::fs::write(
        scripts.path().join("0011_worker_credential_authority.sql"),
        include_str!("../migrations/0011_worker_credential_authority.sql"),
    )
    .unwrap();
    std::fs::write(
        scripts
            .path()
            .join("0012_provider_account_entitlements.sql"),
        include_str!("../migrations/0012_provider_account_entitlements.sql"),
    )
    .unwrap();
    std::fs::write(
        scripts.path().join("0013_aws_fargate_identity.sql"),
        include_str!("../migrations/0013_aws_fargate_identity.sql"),
    )
    .unwrap();
    std::fs::write(
        scripts.path().join("0014_aws_protected_bootstrap.sql"),
        include_str!("../migrations/0014_aws_protected_bootstrap.sql"),
    )
    .unwrap();
    std::fs::write(
        scripts.path().join("0015_aws_execution_lifecycle.sql"),
        include_str!("../migrations/0015_aws_execution_lifecycle.sql"),
    )
    .unwrap();
    std::fs::write(
        scripts.path().join("0016_github_trusted_publication.sql"),
        include_str!("../migrations/0016_github_trusted_publication.sql"),
    )
    .unwrap();
    std::fs::write(
        scripts.path().join("0017_coding_results.sql"),
        include_str!("../migrations/0017_coding_results.sql"),
    )
    .unwrap();
    std::fs::write(
        scripts.path().join("0018_coding_execution.sql"),
        include_str!("../migrations/0018_coding_execution.sql"),
    )
    .unwrap();
    std::fs::write(
        scripts.path().join("0019_fargate_verifier.sql"),
        include_str!("../migrations/0019_fargate_verifier.sql"),
    )
    .unwrap();
    std::fs::write(
        scripts.path().join("0020_coding_provider_execution.sql"),
        include_str!("../migrations/0020_coding_provider_execution.sql"),
    )
    .unwrap();
    std::fs::write(
        scripts.path().join("0021_human_browser_delivery.sql"),
        include_str!("../migrations/0021_human_browser_delivery.sql"),
    )
    .unwrap();
    std::fs::write(
        scripts.path().join("0022_operational_panel_indexes.sql"),
        include_str!("../migrations/0022_operational_panel_indexes.sql"),
    )
    .unwrap();
    std::fs::write(
        scripts.path().join("0023_controller_operations.sql"),
        include_str!("../migrations/0023_controller_operations.sql"),
    )
    .unwrap();
    std::fs::write(
        scripts.path().join("0024_provider_qualification.sql"),
        include_str!("../migrations/0024_provider_qualification.sql"),
    )
    .unwrap();
    std::fs::write(
        scripts.path().join("0025_controller_runtime.sql"),
        include_str!("../migrations/0025_controller_runtime.sql"),
    )
    .unwrap();
    std::fs::write(
        scripts.path().join("0026_activity_archive.sql"),
        include_str!("../migrations/0026_activity_archive.sql"),
    )
    .unwrap();
    std::fs::write(
        scripts.path().join("0027_kek_rotation.sql"),
        include_str!("../migrations/0027_kek_rotation.sql"),
    )
    .unwrap();
    std::fs::write(
        scripts.path().join("0028_activity_storage.sql"),
        include_str!("../migrations/0028_activity_storage.sql"),
    )
    .unwrap();
    std::fs::write(
        scripts.path().join("0029_plan_conversations.sql"),
        include_str!("../migrations/0029_plan_conversations.sql"),
    )
    .unwrap();
    std::fs::write(
        scripts.path().join("0030_email_link_and_code.sql"),
        include_str!("../migrations/0030_email_link_and_code.sql"),
    )
    .unwrap();
    std::fs::write(
        scripts.path().join("0031_backup_check.sql"),
        include_str!("../migrations/0031_backup_check.sql"),
    )
    .unwrap();
    std::fs::write(
        scripts.path().join("0032_project_profiles.sql"),
        include_str!("../migrations/0032_project_profiles.sql"),
    )
    .unwrap();
    std::fs::write(
        scripts.path().join("0033_backup_copies.sql"),
        include_str!("../migrations/0033_backup_copies.sql"),
    )
    .unwrap();
    std::fs::write(
        scripts.path().join("0034_restore_releases.sql"),
        include_str!("../migrations/0034_restore_releases.sql"),
    )
    .unwrap();
    std::fs::write(
        scripts.path().join("0035_aws_attempt_resources.sql"),
        include_str!("../migrations/0035_aws_attempt_resources.sql"),
    )
    .unwrap();
    std::fs::write(
        scripts.path().join("0036_model_permits.sql"),
        include_str!("../migrations/0036_model_permits.sql"),
    )
    .unwrap();
    let migrator = Migrator::new(scripts.path()).await.unwrap();
    let error = migrator.run(&raw).await.unwrap_err();
    assert!(
        matches!(error, sqlx::migrate::MigrateError::ExecuteMigration(_, 37)),
        "must execute the injected next migration, not reject migration metadata"
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM sqlite_schema WHERE name='should_rollback'"
        )
        .fetch_one(&raw)
        .await
        .unwrap(),
        0
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM tasks")
            .fetch_one(&raw)
            .await
            .unwrap(),
        3
    );
    f.store.close().await;
    raw.close().await;
    assert!(PlanStore::open(&f.path).await.is_ok());
}
#[tokio::test]
async fn foreign_key_corruption_is_detected_at_open() {
    let f = Fixture::new().await;
    let raw = f.raw().await;
    sqlx::query("PRAGMA foreign_keys=OFF")
        .execute(&raw)
        .await
        .unwrap();
    sqlx::query("INSERT INTO task_dependencies VALUES ('missing','plan',1,'a','b')")
        .execute(&raw)
        .await
        .unwrap();
    raw.close().await;
    f.store.close().await;
    assert_eq!(
        PlanStore::open(&f.path).await.unwrap_err(),
        StoreError::Integrity
    );
}
#[tokio::test]
async fn private_paths_and_snapshot_non_overwrite_are_enforced() {
    let f = Fixture::new().await;
    assert_eq!(
        f.store.snapshot(&f.path).await.unwrap_err(),
        StoreError::SnapshotExists
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::{PermissionsExt, symlink};
        assert_eq!(
            std::fs::metadata(&f.path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let link = f.directory.path().join("linked.sqlite");
        symlink(&f.path, &link).unwrap();
        assert_eq!(
            PlanStore::open(link).await.unwrap_err(),
            StoreError::InvalidPath
        );
        f.store.close().await;
        std::fs::set_permissions(&f.path, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(
            PlanStore::open(&f.path).await.unwrap_err(),
            StoreError::InvalidPath
        );
    }
}

#[tokio::test]
async fn real_v1_upgrade_preserves_projects_and_failed_v2_leaves_v1_intact() {
    use sqlx::sqlite::SqliteConnectOptions;
    for inject_failure in [false, true] {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("upgrade.sqlite");
        let mut options = std::fs::OpenOptions::new();
        options.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options.open(&path).unwrap();
        let raw = sqlx::SqlitePool::connect_with(
            SqliteConnectOptions::new()
                .filename(&path)
                .foreign_keys(true),
        )
        .await
        .unwrap();
        let scripts = tempfile::tempdir().unwrap();
        std::fs::write(
            scripts.path().join("0001_plan_store.sql"),
            include_str!("../migrations/0001_plan_store.sql"),
        )
        .unwrap();
        Migrator::new(scripts.path())
            .await
            .unwrap()
            .run(&raw)
            .await
            .unwrap();
        sqlx::query("INSERT INTO projects(project_id,owner_actor) VALUES ('legacy','owner')")
            .execute(&raw)
            .await
            .unwrap();
        if inject_failure {
            std::fs::write(
                scripts.path().join("0002_financial_ledger.sql"),
                format!(
                    "{}\nSELECT absent_column FROM absent_table;",
                    include_str!("../migrations/0002_financial_ledger.sql")
                ),
            )
            .unwrap();
            assert!(
                Migrator::new(scripts.path())
                    .await
                    .unwrap()
                    .run(&raw)
                    .await
                    .is_err()
            );
            assert_eq!(
                sqlx::query_scalar::<_, i64>(
                    "SELECT count(*) FROM sqlite_schema WHERE name='financial_events'"
                )
                .fetch_one(&raw)
                .await
                .unwrap(),
                0
            );
            assert_eq!(
                sqlx::query_scalar::<_, i64>("SELECT count(*) FROM _sqlx_migrations")
                    .fetch_one(&raw)
                    .await
                    .unwrap(),
                1
            );
        }
        raw.close().await;
        let upgraded = PlanStore::open(&path).await.unwrap();
        upgraded.check_integrity().await.unwrap();
        upgraded.close().await;
        let raw = sqlx::SqlitePool::connect_with(
            SqliteConnectOptions::new()
                .filename(&path)
                .foreign_keys(true),
        )
        .await
        .unwrap();
        assert_eq!(
            sqlx::query_scalar::<_, String>(
                "SELECT owner_actor FROM projects WHERE project_id='legacy'"
            )
            .fetch_one(&raw)
            .await
            .unwrap(),
            "owner"
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM _sqlx_migrations WHERE success=1")
                .fetch_one(&raw)
                .await
                .unwrap(),
            36
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM financial_events")
                .fetch_one(&raw)
                .await
                .unwrap(),
            0
        );
    }
}

#[tokio::test]
async fn v2_financial_data_survives_v3_and_failed_v3_rolls_back_before_repair() {
    use rolvya_persistence_sqlite::finance::*;
    use sqlx::sqlite::SqliteConnectOptions;
    for failing in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("v2.sqlite");
        let mut file = std::fs::OpenOptions::new();
        file.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            file.mode(0o600);
        }
        file.open(&db).unwrap();
        let raw = sqlx::SqlitePool::connect_with(
            SqliteConnectOptions::new().filename(&db).foreign_keys(true),
        )
        .await
        .unwrap();
        let scripts = tempfile::tempdir().unwrap();
        for (name, sql) in [
            (
                "0001_plan_store.sql",
                include_str!("../migrations/0001_plan_store.sql"),
            ),
            (
                "0002_financial_ledger.sql",
                include_str!("../migrations/0002_financial_ledger.sql"),
            ),
        ] {
            std::fs::write(scripts.path().join(name), sql).unwrap();
        }
        Migrator::new(scripts.path())
            .await
            .unwrap()
            .run(&raw)
            .await
            .unwrap();
        sqlx::query("INSERT INTO projects(project_id,owner_actor) VALUES ('legacy','owner')")
            .execute(&raw)
            .await
            .unwrap();
        sqlx::query("INSERT INTO financial_accounts VALUES ('legacy','USD')")
            .execute(&raw)
            .await
            .unwrap();
        let event:i64=sqlx::query_scalar("INSERT INTO financial_events(project_id,request_id,actor,recorded_at,kind,payload) VALUES ('legacy','approval','owner',1,'approval','{}') RETURNING sequence").fetch_one(&raw).await.unwrap();
        sqlx::query("INSERT INTO budget_approvals VALUES (?,'legacy',1,0,100,'legacy-proof',1)")
            .bind(event)
            .execute(&raw)
            .await
            .unwrap();
        let event:i64=sqlx::query_scalar("INSERT INTO financial_events(project_id,request_id,actor,recorded_at,kind,payload) VALUES ('legacy','reserve','owner',1,'reserve','{}') RETURNING sequence").fetch_one(&raw).await.unwrap();
        sqlx::query("INSERT INTO liability_revisions VALUES (?,'legacy','hold',1,0,0)")
            .bind(event)
            .execute(&raw)
            .await
            .unwrap();
        for category in ["ai_api", "compute", "storage", "transfer"] {
            sqlx::query("INSERT INTO financial_positions VALUES (?,?,0,10,0)")
                .bind(event)
                .bind(category)
                .execute(&raw)
                .await
                .unwrap();
        }
        if failing {
            std::fs::write(
                scripts.path().join("0003_scheduler_admission.sql"),
                format!(
                    "{}\nSELECT missing FROM absent;",
                    include_str!("../migrations/0003_scheduler_admission.sql")
                ),
            )
            .unwrap();
            assert!(
                Migrator::new(scripts.path())
                    .await
                    .unwrap()
                    .run(&raw)
                    .await
                    .is_err()
            );
            assert_eq!(
                sqlx::query_scalar::<_, i64>(
                    "SELECT count(*) FROM sqlite_schema WHERE name='task_attempts'"
                )
                .fetch_one(&raw)
                .await
                .unwrap(),
                0
            );
            assert_eq!(
                sqlx::query_scalar::<_, i64>("SELECT count(*) FROM _sqlx_migrations")
                    .fetch_one(&raw)
                    .await
                    .unwrap(),
                2
            );
        }
        raw.close().await;
        let store = PlanStore::open(&db).await.unwrap();
        let project = rolvya_domain::ids::ProjectId::new("legacy").unwrap();
        let balance = store.financial_snapshot(&project).await.unwrap();
        assert_eq!(balance.ceiling.minor_units(), 100);
        assert_eq!(balance.held.total().unwrap().minor_units(), 40);
        assert_eq!(balance.headroom.minor_units(), 60);
        assert_eq!(balance.version, 1);
        assert_eq!(
            store
                .financial_liability(&project, &LiabilityId::new("hold").unwrap())
                .await
                .unwrap()
                .revision,
            1
        );
        store.check_integrity().await.unwrap();
    }
}

#[tokio::test]
async fn v8_human_records_survive_v9_and_failed_v9_restores_old_guards() {
    use sqlx::sqlite::SqliteConnectOptions;
    for fail_first in [false, true] {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("upgrade.sqlite");
        let mut options = std::fs::OpenOptions::new();
        options.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options.open(&path).unwrap();
        let raw = sqlx::SqlitePool::connect_with(
            SqliteConnectOptions::new()
                .filename(&path)
                .foreign_keys(true),
        )
        .await
        .unwrap();
        let scripts = tempfile::tempdir().unwrap();
        for entry in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/migrations")).unwrap()
        {
            let entry = entry.unwrap();
            let name = entry.file_name();
            if name.to_str().unwrap() < "0009" {
                std::fs::copy(entry.path(), scripts.path().join(name)).unwrap();
            }
        }
        Migrator::new(scripts.path())
            .await
            .unwrap()
            .run(&raw)
            .await
            .unwrap();
        let user = "a".repeat(32);
        sqlx::query("INSERT INTO human_users VALUES (?,'active',1,0,10000)")
            .bind(&user)
            .execute(&raw)
            .await
            .unwrap();
        sqlx::query("INSERT INTO human_emails VALUES (?,'legacy@example.invalid',1,1,1)")
            .bind(&user)
            .execute(&raw)
            .await
            .unwrap();
        sqlx::query("INSERT INTO human_login_policy VALUES (1,1,1,1)")
            .execute(&raw)
            .await
            .unwrap();
        // Inert schema fixture, deliberately not an authenticated primary proof.
        sqlx::query("INSERT INTO human_authentications VALUES ('legacy-proof',?,'magic_link',1,1,1,10000,0,'legacy-challenge',zeroblob(32))")
            .bind(&user).execute(&raw).await.unwrap();
        let migration = include_str!("../migrations/0009_human_sessions_totp.sql");
        let next = scripts.path().join("0009_human_sessions_totp.sql");
        if fail_first {
            std::fs::write(
                &next,
                format!("{migration}\nSELECT absent_column FROM absent_table;"),
            )
            .unwrap();
            assert!(
                Migrator::new(scripts.path())
                    .await
                    .unwrap()
                    .run(&raw)
                    .await
                    .is_err()
            );
            assert_eq!(
                sqlx::query_scalar::<_, i64>("SELECT count(*) FROM _sqlx_migrations")
                    .fetch_one(&raw)
                    .await
                    .unwrap(),
                8
            );
            assert_eq!(
                sqlx::query_scalar::<_, i64>(
                    "SELECT count(*) FROM sqlite_schema WHERE name='human_sessions'"
                )
                .fetch_one(&raw)
                .await
                .unwrap(),
                0
            );
            // The replaced v8 trigger must also have rolled back.
            let trigger: String =
                sqlx::query_scalar("SELECT sql FROM sqlite_schema WHERE name='human_user_update'")
                    .fetch_one(&raw)
                    .await
                    .unwrap();
            assert!(!trigger.contains("human_factors"));
        }
        std::fs::write(&next, migration).unwrap();
        Migrator::new(scripts.path())
            .await
            .unwrap()
            .run(&raw)
            .await
            .unwrap();
        assert_eq!(
            sqlx::query_scalar::<_, String>("SELECT user_id FROM human_users")
                .fetch_one(&raw)
                .await
                .unwrap(),
            user
        );
        assert_eq!(
            sqlx::query_scalar::<_, String>("SELECT address FROM human_emails")
                .fetch_one(&raw)
                .await
                .unwrap(),
            "legacy@example.invalid"
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM human_authentications")
                .fetch_one(&raw)
                .await
                .unwrap(),
            1
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM human_primary_context")
                .fetch_one(&raw)
                .await
                .unwrap(),
            0
        );
        assert!(
            sqlx::query("UPDATE human_users SET factor_required=1,security_epoch=2")
                .execute(&raw)
                .await
                .is_err()
        );
        assert!(
            sqlx::query("DELETE FROM human_authentications")
                .execute(&raw)
                .await
                .is_err()
        );
        assert!(
            sqlx::query("PRAGMA foreign_key_check")
                .fetch_all(&raw)
                .await
                .unwrap()
                .is_empty()
        );
        raw.close().await;
        let upgraded = PlanStore::open(&path).await.unwrap();
        upgraded.check_integrity().await.unwrap();
    }
}

#[tokio::test]
async fn v9_humans_sessions_and_accounting_upgrade_without_implicit_owner_binding() {
    use sqlx::sqlite::SqliteConnectOptions;
    for fail_first in [false, true] {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("upgrade.sqlite");
        let mut options = std::fs::OpenOptions::new();
        options.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options.open(&path).unwrap();
        let raw = sqlx::SqlitePool::connect_with(
            SqliteConnectOptions::new()
                .filename(&path)
                .foreign_keys(true),
        )
        .await
        .unwrap();
        let scripts = tempfile::tempdir().unwrap();
        for e in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/migrations")).unwrap() {
            let e = e.unwrap();
            if e.file_name().to_str().unwrap() < "0010" {
                std::fs::copy(e.path(), scripts.path().join(e.file_name())).unwrap();
            }
        }
        Migrator::new(scripts.path())
            .await
            .unwrap()
            .run(&raw)
            .await
            .unwrap();
        // Inert historical schema fixtures: no authenticated human proof or session.
        let user = "a".repeat(32);
        let session = "b".repeat(32);
        let project = ProjectId::new("legacy-project").unwrap();
        sqlx::query("INSERT INTO projects(project_id,owner_actor) VALUES(?,?)")
            .bind(project.as_str())
            .bind(&user)
            .execute(&raw)
            .await
            .unwrap();
        sqlx::query("INSERT INTO human_users VALUES(?,'active',1,0,10000)")
            .bind(&user)
            .execute(&raw)
            .await
            .unwrap();
        sqlx::query("INSERT INTO human_emails VALUES(?,'legacy@example.invalid',1,1,1)")
            .bind(&user)
            .execute(&raw)
            .await
            .unwrap();
        sqlx::query("INSERT INTO human_login_policy VALUES(1,1,1,1)")
            .execute(&raw)
            .await
            .unwrap();
        sqlx::query("INSERT INTO human_authentications VALUES('legacy-primary',?,'magic_link',1,1,1,10000,0,'legacy-email',zeroblob(32))").bind(&user).execute(&raw).await.unwrap();
        sqlx::query("INSERT INTO human_sessions VALUES(?,?,'legacy-primary',1,1,1,1,'magic_link','primary',zeroblob(32),'synthetic-v9',10000,7786000,10000,10000,1,NULL,zeroblob(32))").bind(&session).bind(&user).execute(&raw).await.unwrap();
        sqlx::query("INSERT INTO financial_accounts VALUES(?,'USD')")
            .bind(project.as_str())
            .execute(&raw)
            .await
            .unwrap();
        let request = FinancialRequest {
            project: project.clone(),
            request_id: RequestId::new("legacy-budget").unwrap(),
            actor: PrincipalId::new(user.clone()).unwrap(),
            reason: "Inert historical accounting fixture".to_owned(),
            command: FinancialCommand::Approve {
                expected_version: 0,
                new_ceiling: rolvya_domain::money::Money::new(
                    100,
                    rolvya_domain::money::Currency::new("USD").unwrap(),
                )
                .unwrap(),
                proof: OwnerProof {
                    reference: EvidenceRef::new("legacy-budget-evidence").unwrap(),
                    verified_at: 10000,
                },
            },
        };
        let payload =
            serde_json::to_string(&serde_json::json!({"format":1,"request":request})).unwrap();
        let event:i64=sqlx::query_scalar("INSERT INTO financial_events(project_id,request_id,actor,recorded_at,kind,payload) VALUES(?,'legacy-budget',?,10000,'approval',?) RETURNING sequence").bind(project.as_str()).bind(&user).bind(&payload).fetch_one(&raw).await.unwrap();
        sqlx::query(
            "INSERT INTO budget_approvals VALUES(?,?,1,0,100,'legacy-budget-evidence',10000)",
        )
        .bind(event)
        .bind(project.as_str())
        .execute(&raw)
        .await
        .unwrap();
        let migration = include_str!("../migrations/0010_human_owner_authorization.sql");
        let next = scripts.path().join("0010_human_owner_authorization.sql");
        if fail_first {
            std::fs::write(
                &next,
                format!("{migration}\nSELECT absent_column FROM absent_table;"),
            )
            .unwrap();
            assert!(
                Migrator::new(scripts.path())
                    .await
                    .unwrap()
                    .run(&raw)
                    .await
                    .is_err()
            );
            assert_eq!(
                sqlx::query_scalar::<_, i64>("SELECT count(*) FROM _sqlx_migrations")
                    .fetch_one(&raw)
                    .await
                    .unwrap(),
                9
            );
            assert_eq!(
                sqlx::query_scalar::<_, i64>(
                    "SELECT count(*) FROM sqlite_schema WHERE name='human_memberships'"
                )
                .fetch_one(&raw)
                .await
                .unwrap(),
                0
            );
            assert_eq!(
                sqlx::query_scalar::<_, String>("SELECT payload FROM financial_events")
                    .fetch_one(&raw)
                    .await
                    .unwrap(),
                payload
            );
        }
        std::fs::write(&next, migration).unwrap();
        Migrator::new(scripts.path())
            .await
            .unwrap()
            .run(&raw)
            .await
            .unwrap();
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM human_memberships")
                .fetch_one(&raw)
                .await
                .unwrap(),
            0
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM human_project_bindings")
                .fetch_one(&raw)
                .await
                .unwrap(),
            0
        );
        assert_eq!(
            sqlx::query_scalar::<_, String>("SELECT owner_actor FROM projects")
                .fetch_one(&raw)
                .await
                .unwrap(),
            user
        );
        assert_eq!(
            sqlx::query_scalar::<_, String>("SELECT session_id FROM human_sessions")
                .fetch_one(&raw)
                .await
                .unwrap(),
            session
        );
        assert_eq!(
            sqlx::query_scalar::<_, String>("SELECT payload FROM financial_events")
                .fetch_one(&raw)
                .await
                .unwrap(),
            payload
        );
        assert!(
            sqlx::query("DELETE FROM financial_events")
                .execute(&raw)
                .await
                .is_err()
        );
        assert!(
            sqlx::query("UPDATE human_sessions SET generation=0")
                .execute(&raw)
                .await
                .is_err()
        );
        raw.close().await;
        let upgraded = PlanStore::open(&path).await.unwrap();
        upgraded.check_integrity().await.unwrap();
        assert_eq!(
            upgraded
                .financial_snapshot(&project)
                .await
                .unwrap()
                .ceiling
                .minor_units(),
            100
        );
    }
}

#[tokio::test]
async fn populated_v11_upgrade_and_v12_failure_preserve_all_prior_authority_without_accounts() {
    use sqlx::sqlite::SqliteConnectOptions;
    for fail in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("v11.sqlite");
        let mut options = std::fs::OpenOptions::new();
        options.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options.open(&path).unwrap();
        let raw = sqlx::SqlitePool::connect_with(
            SqliteConnectOptions::new()
                .filename(&path)
                .foreign_keys(true),
        )
        .await
        .unwrap();
        let scripts = tempfile::tempdir().unwrap();
        for e in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/migrations")).unwrap() {
            let e = e.unwrap();
            if e.file_name().to_str().unwrap() < "0012" {
                std::fs::copy(e.path(), scripts.path().join(e.file_name())).unwrap();
            }
        }
        Migrator::new(scripts.path())
            .await
            .unwrap()
            .run(&raw)
            .await
            .unwrap();
        sqlx::query("INSERT INTO projects(project_id,owner_actor) VALUES('retained-project','legacy-owner')").execute(&raw).await.unwrap();
        let before: Vec<(String, String)> =
            sqlx::query_as("SELECT project_id,owner_actor FROM projects")
                .fetch_all(&raw)
                .await
                .unwrap();
        let next = scripts
            .path()
            .join("0012_provider_account_entitlements.sql");
        let migration = include_str!("../migrations/0012_provider_account_entitlements.sql");
        if fail {
            std::fs::write(
                &next,
                format!("{migration}\nSELECT missing_column FROM missing_table;"),
            )
            .unwrap();
            assert!(
                Migrator::new(scripts.path())
                    .await
                    .unwrap()
                    .run(&raw)
                    .await
                    .is_err()
            );
            assert_eq!(
                sqlx::query_scalar::<_, i64>("SELECT count(*) FROM _sqlx_migrations")
                    .fetch_one(&raw)
                    .await
                    .unwrap(),
                11
            );
            assert_eq!(
                sqlx::query_scalar::<_, i64>(
                    "SELECT count(*) FROM sqlite_schema WHERE name='provider_connections'"
                )
                .fetch_one(&raw)
                .await
                .unwrap(),
                0
            );
        }
        std::fs::write(&next, migration).unwrap();
        Migrator::new(scripts.path())
            .await
            .unwrap()
            .run(&raw)
            .await
            .unwrap();
        assert_eq!(
            sqlx::query_as::<_, (String, String)>("SELECT project_id,owner_actor FROM projects")
                .fetch_all(&raw)
                .await
                .unwrap(),
            before
        );
        for table in [
            "provider_connections",
            "provider_capacity_reservations",
            "provider_project_grants",
        ] {
            assert_eq!(
                sqlx::query_scalar::<_, i64>(sqlx::AssertSqlSafe(format!(
                    "SELECT count(*) FROM {table}"
                )))
                .fetch_one(&raw)
                .await
                .unwrap(),
                0
            );
        }
        raw.close().await;
        let store = PlanStore::open(&path).await.unwrap();
        store.check_integrity().await.unwrap();
    }
}

#[tokio::test]
async fn populated_v12_upgrade_and_v13_failure_preserve_prior_authority_without_cloud_grants() {
    use sqlx::sqlite::SqliteConnectOptions;
    for fail in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("v12.sqlite");
        let mut options = std::fs::OpenOptions::new();
        options.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options.open(&path).unwrap();
        let raw = sqlx::SqlitePool::connect_with(
            SqliteConnectOptions::new()
                .filename(&path)
                .foreign_keys(true),
        )
        .await
        .unwrap();
        let scripts = tempfile::tempdir().unwrap();
        for e in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/migrations")).unwrap() {
            let e = e.unwrap();
            if e.file_name().to_str().unwrap() < "0013" {
                std::fs::copy(e.path(), scripts.path().join(e.file_name())).unwrap();
            }
        }
        Migrator::new(scripts.path())
            .await
            .unwrap()
            .run(&raw)
            .await
            .unwrap();
        sqlx::query("INSERT INTO projects(project_id,owner_actor) VALUES('retained-project','legacy-owner')").execute(&raw).await.unwrap();
        let before: Vec<(String, String)> =
            sqlx::query_as("SELECT project_id,owner_actor FROM projects")
                .fetch_all(&raw)
                .await
                .unwrap();
        let next = scripts.path().join("0013_aws_fargate_identity.sql");
        let migration = include_str!("../migrations/0013_aws_fargate_identity.sql");
        if fail {
            std::fs::write(
                &next,
                format!("{migration}\nSELECT missing_column FROM missing_table;"),
            )
            .unwrap();
            assert!(
                Migrator::new(scripts.path())
                    .await
                    .unwrap()
                    .run(&raw)
                    .await
                    .is_err()
            );
            assert_eq!(
                sqlx::query_scalar::<_, i64>("SELECT count(*) FROM _sqlx_migrations")
                    .fetch_one(&raw)
                    .await
                    .unwrap(),
                12
            );
            assert_eq!(
                sqlx::query_scalar::<_, i64>(
                    "SELECT count(*) FROM sqlite_schema WHERE name='aws_infrastructure_accounts'"
                )
                .fetch_one(&raw)
                .await
                .unwrap(),
                0
            );
        }
        std::fs::write(&next, migration).unwrap();
        Migrator::new(scripts.path())
            .await
            .unwrap()
            .run(&raw)
            .await
            .unwrap();
        assert_eq!(
            sqlx::query_as::<_, (String, String)>("SELECT project_id,owner_actor FROM projects")
                .fetch_all(&raw)
                .await
                .unwrap(),
            before
        );
        for table in [
            "aws_infrastructure_accounts",
            "aws_execution_bindings",
            "aws_task_inspections",
        ] {
            assert_eq!(
                sqlx::query_scalar::<_, i64>(sqlx::AssertSqlSafe(format!(
                    "SELECT count(*) FROM {table}"
                )))
                .fetch_one(&raw)
                .await
                .unwrap(),
                0
            );
        }
        raw.close().await;
        let store = PlanStore::open(&path).await.unwrap();
        store.check_integrity().await.unwrap();
    }
}

#[tokio::test]
async fn populated_v13_upgrade_and_v14_failure_leave_core_authority_intact() {
    use sqlx::sqlite::SqliteConnectOptions;
    for fail in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("upgrade.sqlite");
        let raw = sqlx::SqlitePool::connect_with(
            SqliteConnectOptions::new()
                .filename(&path)
                .create_if_missing(true)
                .foreign_keys(true),
        )
        .await
        .unwrap();
        let scripts = tempfile::tempdir().unwrap();
        for entry in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/migrations")).unwrap()
        {
            let e = entry.unwrap();
            if e.file_name().to_str().unwrap() < "0014" {
                std::fs::copy(e.path(), scripts.path().join(e.file_name())).unwrap();
            }
        }
        Migrator::new(scripts.path())
            .await
            .unwrap()
            .run(&raw)
            .await
            .unwrap();
        sqlx::query("INSERT INTO projects(project_id,owner_actor) VALUES('retained-project','legacy-owner')").execute(&raw).await.unwrap();
        let migration = include_str!("../migrations/0014_aws_protected_bootstrap.sql");
        let next = scripts.path().join("0014_aws_protected_bootstrap.sql");
        if fail {
            std::fs::write(
                &next,
                format!("{migration}\nSELECT absent FROM missing_table;"),
            )
            .unwrap();
            assert!(
                Migrator::new(scripts.path())
                    .await
                    .unwrap()
                    .run(&raw)
                    .await
                    .is_err()
            );
            assert_eq!(
                sqlx::query_scalar::<_, i64>("SELECT count(*) FROM _sqlx_migrations")
                    .fetch_one(&raw)
                    .await
                    .unwrap(),
                13
            );
            assert_eq!(
                sqlx::query_scalar::<_, i64>(
                    "SELECT count(*) FROM sqlite_schema WHERE name='aws_protected_challenges'"
                )
                .fetch_one(&raw)
                .await
                .unwrap(),
                0
            );
        }
        std::fs::write(&next, migration).unwrap();
        Migrator::new(scripts.path())
            .await
            .unwrap()
            .run(&raw)
            .await
            .unwrap();
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM _sqlx_migrations")
                .fetch_one(&raw)
                .await
                .unwrap(),
            14
        );
        assert_eq!(
            sqlx::query_scalar::<_, String>(
                "SELECT owner_actor FROM projects WHERE project_id='retained-project'"
            )
            .fetch_one(&raw)
            .await
            .unwrap(),
            "legacy-owner"
        );
        assert_eq!(
            sqlx::query_scalar::<_, String>("PRAGMA integrity_check")
                .fetch_one(&raw)
                .await
                .unwrap(),
            "ok"
        );
        assert!(
            sqlx::query("PRAGMA foreign_key_check")
                .fetch_all(&raw)
                .await
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM aws_protected_challenges")
                .fetch_one(&raw)
                .await
                .unwrap(),
            0
        );
    }
}
#[tokio::test]
async fn populated_v14_upgrade_and_v15_failure_preserve_prior_data() {
    use sqlx::sqlite::SqliteConnectOptions;
    for fail in [false, true] {
        let root = tempfile::tempdir().unwrap();
        // Keep the populated-upgrade fixture private from creation, regardless
        // of the runner umask; PlanStore correctly rejects a broad raw DB file.
        let private = tempfile::NamedTempFile::new_in(root.path()).unwrap();
        let path = private.path().to_path_buf();
        let raw = sqlx::SqlitePool::connect_with(
            SqliteConnectOptions::new()
                .filename(&path)
                .create_if_missing(true)
                .foreign_keys(true),
        )
        .await
        .unwrap();
        let scripts = tempfile::tempdir().unwrap();
        for e in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/migrations")).unwrap() {
            let e = e.unwrap();
            if e.file_name().to_str().unwrap() < "0015" {
                std::fs::copy(e.path(), scripts.path().join(e.file_name())).unwrap();
            }
        }
        Migrator::new(scripts.path())
            .await
            .unwrap()
            .run(&raw)
            .await
            .unwrap();
        sqlx::query("INSERT INTO projects(project_id,owner_actor) VALUES('retained','legacy-never-a-human-owner')").execute(&raw).await.unwrap();
        let next = scripts.path().join("0015_aws_execution_lifecycle.sql");
        let sql = include_str!("../migrations/0015_aws_execution_lifecycle.sql");
        if fail {
            std::fs::write(
                &next,
                format!("{sql}\nSELECT nonexistent FROM missing_table;"),
            )
            .unwrap();
            assert!(
                Migrator::new(scripts.path())
                    .await
                    .unwrap()
                    .run(&raw)
                    .await
                    .is_err()
            );
            assert_eq!(
                sqlx::query_scalar::<_, i64>("SELECT count(*) FROM _sqlx_migrations")
                    .fetch_one(&raw)
                    .await
                    .unwrap(),
                14
            );
            assert_eq!(
                sqlx::query_scalar::<_, i64>(
                    "SELECT count(*) FROM sqlite_schema WHERE name='aws_launch_requests'"
                )
                .fetch_one(&raw)
                .await
                .unwrap(),
                0
            );
        }
        std::fs::write(&next, sql).unwrap();
        Migrator::new(scripts.path())
            .await
            .unwrap()
            .run(&raw)
            .await
            .unwrap();
        assert_eq!(
            sqlx::query_scalar::<_, String>(
                "SELECT owner_actor FROM projects WHERE project_id='retained'"
            )
            .fetch_one(&raw)
            .await
            .unwrap(),
            "legacy-never-a-human-owner"
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM _sqlx_migrations")
                .fetch_one(&raw)
                .await
                .unwrap(),
            15
        );
        assert!(
            sqlx::query("PRAGMA foreign_key_check")
                .fetch_all(&raw)
                .await
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            sqlx::query_scalar::<_, String>("PRAGMA integrity_check")
                .fetch_one(&raw)
                .await
                .unwrap(),
            "ok"
        );
        raw.close().await;
        PlanStore::open(path.as_path())
            .await
            .unwrap()
            .check_integrity()
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn v15_data_survives_v16_and_failed_git_migration_rolls_back() {
    for fail in [false, true] {
        let scripts = tempfile::tempdir().unwrap();
        for e in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/migrations")).unwrap() {
            let e = e.unwrap();
            if e.file_name().to_str().unwrap() < "0016" {
                std::fs::copy(e.path(), scripts.path().join(e.file_name())).unwrap();
            }
        }
        let path = tempfile::NamedTempFile::new().unwrap();
        let raw = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                sqlx::sqlite::SqliteConnectOptions::new()
                    .filename(path.path())
                    .foreign_keys(true),
            )
            .await
            .unwrap();
        Migrator::new(scripts.path())
            .await
            .unwrap()
            .run(&raw)
            .await
            .unwrap();
        sqlx::query("INSERT INTO projects(project_id,owner_actor) VALUES('git-upgrade','legacy-not-a-human')").execute(&raw).await.unwrap();
        let sql = include_str!("../migrations/0016_github_trusted_publication.sql");
        let next = scripts.path().join("0016_github_trusted_publication.sql");
        if fail {
            std::fs::write(&next, format!("{sql}\nSELECT bad FROM absent_table;")).unwrap();
            assert!(
                Migrator::new(scripts.path())
                    .await
                    .unwrap()
                    .run(&raw)
                    .await
                    .is_err()
            );
            assert_eq!(
                sqlx::query_scalar::<_, i64>("SELECT count(*) FROM _sqlx_migrations")
                    .fetch_one(&raw)
                    .await
                    .unwrap(),
                15
            );
            assert_eq!(
                sqlx::query_scalar::<_, i64>(
                    "SELECT count(*) FROM sqlite_schema WHERE name='git_bindings'"
                )
                .fetch_one(&raw)
                .await
                .unwrap(),
                0
            );
        }
        std::fs::write(next, sql).unwrap();
        Migrator::new(scripts.path())
            .await
            .unwrap()
            .run(&raw)
            .await
            .unwrap();
        assert_eq!(
            sqlx::query_scalar::<_, String>(
                "SELECT owner_actor FROM projects WHERE project_id='git-upgrade'"
            )
            .fetch_one(&raw)
            .await
            .unwrap(),
            "legacy-not-a-human"
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM _sqlx_migrations")
                .fetch_one(&raw)
                .await
                .unwrap(),
            16
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM git_bindings")
                .fetch_one(&raw)
                .await
                .unwrap(),
            0
        );
        raw.close().await;
        PlanStore::open(path.path())
            .await
            .unwrap()
            .check_integrity()
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn v16_data_survives_v17_coding_upgrade_and_injected_failure_rolls_back() {
    for fail in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let scripts = tempfile::tempdir().unwrap();
        for entry in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/migrations")).unwrap()
        {
            let e = entry.unwrap();
            if e.file_name().to_str().unwrap() < "0017" {
                std::fs::copy(e.path(), scripts.path().join(e.file_name())).unwrap();
            }
        }
        let raw = sqlx::SqlitePool::connect(&format!(
            "sqlite:{}?mode=rwc",
            dir.path().join("upgrade.sqlite").display()
        ))
        .await
        .unwrap();
        sqlx::query("PRAGMA foreign_keys=ON")
            .execute(&raw)
            .await
            .unwrap();
        Migrator::new(scripts.path())
            .await
            .unwrap()
            .run(&raw)
            .await
            .unwrap();
        sqlx::query("INSERT INTO projects(project_id,owner_actor) VALUES('coding-upgrade','legacy-not-a-human')").execute(&raw).await.unwrap();
        let sql = include_str!("../migrations/0017_coding_results.sql");
        let path = scripts.path().join("0017_coding_results.sql");
        std::fs::write(
            &path,
            if fail {
                format!("{sql}\nSELECT missing FROM absent;")
            } else {
                sql.into()
            },
        )
        .unwrap();
        let result = Migrator::new(scripts.path()).await.unwrap().run(&raw).await;
        if fail {
            assert!(matches!(
                result.unwrap_err(),
                sqlx::migrate::MigrateError::ExecuteMigration(_, 17)
            ));
            assert_eq!(
                sqlx::query_scalar::<_, i64>(
                    "SELECT count(*) FROM sqlite_schema WHERE name LIKE 'coding_%'"
                )
                .fetch_one(&raw)
                .await
                .unwrap(),
                0
            );
            std::fs::write(&path, sql).unwrap();
            Migrator::new(scripts.path())
                .await
                .unwrap()
                .run(&raw)
                .await
                .unwrap();
        } else {
            result.unwrap();
        }
        assert_eq!(
            sqlx::query_scalar::<_, String>(
                "SELECT owner_actor FROM projects WHERE project_id='coding-upgrade'"
            )
            .fetch_one(&raw)
            .await
            .unwrap(),
            "legacy-not-a-human"
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM _sqlx_migrations")
                .fetch_one(&raw)
                .await
                .unwrap(),
            17
        );
        assert!(
            sqlx::query("PRAGMA foreign_key_check")
                .fetch_all(&raw)
                .await
                .unwrap()
                .is_empty()
        );
        raw.close().await;
    }
}

#[tokio::test]
async fn v17_data_survives_v18_execution_upgrade_and_injected_failure_rolls_back() {
    for fail in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let scripts = tempfile::tempdir().unwrap();
        for entry in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/migrations")).unwrap()
        {
            let e = entry.unwrap();
            if e.file_name().to_str().unwrap() < "0018" {
                std::fs::copy(e.path(), scripts.path().join(e.file_name())).unwrap();
            }
        }
        let raw = sqlx::SqlitePool::connect(&format!(
            "sqlite:{}?mode=rwc",
            dir.path().join("upgrade.sqlite").display()
        ))
        .await
        .unwrap();
        sqlx::query("PRAGMA foreign_keys=ON")
            .execute(&raw)
            .await
            .unwrap();
        Migrator::new(scripts.path())
            .await
            .unwrap()
            .run(&raw)
            .await
            .unwrap();
        sqlx::query("INSERT INTO projects(project_id,owner_actor) VALUES('execution-upgrade','legacy-not-a-human')").execute(&raw).await.unwrap();
        let sql = include_str!("../migrations/0018_coding_execution.sql");
        let path = scripts.path().join("0018_coding_execution.sql");
        std::fs::write(
            &path,
            if fail {
                format!("{sql}\nSELECT missing FROM absent;")
            } else {
                sql.into()
            },
        )
        .unwrap();
        let result = Migrator::new(scripts.path()).await.unwrap().run(&raw).await;
        if fail {
            assert!(matches!(
                result.unwrap_err(),
                sqlx::migrate::MigrateError::ExecuteMigration(_, 18)
            ));
            assert_eq!(
                sqlx::query_scalar::<_, i64>(
                    "SELECT count(*) FROM sqlite_schema WHERE name='coding_work'"
                )
                .fetch_one(&raw)
                .await
                .unwrap(),
                0
            );
            std::fs::write(&path, sql).unwrap();
            Migrator::new(scripts.path())
                .await
                .unwrap()
                .run(&raw)
                .await
                .unwrap();
        } else {
            result.unwrap();
        }
        assert_eq!(
            sqlx::query_scalar::<_, String>(
                "SELECT owner_actor FROM projects WHERE project_id='execution-upgrade'"
            )
            .fetch_one(&raw)
            .await
            .unwrap(),
            "legacy-not-a-human"
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM _sqlx_migrations")
                .fetch_one(&raw)
                .await
                .unwrap(),
            18
        );
        assert!(
            sqlx::query("PRAGMA foreign_key_check")
                .fetch_all(&raw)
                .await
                .unwrap()
                .is_empty()
        );
        raw.close().await;
    }
}

#[tokio::test]
async fn verifier_and_coding_share_the_execution_journal_with_separate_purpose_keys() {
    let f = Fixture::new().await;
    let raw = f.raw().await;
    let columns: Vec<String> =
        sqlx::query_scalar("SELECT name FROM pragma_table_info('aws_launch_requests')")
            .fetch_all(&raw)
            .await
            .unwrap();
    assert!(
        columns.iter().any(|v| v == "purpose"),
        "independent verifier must not overwrite coding execution"
    );
    for table in ["aws_execution_events", "aws_sdk_receipts"] {
        let names: Vec<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            "SELECT name FROM pragma_table_info('{table}')"
        )))
        .fetch_all(&raw)
        .await
        .unwrap();
        assert!(names.iter().any(|v| v == "purpose"));
    }
    f.store.check_integrity().await.unwrap();
}

#[tokio::test]
async fn v18_data_survives_v19_fargate_verifier_upgrade_and_injected_failure_rolls_back() {
    for fail in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let scripts = tempfile::tempdir().unwrap();
        for entry in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/migrations")).unwrap()
        {
            let e = entry.unwrap();
            if e.file_name().to_str().unwrap() < "0019" {
                std::fs::copy(e.path(), scripts.path().join(e.file_name())).unwrap();
            }
        }
        let raw = sqlx::SqlitePool::connect(&format!(
            "sqlite:{}?mode=rwc",
            dir.path().join("upgrade.sqlite").display()
        ))
        .await
        .unwrap();
        sqlx::query("PRAGMA foreign_keys=ON")
            .execute(&raw)
            .await
            .unwrap();
        Migrator::new(scripts.path())
            .await
            .unwrap()
            .run(&raw)
            .await
            .unwrap();
        sqlx::query("INSERT INTO projects(project_id,owner_actor) VALUES('execution-upgrade','legacy-not-a-human')").execute(&raw).await.unwrap();
        let sql = include_str!("../migrations/0019_fargate_verifier.sql");
        let path = scripts.path().join("0019_fargate_verifier.sql");
        std::fs::write(
            &path,
            if fail {
                format!("{sql}\nSELECT missing FROM absent;")
            } else {
                sql.into()
            },
        )
        .unwrap();
        let result = Migrator::new(scripts.path()).await.unwrap().run(&raw).await;
        if fail {
            assert!(matches!(
                result.unwrap_err(),
                sqlx::migrate::MigrateError::ExecuteMigration(_, 19)
            ));
            assert_eq!(
                sqlx::query_scalar::<_, i64>(
                    "SELECT count(*) FROM sqlite_schema WHERE name='aws_verifier_bootstrap'"
                )
                .fetch_one(&raw)
                .await
                .unwrap(),
                0
            );
            std::fs::write(&path, sql).unwrap();
            Migrator::new(scripts.path())
                .await
                .unwrap()
                .run(&raw)
                .await
                .unwrap();
        } else {
            result.unwrap();
        }
        assert_eq!(
            sqlx::query_scalar::<_, String>(
                "SELECT owner_actor FROM projects WHERE project_id='execution-upgrade'"
            )
            .fetch_one(&raw)
            .await
            .unwrap(),
            "legacy-not-a-human"
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM _sqlx_migrations")
                .fetch_one(&raw)
                .await
                .unwrap(),
            19
        );
        assert!(
            sqlx::query("PRAGMA foreign_key_check")
                .fetch_all(&raw)
                .await
                .unwrap()
                .is_empty()
        );
        raw.close().await;
    }
}

#[tokio::test]
async fn aws_journal_purpose_upgrade_preserves_exact_legacy_records_and_macs_on_rollback() {
    for fail in [false, true] {
        let raw = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::raw_sql("PRAGMA foreign_keys=ON; CREATE TABLE dispatch_operations(project_id TEXT,attempt_id TEXT,PRIMARY KEY(project_id,attempt_id));CREATE TABLE aws_infrastructure_account_versions(project_id TEXT,account_ref TEXT,version INTEGER,PRIMARY KEY(project_id,account_ref,version));CREATE TABLE aws_attempt_roles(project_id TEXT,attempt_id TEXT,task_role TEXT,secret_arn TEXT);INSERT INTO dispatch_operations VALUES('p','a');INSERT INTO aws_infrastructure_account_versions VALUES('p','infra',1);").execute(&raw).await.unwrap();
        sqlx::raw_sql(include_str!(
            "../migrations/0015_aws_execution_lifecycle.sql"
        ))
        .execute(&raw)
        .await
        .unwrap();
        let request=serde_json::json!({"binding":{"task":{"plan":{"project_id":"p"}},"attempt_id":"a"},"account_ref":"infra","account_version":1,"client_token":"1".repeat(64),"workload":{"task_role":"isolated-role"},"bootstrap":{"secret":"isolated-resource"}}).to_string();
        let event = "{\"kind\":\"receipt\",\"revision\":1}";
        let receipt = "{\"task\":\"synthetic-external-execution\"}";
        let mac: Vec<u8> = (0u8..32).collect();
        sqlx::query("INSERT INTO aws_launch_requests VALUES('p','a','infra',1,?,?,?,?,'isolated-role','isolated-resource',1)").bind("1".repeat(64)).bind("2".repeat(64)).bind(&request).bind(&mac).execute(&raw).await.unwrap();
        sqlx::query("INSERT INTO aws_execution_events VALUES('p','a',1,'receipt',1,?,?)")
            .bind(event)
            .bind(&mac)
            .execute(&raw)
            .await
            .unwrap();
        sqlx::query("INSERT INTO aws_sdk_receipts VALUES('p','a',1,?,?)")
            .bind(receipt)
            .bind(&mac)
            .execute(&raw)
            .await
            .unwrap();
        let sql = include_str!("../migrations/0019_fargate_verifier.sql");
        if fail {
            let mut tx = raw.begin().await.unwrap();
            sqlx::raw_sql(sql).execute(&mut *tx).await.unwrap();
            assert!(
                sqlx::query("SELECT absent FROM missing")
                    .execute(&mut *tx)
                    .await
                    .is_err()
            );
            tx.rollback().await.unwrap();
            assert_eq!(sqlx::query_scalar::<_,i64>("SELECT count(*) FROM pragma_table_info('aws_launch_requests') WHERE name='purpose'").fetch_one(&raw).await.unwrap(),0);
            assert_eq!(
                sqlx::query_scalar::<_, String>("SELECT record FROM aws_launch_requests")
                    .fetch_one(&raw)
                    .await
                    .unwrap(),
                request
            );
        }
        let mut tx = raw.begin().await.unwrap();
        sqlx::raw_sql(sql).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
        for (table, text) in [
            ("aws_launch_requests", request.as_str()),
            ("aws_execution_events", event),
            ("aws_sdk_receipts", receipt),
        ] {
            let row = sqlx::query(sqlx::AssertSqlSafe(format!(
                "SELECT record,record_mac,purpose FROM {table}"
            )))
            .fetch_one(&raw)
            .await
            .unwrap();
            use sqlx::Row;
            assert_eq!(row.get::<String, _>(0), text);
            assert_eq!(row.get::<Vec<u8>, _>(1), mac);
            assert_eq!(row.get::<String, _>(2), "coding");
            assert!(
                sqlx::query(sqlx::AssertSqlSafe(format!("DELETE FROM {table}")))
                    .execute(&raw)
                    .await
                    .is_err()
            );
        }
        assert!(
            sqlx::query("PRAGMA foreign_key_check")
                .fetch_all(&raw)
                .await
                .unwrap()
                .is_empty()
        );
        raw.close().await;
    }
}

#[tokio::test]
async fn v19_project_survives_v20_provider_journal_upgrade_and_rollback() {
    for fail in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let scripts = tempfile::tempdir().unwrap();
        for entry in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/migrations")).unwrap()
        {
            let e = entry.unwrap();
            if e.file_name().to_str().unwrap() < "0020" {
                std::fs::copy(e.path(), scripts.path().join(e.file_name())).unwrap();
            }
        }
        let raw = sqlx::SqlitePool::connect(&format!(
            "sqlite:{}?mode=rwc",
            dir.path().join("upgrade.sqlite").display()
        ))
        .await
        .unwrap();
        sqlx::query("PRAGMA foreign_keys=ON")
            .execute(&raw)
            .await
            .unwrap();
        Migrator::new(scripts.path())
            .await
            .unwrap()
            .run(&raw)
            .await
            .unwrap();
        sqlx::query("INSERT INTO projects(project_id,owner_actor) VALUES('provider-upgrade','legacy-not-a-human')").execute(&raw).await.unwrap();
        let sql = include_str!("../migrations/0020_coding_provider_execution.sql");
        std::fs::write(
            scripts.path().join("0020_coding_provider_execution.sql"),
            if fail {
                format!("{sql}\nSELECT absent FROM missing;")
            } else {
                sql.into()
            },
        )
        .unwrap();
        let result = Migrator::new(scripts.path()).await.unwrap().run(&raw).await;
        assert_eq!(result.is_err(), fail);
        assert_eq!(
            sqlx::query_scalar::<_, String>(
                "SELECT owner_actor FROM projects WHERE project_id='provider-upgrade'"
            )
            .fetch_one(&raw)
            .await
            .unwrap(),
            "legacy-not-a-human"
        );
        assert_eq!(sqlx::query_scalar::<_,i64>("SELECT count(*) FROM sqlite_schema WHERE name IN ('coding_agent_calls','coding_agent_observations')").fetch_one(&raw).await.unwrap(),if fail{0}else{2});
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM _sqlx_migrations WHERE success=1")
                .fetch_one(&raw)
                .await
                .unwrap(),
            if fail { 19 } else { 20 }
        );
        raw.close().await;
    }
}
#[tokio::test]
async fn v20_project_survives_browser_migration_and_injected_failure_rolls_back() {
    for fail in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let scripts = tempfile::tempdir().unwrap();
        for entry in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/migrations")).unwrap()
        {
            let entry = entry.unwrap();
            if entry.file_name().to_str().unwrap() < "0021" {
                std::fs::copy(entry.path(), scripts.path().join(entry.file_name())).unwrap();
            }
        }
        let raw = sqlx::SqlitePool::connect(&format!(
            "sqlite:{}?mode=rwc",
            dir.path().join("upgrade.sqlite").display()
        ))
        .await
        .unwrap();
        sqlx::query("PRAGMA foreign_keys=ON")
            .execute(&raw)
            .await
            .unwrap();
        Migrator::new(scripts.path())
            .await
            .unwrap()
            .run(&raw)
            .await
            .unwrap();
        sqlx::query("INSERT INTO projects(project_id,owner_actor) VALUES('browser-upgrade','legacy-not-human-authority')").execute(&raw).await.unwrap();
        let sql = include_str!("../migrations/0021_human_browser_delivery.sql");
        std::fs::write(
            scripts.path().join("0021_human_browser_delivery.sql"),
            if fail {
                format!("{sql}\nSELECT absent FROM missing;")
            } else {
                sql.into()
            },
        )
        .unwrap();
        assert_eq!(
            Migrator::new(scripts.path())
                .await
                .unwrap()
                .run(&raw)
                .await
                .is_err(),
            fail
        );
        assert_eq!(
            sqlx::query_scalar::<_, String>(
                "SELECT owner_actor FROM projects WHERE project_id='browser-upgrade'"
            )
            .fetch_one(&raw)
            .await
            .unwrap(),
            "legacy-not-human-authority"
        );
        assert_eq!(sqlx::query_scalar::<_,i64>("SELECT count(*) FROM sqlite_schema WHERE name IN ('human_browser_interactions','panel_scheduler_revision','panel_governance_revision','panel_activation_revision')").fetch_one(&raw).await.unwrap(),if fail {0}else{4});
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM _sqlx_migrations WHERE success=1")
                .fetch_one(&raw)
                .await
                .unwrap(),
            if fail { 20 } else { 21 }
        );
        if !fail {
            for (table, index) in [
                ("scheduler_events", "panel_scheduler_revision"),
                ("human_governance_events", "panel_governance_revision"),
                ("activation_events", "panel_activation_revision"),
            ] {
                let rows:Vec<(i64,i64,i64,String)>=sqlx::query_as(sqlx::AssertSqlSafe(format!("EXPLAIN QUERY PLAN SELECT max(sequence) FROM {table} WHERE project_id='browser-upgrade'"))).fetch_all(&raw).await.unwrap();
                assert!(rows.iter().any(|r| r.3.contains(index)));
            }
            Migrator::new(scripts.path())
                .await
                .unwrap()
                .run(&raw)
                .await
                .unwrap();
        }
        raw.close().await;
    }
}

#[tokio::test]
async fn v21_populated_upgrade_adds_bounded_operational_indexes_or_rolls_back() {
    for fail in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let scripts = tempfile::tempdir().unwrap();
        for entry in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/migrations")).unwrap()
        {
            let entry = entry.unwrap();
            if entry.file_name().to_str().unwrap() < "0022" {
                std::fs::copy(entry.path(), scripts.path().join(entry.file_name())).unwrap();
            }
        }
        let raw = sqlx::SqlitePool::connect(&format!(
            "sqlite:{}?mode=rwc",
            dir.path().join("upgrade.sqlite").display()
        ))
        .await
        .unwrap();
        Migrator::new(scripts.path())
            .await
            .unwrap()
            .run(&raw)
            .await
            .unwrap();
        sqlx::query("INSERT INTO projects(project_id,owner_actor) VALUES('operational-upgrade','legacy-not-human')").execute(&raw).await.unwrap();
        let sql = include_str!("../migrations/0022_operational_panel_indexes.sql");
        std::fs::write(
            scripts.path().join("0022_operational_panel_indexes.sql"),
            if fail {
                format!("{sql}\nSELECT absent FROM missing;")
            } else {
                sql.into()
            },
        )
        .unwrap();
        assert_eq!(
            Migrator::new(scripts.path())
                .await
                .unwrap()
                .run(&raw)
                .await
                .is_err(),
            fail
        );
        assert_eq!(
            sqlx::query_scalar::<_, String>(
                "SELECT owner_actor FROM projects WHERE project_id='operational-upgrade'"
            )
            .fetch_one(&raw)
            .await
            .unwrap(),
            "legacy-not-human"
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM _sqlx_migrations WHERE success=1")
                .fetch_one(&raw)
                .await
                .unwrap(),
            if fail { 21 } else { 22 }
        );
        assert_eq!(sqlx::query_scalar::<_,i64>("SELECT count(*) FROM sqlite_schema WHERE name LIKE 'panel_%' AND name NOT IN ('panel_scheduler_revision','panel_governance_revision','panel_activation_revision')").fetch_one(&raw).await.unwrap(), if fail {0} else {10});
        if !fail {
            for (table, field, index) in [
                ("worker_events", "sequence", "panel_worker_revision"),
                (
                    "provider_security_events",
                    "sequence",
                    "panel_provider_revision",
                ),
                ("secret_events", "sequence", "panel_secret_revision"),
                ("git_publication_events", "rowid", "panel_git_revision"),
                (
                    "coding_verifications",
                    "rowid",
                    "panel_verification_revision",
                ),
                ("coding_rejections", "rowid", "panel_rejection_revision"),
                ("aws_execution_events", "rowid", "panel_aws_revision"),
            ] {
                let rows: Vec<(i64,i64,i64,String)> = sqlx::query_as(sqlx::AssertSqlSafe(format!("EXPLAIN QUERY PLAN SELECT max({field}) FROM {table} WHERE project_id='operational-upgrade'"))).fetch_all(&raw).await.unwrap();
                assert!(
                    rows.iter().any(|r| r.3.contains(index)),
                    "{table}: {rows:?}"
                );
            }
            Migrator::new(scripts.path())
                .await
                .unwrap()
                .run(&raw)
                .await
                .unwrap();
        }
        raw.close().await;
    }
}

#[tokio::test]
async fn v22_operations_upgrade_is_forward_only_and_injected_failure_preserves_authority() {
    for fail in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let scripts = tempfile::tempdir().unwrap();
        for entry in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/migrations")).unwrap()
        {
            let entry = entry.unwrap();
            if entry.file_name().to_str().unwrap() < "0023" {
                std::fs::copy(entry.path(), scripts.path().join(entry.file_name())).unwrap();
            }
        }
        let raw = sqlx::SqlitePool::connect(&format!(
            "sqlite:{}?mode=rwc",
            dir.path().join("upgrade.sqlite").display()
        ))
        .await
        .unwrap();
        Migrator::new(scripts.path())
            .await
            .unwrap()
            .run(&raw)
            .await
            .unwrap();
        sqlx::query("INSERT INTO projects(project_id,owner_actor) VALUES('ops-upgrade','preserved-legacy-actor')").execute(&raw).await.unwrap();
        let original = include_str!("../migrations/0023_controller_operations.sql");
        let contents = if fail {
            format!("{original}\nSELECT absent FROM missing;")
        } else {
            original.to_owned()
        };
        std::fs::write(
            scripts.path().join("0023_controller_operations.sql"),
            contents,
        )
        .unwrap();
        assert_eq!(
            Migrator::new(scripts.path())
                .await
                .unwrap()
                .run(&raw)
                .await
                .is_err(),
            fail
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM _sqlx_migrations")
                .fetch_one(&raw)
                .await
                .unwrap(),
            if fail { 22 } else { 23 }
        );
        assert_eq!(
            sqlx::query_scalar::<_, String>(
                "SELECT owner_actor FROM projects WHERE project_id='ops-upgrade'"
            )
            .fetch_one(&raw)
            .await
            .unwrap(),
            "preserved-legacy-actor"
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>(
                "SELECT count(*) FROM sqlite_schema WHERE name='controller_restore_holds'"
            )
            .fetch_one(&raw)
            .await
            .unwrap(),
            if fail { 0 } else { 1 }
        );
        if fail {
            std::fs::remove_file(scripts.path().join("0023_controller_operations.sql")).unwrap();
            std::fs::write(
                scripts.path().join("0023_controller_operations.sql"),
                original,
            )
            .unwrap();
            Migrator::new(scripts.path())
                .await
                .unwrap()
                .run(&raw)
                .await
                .unwrap();
        }
        assert!(
            sqlx::query("INSERT INTO controller_restore_holds VALUES(?,?,?,0)")
                .bind("a".repeat(64))
                .bind("b".repeat(64))
                .bind("c".repeat(64))
                .execute(&raw)
                .await
                .is_ok()
        );
        assert!(
            sqlx::query("DELETE FROM controller_restore_holds")
                .execute(&raw)
                .await
                .is_err()
        );
        raw.close().await;
    }
}

/// Removes what 0032 down to 0027 added, so that they can be applied again on top of an older
/// schema.
const UNDO_KEK_ROTATION: &str = "DROP TABLE model_permit_calls; DROP TABLE model_permit_endings; DROP TABLE model_permits; DELETE FROM _sqlx_migrations WHERE version=36; DROP TRIGGER aws_launch_needs_resources; DROP TRIGGER aws_submission_needs_resources; DROP TABLE aws_attempt_credential_uses; DROP TABLE aws_attempt_resource_events; DROP TABLE aws_attempt_resources; DELETE FROM _sqlx_migrations WHERE version=35; DROP TABLE controller_restore_releases; DELETE FROM _sqlx_migrations WHERE version=34; DROP TABLE controller_backup_copies; DELETE FROM _sqlx_migrations WHERE version=33; DROP TABLE project_profiles; DELETE FROM _sqlx_migrations WHERE version=32; DROP TABLE controller_backup_check; DELETE FROM _sqlx_migrations WHERE version=31; DROP TRIGGER human_challenge_code_update; ALTER TABLE human_challenges DROP COLUMN code_commitment; DELETE FROM _sqlx_migrations WHERE version=30; DROP TABLE plan_conversations; DELETE FROM _sqlx_migrations WHERE version=29; DROP TABLE activity_storage_events; DROP TABLE activity_migrations; DROP TABLE activity_migration_objects; DROP TABLE activity_storage_targets; DROP TABLE activity_storage_proposals; DELETE FROM _sqlx_migrations WHERE version=28; DROP TRIGGER secret_version_kek; DROP TRIGGER human_factor_kek; DROP TRIGGER aws_protected_kek; DROP TRIGGER aws_verifier_bootstrap_kek; DROP TRIGGER aws_verifier_bootstrap_update; ALTER TABLE aws_verifier_bootstrap DROP COLUMN wrap_key_version; CREATE TRIGGER aws_verifier_bootstrap_update BEFORE UPDATE ON aws_verifier_bootstrap BEGIN SELECT RAISE(ABORT,'immutable verifier custody'); END; DROP TABLE controller_kek_versions; DELETE FROM _sqlx_migrations WHERE version=27;";
#[tokio::test]
async fn v26_kek_rotation_upgrade_preserves_host_records_and_rolls_back_failed_schema() {
    for fail in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let scripts = tempfile::tempdir().unwrap();
        for entry in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/migrations")).unwrap()
        {
            let entry = entry.unwrap();
            if entry.file_name().to_str().unwrap() < "0027" {
                std::fs::copy(entry.path(), scripts.path().join(entry.file_name())).unwrap();
            }
        }
        let raw = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                sqlx::sqlite::SqliteConnectOptions::new()
                    .filename(root.path().join("published-v26.sqlite"))
                    .create_if_missing(true)
                    .foreign_keys(true),
            )
            .await
            .unwrap();
        let run = async || Migrator::new(scripts.path()).await.unwrap().run(&raw).await;
        run().await.unwrap();
        for (i, kind) in ["setup", "enrollment", "binding"].iter().enumerate() {
            sqlx::query("INSERT INTO controller_operator_requests VALUES(?,?,'{\"a\":1}',randomblob(32),1000,?,?)")
                .bind(format!("{i:064}"))
                .bind(kind)
                .bind(i as i64)
                .bind(i as i64 + 600)
                .execute(&raw)
                .await
                .unwrap();
            sqlx::query(
                "INSERT INTO controller_operator_evidence VALUES(?,'{}',randomblob(32),?,7)",
            )
            .bind(format!("{i:064}"))
            .bind("e".repeat(64))
            .execute(&raw)
            .await
            .unwrap();
            sqlx::query("INSERT INTO controller_operation_events(sequence,request_id,kind,commitment,recorded_at) VALUES(?,?,'backup_verified',randomblob(32),9)")
                .bind(10 * (i as i64 + 1))
                .bind(format!("event-{i}"))
                .execute(&raw)
                .await
                .unwrap();
        }
        let dump = async || {
            let mut rows = Vec::new();
            for sql in [
                "SELECT quote(request_id)||quote(kind)||quote(payload)||quote(commitment)||service_uid||created_at||expires_at FROM controller_operator_requests ORDER BY 1",
                "SELECT quote(request_id)||quote(proof)||quote(verifier)||quote(evidence_sha256)||recorded_at FROM controller_operator_evidence ORDER BY 1",
                "SELECT sequence||quote(request_id)||quote(kind)||quote(commitment)||recorded_at FROM controller_operation_events ORDER BY sequence",
            ] {
                rows.push(
                    sqlx::query_scalar::<_, String>(sql)
                        .fetch_all(&raw)
                        .await
                        .unwrap(),
                );
            }
            rows
        };
        let before = dump().await;
        let original = include_str!("../migrations/0027_kek_rotation.sql");
        let script = scripts.path().join("0027_kek_rotation.sql");
        if fail {
            std::fs::write(&script, format!("{original}\nSELECT absent FROM missing;")).unwrap();
            assert!(run().await.is_err());
            assert_eq!(dump().await, before);
            assert_eq!(
                sqlx::query_scalar::<_, i64>("SELECT (SELECT count(*) FROM _sqlx_migrations)*100+(SELECT count(*) FROM sqlite_schema WHERE name LIKE 'controller_kek%' OR name LIKE '%_rc08' OR name='secret_version_kek')")
                    .fetch_one(&raw)
                    .await
                    .unwrap(),
                2600
            );
        }
        std::fs::write(&script, original).unwrap();
        run().await.unwrap();
        assert_eq!(dump().await, before);
        assert!(
            sqlx::query("PRAGMA foreign_key_check")
                .fetch_all(&raw)
                .await
                .unwrap()
                .is_empty()
        );
        let ok = async |sql: &str| {
            sqlx::query(sqlx::AssertSqlSafe(sql))
                .execute(&raw)
                .await
                .is_ok()
        };
        // The sequence continues, the new kinds exist, and every old guard still holds.
        assert!(ok("INSERT INTO controller_operation_events(request_id,kind,commitment,recorded_at) VALUES('next','key_rotation_started',zeroblob(32),1)").await);
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT max(sequence) FROM controller_operation_events")
                .fetch_one(&raw)
                .await
                .unwrap(),
            31
        );
        for sql in [
            "INSERT INTO controller_operation_events(request_id,kind,commitment,recorded_at) VALUES('next','unknown',zeroblob(32),1)",
            "INSERT INTO controller_operation_events(request_id,kind,commitment,recorded_at) VALUES('event-0','backup_verified',zeroblob(32),1)",
            "UPDATE controller_operation_events SET recorded_at=2",
            "DELETE FROM controller_operation_events",
            "UPDATE controller_operator_requests SET kind='key_rotation'",
            "DELETE FROM controller_operator_requests",
            "UPDATE controller_operator_evidence SET recorded_at=2",
            "DELETE FROM controller_operator_evidence",
            "INSERT INTO controller_operator_evidence VALUES('absent','{}',zeroblob(32),'x',1)",
            // Without a ready installation no rotation can start.
            "INSERT INTO controller_kek_versions(key_version,state) VALUES(2,'pending')",
        ] {
            assert!(!ok(sql).await, "{sql}");
        }
        assert_eq!(
            sqlx::query_scalar::<_, String>(
                "SELECT \"table\" FROM pragma_foreign_key_list('controller_operator_evidence')"
            )
            .fetch_one(&raw)
            .await
            .unwrap(),
            "controller_operator_requests"
        );
        raw.close().await;
    }
}
#[tokio::test]
async fn v23_qualification_upgrade_replays_populated_plan_and_rolls_back_failed_schema() {
    for fail in [false, true] {
        let f = Fixture::new().await;
        let receipt = f.activate().await.unwrap();
        f.store.close().await;
        let raw = f.raw().await;
        sqlx::query(UNDO_KEK_ROTATION).execute(&raw).await.unwrap();
        // The new evidence tables are empty. Remove only v24 (and later v25, v26)
        // additions to make the exact published v23 schema with existing records.
        sqlx::query("DROP TABLE activity_checkpoints; DROP TABLE controller_runtime_heartbeat; DELETE FROM _sqlx_migrations WHERE version>=25; DROP TABLE provider_qualification_revocations; DROP TABLE provider_qualification_evidence; DELETE FROM _sqlx_migrations WHERE version=24;").execute(&raw).await.unwrap();
        let scripts = tempfile::tempdir().unwrap();
        for entry in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/migrations")).unwrap()
        {
            let entry = entry.unwrap();
            std::fs::copy(entry.path(), scripts.path().join(entry.file_name())).unwrap();
        }
        let original = include_str!("../migrations/0024_provider_qualification.sql");
        if fail {
            std::fs::write(
                scripts.path().join("0024_provider_qualification.sql"),
                format!("{original}\nSELECT absent FROM missing;"),
            )
            .unwrap();
        }
        assert_eq!(
            Migrator::new(scripts.path())
                .await
                .unwrap()
                .run(&raw)
                .await
                .is_err(),
            fail
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM _sqlx_migrations")
                .fetch_one(&raw)
                .await
                .unwrap(),
            if fail { 23 } else { 36 }
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM tasks")
                .fetch_one(&raw)
                .await
                .unwrap(),
            3
        );
        if fail {
            assert_eq!(sqlx::query_scalar::<_,i64>("SELECT count(*) FROM sqlite_schema WHERE name='provider_qualification_evidence'").fetch_one(&raw).await.unwrap(),0);
            std::fs::write(
                scripts.path().join("0024_provider_qualification.sql"),
                original,
            )
            .unwrap();
            Migrator::new(scripts.path())
                .await
                .unwrap()
                .run(&raw)
                .await
                .unwrap();
        }
        raw.close().await;
        let reopened = PlanStore::open_existing(&f.path).await.unwrap();
        assert_eq!(
            reopened
                .load(&f.content.key, &SyntheticPolicy, Limits::default())
                .await
                .unwrap()
                .revision,
            f.revision
        );
        assert_eq!(
            reopened
                .activate(
                    &f.revision,
                    &request(),
                    &owner(),
                    &OwnerPolicy,
                    &SyntheticPolicy,
                    Limits::default()
                )
                .await
                .unwrap(),
            receipt
        );
        reopened.check_integrity().await.unwrap();
    }
}

#[tokio::test]
async fn v24_runtime_heartbeat_upgrade_preserves_plans_and_rolls_back_failed_schema() {
    for fail in [false, true] {
        let f = Fixture::new().await;
        let receipt = f.activate().await.unwrap();
        f.store.close().await;
        let raw = f.raw().await;
        sqlx::query(UNDO_KEK_ROTATION).execute(&raw).await.unwrap();
        // Recreate the exact published v24 schema with an activated plan.
        sqlx::query("DROP TABLE activity_checkpoints; DROP TABLE controller_runtime_heartbeat; DELETE FROM _sqlx_migrations WHERE version>=25;").execute(&raw).await.unwrap();
        let scripts = tempfile::tempdir().unwrap();
        for entry in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/migrations")).unwrap()
        {
            let entry = entry.unwrap();
            std::fs::copy(entry.path(), scripts.path().join(entry.file_name())).unwrap();
        }
        let original = include_str!("../migrations/0025_controller_runtime.sql");
        if fail {
            std::fs::write(
                scripts.path().join("0025_controller_runtime.sql"),
                format!("{original}\nSELECT absent FROM missing;"),
            )
            .unwrap();
        }
        assert_eq!(
            Migrator::new(scripts.path())
                .await
                .unwrap()
                .run(&raw)
                .await
                .is_err(),
            fail
        );
        let heartbeat_tables = || {
            sqlx::query_scalar::<_, i64>(
                "SELECT count(*) FROM sqlite_schema WHERE name='controller_runtime_heartbeat'",
            )
        };
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM _sqlx_migrations")
                .fetch_one(&raw)
                .await
                .unwrap(),
            if fail { 24 } else { 36 }
        );
        assert_eq!(
            heartbeat_tables().fetch_one(&raw).await.unwrap(),
            if fail { 0 } else { 1 }
        );
        if fail {
            std::fs::write(scripts.path().join("0025_controller_runtime.sql"), original).unwrap();
            Migrator::new(scripts.path())
                .await
                .unwrap()
                .run(&raw)
                .await
                .unwrap();
            assert_eq!(heartbeat_tables().fetch_one(&raw).await.unwrap(), 1);
        }
        // Liveness evidence is a constrained singleton, never an authority table.
        for bad in [
            "INSERT INTO controller_runtime_heartbeat VALUES(2,'0123456789abcdef0123456789abcdef','closed','running',0,0,0,0,NULL)",
            "INSERT INTO controller_runtime_heartbeat VALUES(1,'NOT-HEX-0123456789abcdef01234567','closed','running',0,0,0,0,NULL)",
            "INSERT INTO controller_runtime_heartbeat VALUES(1,'0123456789abcdef0123456789abcdef','paid','running',0,0,0,0,NULL)",
            "INSERT INTO controller_runtime_heartbeat VALUES(1,'0123456789abcdef0123456789abcdef','closed','running',5,4,0,0,NULL)",
            "INSERT INTO controller_runtime_heartbeat VALUES(1,'0123456789abcdef0123456789abcdef','closed','running',0,0,1,2,NULL)",
            "INSERT INTO controller_runtime_heartbeat VALUES(1,'0123456789abcdef0123456789abcdef','closed','running',0,0,0,0,'secret')",
        ] {
            assert!(sqlx::query(bad).execute(&raw).await.is_err(), "{bad}");
        }
        raw.close().await;
        let reopened = PlanStore::open_existing(&f.path).await.unwrap();
        assert_eq!(
            reopened
                .load(&f.content.key, &SyntheticPolicy, Limits::default())
                .await
                .unwrap()
                .revision,
            f.revision
        );
        assert_eq!(
            reopened
                .activate(
                    &f.revision,
                    &request(),
                    &owner(),
                    &OwnerPolicy,
                    &SyntheticPolicy,
                    Limits::default()
                )
                .await
                .unwrap(),
            receipt
        );
        let live = reopened.runtime_liveness(0).await.unwrap();
        assert!(!live.control_loop_running);
        assert_eq!(live.mode, None);
        reopened.check_integrity().await.unwrap();
    }
}

#[tokio::test]
async fn v25_activity_checkpoint_upgrade_preserves_plans_and_rolls_back_failed_schema() {
    for fail in [false, true] {
        let f = Fixture::new().await;
        let receipt = f.activate().await.unwrap();
        f.store.close().await;
        let raw = f.raw().await;
        sqlx::query(UNDO_KEK_ROTATION).execute(&raw).await.unwrap();
        // Recreate the exact published v25 schema with an activated plan.
        sqlx::query(
            "DROP TABLE activity_checkpoints; DELETE FROM _sqlx_migrations WHERE version=26;",
        )
        .execute(&raw)
        .await
        .unwrap();
        let scripts = tempfile::tempdir().unwrap();
        for entry in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/migrations")).unwrap()
        {
            let entry = entry.unwrap();
            std::fs::copy(entry.path(), scripts.path().join(entry.file_name())).unwrap();
        }
        let original = include_str!("../migrations/0026_activity_archive.sql");
        let script = scripts.path().join("0026_activity_archive.sql");
        if fail {
            std::fs::write(&script, format!("{original}\nSELECT absent FROM missing;")).unwrap();
        }
        let run = async || Migrator::new(scripts.path()).await.unwrap().run(&raw).await;
        assert_eq!(run().await.is_err(), fail);
        let schema = async || {
            sqlx::query_as::<_, (i64, i64)>(
                "SELECT (SELECT count(*) FROM _sqlx_migrations),(SELECT count(*) FROM sqlite_schema WHERE name LIKE 'activity_checkpoints%')",
            )
            .fetch_one(&raw)
            .await
            .unwrap()
        };
        assert_eq!(schema().await, if fail { (25, 0) } else { (36, 4) });
        if fail {
            std::fs::write(&script, original).unwrap();
            run().await.unwrap();
            assert_eq!(schema().await, (36, 4));
        }
        let project = receipt.revision.key().project_id.as_str().to_owned();
        let digest = "a".repeat(64);
        let insert = async |project: &str, number: i64, digest: &str, coverage: &str| {
            sqlx::query("INSERT INTO activity_checkpoints VALUES(?,?,'initial',?,?,0)")
                .bind(project)
                .bind(number)
                .bind(digest)
                .bind(coverage)
                .execute(&raw)
                .await
                .is_ok()
        };
        // Append-only record of signed evidence, never an authority.
        assert!(!insert("absent", 1, &digest, "{}").await);
        assert!(!insert(&project, 0, &digest, "{}").await);
        assert!(!insert(&project, 1, "A", "{}").await);
        assert!(!insert(&project, 1, &digest, "not json").await);
        assert!(insert(&project, 2, &digest, "{}").await);
        assert!(!insert(&project, 1, &digest, "{}").await, "older");
        for change in [
            "UPDATE activity_checkpoints SET epoch='other'",
            "DELETE FROM activity_checkpoints",
        ] {
            assert!(sqlx::query(change).execute(&raw).await.is_err(), "{change}");
        }
        raw.close().await;
        let store = PlanStore::open(&f.path).await.unwrap();
        store.check_integrity().await.unwrap();
        assert_eq!(
            store
                .activate(
                    &f.revision,
                    &request(),
                    &owner(),
                    &OwnerPolicy,
                    &SyntheticPolicy,
                    Limits::default()
                )
                .await
                .unwrap(),
            receipt
        );
        store.close().await;
    }
}

#[tokio::test]
async fn v27_activity_storage_upgrade_preserves_checkpoints_and_rolls_back_failed_schema() {
    for fail in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let scripts = tempfile::tempdir().unwrap();
        for entry in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/migrations")).unwrap()
        {
            let entry = entry.unwrap();
            if entry.file_name().to_str().unwrap() < "0028" {
                std::fs::copy(entry.path(), scripts.path().join(entry.file_name())).unwrap();
            }
        }
        let raw = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                sqlx::sqlite::SqliteConnectOptions::new()
                    .filename(root.path().join("published-v27.sqlite"))
                    .create_if_missing(true)
                    .foreign_keys(true),
            )
            .await
            .unwrap();
        let run = async || Migrator::new(scripts.path()).await.unwrap().run(&raw).await;
        run().await.unwrap();
        let ok = async |sql: &str| {
            sqlx::query(sqlx::AssertSqlSafe(sql))
                .execute(&raw)
                .await
                .is_ok()
        };
        assert!(ok("INSERT INTO projects(project_id,owner_actor) VALUES('p','a')").await);
        assert!(
            ok("INSERT INTO activity_checkpoints VALUES('p',1,'initial',printf('%064d',1),'{}',5)")
                .await
        );
        let dump = async || {
            sqlx::query_scalar::<_, String>("SELECT quote(project_id)||number||quote(epoch)||quote(digest)||quote(coverage)||recorded_at FROM activity_checkpoints")
                .fetch_all(&raw)
                .await
                .unwrap()
        };
        let before = dump().await;
        let schema = async || {
            sqlx::query_as::<_, (i64, i64)>("SELECT (SELECT count(*) FROM _sqlx_migrations),(SELECT count(*) FROM sqlite_schema WHERE name LIKE 'activity_storage%' OR name LIKE 'activity_migration%')")
                .fetch_one(&raw)
                .await
                .unwrap()
        };
        let original = include_str!("../migrations/0028_activity_storage.sql");
        let script = scripts.path().join("0028_activity_storage.sql");
        if fail {
            std::fs::write(&script, format!("{original}\nSELECT absent FROM missing;")).unwrap();
            assert!(run().await.is_err());
            assert_eq!(dump().await, before);
            assert_eq!(schema().await, (27, 0));
        }
        std::fs::write(&script, original).unwrap();
        run().await.unwrap();
        assert_eq!(dump().await, before);
        assert_eq!(schema().await.0, 28);
        let id = "a".repeat(32);
        let sha = "b".repeat(64);
        for sql in [
            format!(
                "INSERT INTO activity_storage_proposals(proposal_id,project_id,actor,kind,record,record_mac,expires_at) VALUES('{id}','p','a','migration','{{}}',zeroblob(32),9)"
            ),
            format!(
                "INSERT INTO activity_migration_objects(migration_id,ordinal,name,sha256,bytes) VALUES('{id}',0,'x.segment','{sha}',3)"
            ),
            format!(
                "INSERT INTO activity_migrations(migration_id,project_id,source,target,manifest,objects,ceiling,actor,approved_at,state,updated_at) VALUES('{id}','p','primary','b','{sha}',1,0,'a',1,'ready',1)"
            ),
            // One attempt at a time, counted.
            "UPDATE activity_migration_objects SET attempts=1,inflight=1".to_owned(),
            "UPDATE activity_migration_objects SET inflight=0".to_owned(),
            "UPDATE activity_migrations SET state='verifying',generation=1".to_owned(),
        ] {
            assert!(ok(&sql).await, "{sql}");
        }
        for sql in [
            // The manifest is fixed once approved, and cannot be grown or shrunk.
            format!("INSERT INTO activity_migration_objects(migration_id,ordinal,name,sha256,bytes) VALUES('{id}',1,'y.segment','{sha}',3)"),
            "DELETE FROM activity_migration_objects".to_owned(),
            "UPDATE activity_migration_objects SET sha256=printf('%064d',0)".to_owned(),
            // No reset, no skipped count, no fifth attempt.
            "UPDATE activity_migration_objects SET attempts=0".to_owned(),
            "UPDATE activity_migration_objects SET attempts=3,inflight=1".to_owned(),
            "UPDATE activity_migration_objects SET attempts=5,inflight=1".to_owned(),
            // Completion needs every object verified; history and scope are kept.
            "UPDATE activity_migrations SET state='completed_verified'".to_owned(),
            "UPDATE activity_migrations SET target='c'".to_owned(),
            "UPDATE activity_migrations SET generation=0".to_owned(),
            "UPDATE activity_migrations SET reserved=1".to_owned(),
            "DELETE FROM activity_migrations".to_owned(),
            "UPDATE activity_storage_proposals SET record='{\"a\":1}'".to_owned(),
            "DELETE FROM activity_storage_proposals".to_owned(),
            format!("INSERT INTO activity_storage_targets VALUES('p',2,'b','{id}','a',1)"),
            "INSERT INTO activity_storage_events(project_id,reference,kind,recorded_at) VALUES('p','x','unknown',1)".to_owned(),
        ] {
            assert!(!ok(&sql).await, "{sql}");
        }
        assert!(ok("UPDATE activity_migration_objects SET state='verified'").await);
        assert!(ok("UPDATE activity_migrations SET state='completed_verified'").await);
        assert!(
            !ok("UPDATE activity_migrations SET state='cancelled'").await,
            "final"
        );
        assert!(
            sqlx::query("PRAGMA foreign_key_check")
                .fetch_all(&raw)
                .await
                .unwrap()
                .is_empty()
        );
        raw.close().await;
    }
}

#[tokio::test]
async fn v29_challenges_survive_the_link_and_code_upgrade() {
    let root = tempfile::tempdir().unwrap();
    let scripts = tempfile::tempdir().unwrap();
    for entry in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/migrations")).unwrap() {
        let entry = entry.unwrap();
        if entry.file_name().to_str().unwrap() < "0030" {
            std::fs::copy(entry.path(), scripts.path().join(entry.file_name())).unwrap();
        }
    }
    let raw = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            sqlx::sqlite::SqliteConnectOptions::new()
                .filename(root.path().join("published-v29.sqlite"))
                .create_if_missing(true)
                .foreign_keys(true),
        )
        .await
        .unwrap();
    Migrator::new(scripts.path())
        .await
        .unwrap()
        .run(&raw)
        .await
        .unwrap();
    let row = |id: &str, kind: &str, request: &str| {
        format!(
            "INSERT INTO human_challenges(challenge_id,user_id,address,email_version,security_epoch,policy_version,kind,purpose,browser,account_key,client_key,request_id,request_commitment,token_commitment,key_id,key_version,issued_at,expires_at,state) VALUES('{id}',NULL,'a@example.invalid',0,0,1,'{kind}','login',zeroblob(32),zeroblob(32),zeroblob(32),'{request}',zeroblob(32),zeroblob(32),zeroblob(16),1,1,601,'failed')"
        )
    };
    for (id, kind) in [("link", "magic_link"), ("code", "otp")] {
        sqlx::query(sqlx::AssertSqlSafe(row(id, kind, &format!("request-{id}"))))
            .execute(&raw)
            .await
            .unwrap();
    }
    std::fs::copy(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/migrations/0030_email_link_and_code.sql"
        ),
        scripts.path().join("0030_email_link_and_code.sql"),
    )
    .unwrap();
    Migrator::new(scripts.path())
        .await
        .unwrap()
        .run(&raw)
        .await
        .unwrap();
    // Challenges issued before the upgrade carry no code.
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM human_challenges WHERE code_commitment IS NULL"
        )
        .fetch_one(&raw)
        .await
        .unwrap(),
        2
    );
    // A code commitment is set at issue, on a link challenge only, and never
    // changed afterwards.
    let insert = |id: &str, kind: &str, code: &str| {
        row(id, kind, &format!("request-{id}"))
            .replace("token_commitment,", "token_commitment,code_commitment,")
            .replace(
                "zeroblob(32),zeroblob(16)",
                &format!("zeroblob(32),{code},zeroblob(16)"),
            )
    };
    for (sql, accepted) in [
        (insert("new-link", "magic_link", "zeroblob(32)"), true),
        (insert("short", "magic_link", "zeroblob(31)"), false),
        (insert("new-code", "otp", "zeroblob(32)"), false),
        (
            "UPDATE human_challenges SET code_commitment=randomblob(32) WHERE challenge_id='new-link'"
                .to_owned(),
            false,
        ),
        (
            "UPDATE human_challenges SET code_commitment=zeroblob(32) WHERE challenge_id='link'"
                .to_owned(),
            false,
        ),
    ] {
        assert_eq!(
            sqlx::query(sqlx::AssertSqlSafe(sql.as_str())).execute(&raw).await.is_ok(),
            accepted,
            "{sql}"
        );
    }
    raw.close().await;
}

#[tokio::test]
async fn v30_backup_points_survive_the_backup_check_upgrade() {
    let root = tempfile::tempdir().unwrap();
    let scripts = tempfile::tempdir().unwrap();
    let source = concat!(env!("CARGO_MANIFEST_DIR"), "/migrations");
    for entry in std::fs::read_dir(source).unwrap() {
        let entry = entry.unwrap();
        if entry.file_name().to_str().unwrap() < "0031" {
            std::fs::copy(entry.path(), scripts.path().join(entry.file_name())).unwrap();
        }
    }
    let raw = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            sqlx::sqlite::SqliteConnectOptions::new()
                .filename(root.path().join("published-v30.sqlite"))
                .create_if_missing(true)
                .foreign_keys(true),
        )
        .await
        .unwrap();
    let run = async || Migrator::new(scripts.path()).await.unwrap().run(&raw).await;
    run().await.unwrap();
    let point = "ab".repeat(32);
    let ok = async |sql: String| {
        sqlx::query(sqlx::AssertSqlSafe(sql))
            .execute(&raw)
            .await
            .is_ok()
    };
    assert!(
        ok(format!(
            "INSERT INTO controller_backup_points VALUES('{point}','frequent','{{}}','{point}','{point}',7)"
        ))
        .await
    );
    std::fs::copy(
        format!("{source}/0031_backup_check.sql"),
        scripts.path().join("0031_backup_check.sql"),
    )
    .unwrap();
    run().await.unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT recorded_at FROM controller_backup_points")
            .fetch_one(&raw)
            .await
            .unwrap(),
        7
    );
    // One row, for a recorded point only.
    let unknown = "cd".repeat(32);
    for (sql, accepted) in [
        (
            format!("INSERT INTO controller_backup_check VALUES(1,'{unknown}',8)"),
            false,
        ),
        (
            format!("INSERT INTO controller_backup_check VALUES(2,'{point}',8)"),
            false,
        ),
        (
            format!("INSERT INTO controller_backup_check VALUES(1,'{point}',-1)"),
            false,
        ),
        (
            format!("INSERT INTO controller_backup_check VALUES(1,'{point}',8)"),
            true,
        ),
        (
            format!("INSERT INTO controller_backup_check VALUES(1,'{point}',9)"),
            false,
        ),
        (
            "UPDATE controller_backup_check SET checked_at=9".to_owned(),
            true,
        ),
    ] {
        assert_eq!(ok(sql.clone()).await, accepted, "{sql}");
    }
    raw.close().await;
}
