use super::*;
use crate::controller_keys::operations::external_authority_available;

async fn hold(f: &Fixture) -> String {
    let id = hex(&random::<32>().unwrap()[..]);
    sqlx::query("INSERT INTO controller_restore_holds VALUES(?,?,?,?)")
        .bind(&id)
        .bind(hex(&random::<32>().unwrap()[..]))
        .bind("c".repeat(64))
        .bind(f.s.a.now())
        .execute(&f.s.a.store.pool)
        .await
        .unwrap();
    id
}
async fn available(f: &Fixture, p: &ProjectId) -> bool {
    let mut c = f.s.a.store.pool.acquire().await.unwrap();
    external_authority_available(&mut c, p).await.unwrap()
}
async fn status(f: &Fixture) -> serde_json::Value {
    let read =
        f.s.a
            .auth
            .restore_release(
                &f.owner.handle,
                &f.project,
                &f.ctx(&f.owner, Operation::Read, 1),
            )
            .await
            .unwrap();
    match read {
        super::super::activity::ArchiveRead::Found(v) => v,
        _ => panic!("the Owner reads the hold"),
    }
}
fn release(v: &serde_json::Value) -> OwnerAction {
    OwnerAction::restore_release(
        v["hold"]["restore"].as_str().unwrap(),
        v["hold"]["evidence"].as_str().unwrap(),
    )
    .unwrap()
}
async fn try_prepare(f: &Fixture, a: &OwnerAction) -> Result<OwnerActionId, AuthError> {
    f.s.a
        .auth
        .prepare_owner_action(
            &f.owner.handle,
            &f.project,
            a,
            &f.ctx(&f.owner, Operation::Write, 2),
        )
        .await
}

#[tokio::test]
async fn owner_releases_only_the_reviewed_project_and_a_later_restore_holds_again() {
    let f = Fixture::new().await;
    let other = ProjectId::new("project-b").unwrap();
    f.bind(&other).await;
    assert!(status(&f).await["hold"].is_null());
    let restore = hold(&f).await;
    assert!(!available(&f, &f.project).await && !available(&f, &other).await);

    let v = status(&f).await;
    assert_eq!(v["hold"]["restore"], restore);
    assert_eq!(v["hold"]["blocked"], false);
    let action = release(&v);
    let id = f.prepare(&action).await;
    assert!(
        f.execute(&id, &action).await.is_err(),
        "a prepared release without a fresh proof releases nothing"
    );
    assert!(!available(&f, &f.project).await);
    f.prove(&id).await;
    f.execute(&id, &action).await.unwrap();
    assert!(available(&f, &f.project).await);
    assert!(
        !available(&f, &other).await,
        "one Owner decision covers one project"
    );
    assert!(f.execute(&id, &action).await.is_err(), "consumed once");

    let row = sqlx::query("SELECT * FROM controller_restore_releases")
        .fetch_one(&f.s.a.store.pool)
        .await
        .unwrap();
    assert_eq!(row.get::<&str, _>("actor"), f.s.user.0);
    assert_eq!(row.get::<&str, _>("action_id"), id.as_str());
    let evidence: &str = row.get("evidence");
    assert_eq!(
        hex(&Sha256::digest(evidence)),
        row.get::<&str, _>("evidence_sha256")
    );
    assert!(evidence.contains("no_unrecorded_external_effects_after_backup"));
    for statement in [
        "UPDATE controller_restore_releases SET released_at=0",
        "DELETE FROM controller_restore_releases",
        "DELETE FROM controller_restore_holds",
    ] {
        assert!(
            sqlx::query(statement)
                .execute(&f.s.a.store.pool)
                .await
                .is_err(),
            "{statement}"
        );
    }

    // The released backup is restored again: its old release must not cover the new hold.
    hold(&f).await;
    assert!(!available(&f, &f.project).await);
    let v = status(&f).await;
    assert_eq!(v["hold"]["restores"].as_array().unwrap().len(), 1);
    assert_eq!(v["releases"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn a_changed_state_or_a_second_restore_invalidates_a_proven_release() {
    let f = Fixture::new().await;
    hold(&f).await;
    let action = release(&status(&f).await);
    let id = f.prepare(&action).await;
    f.prove(&id).await;
    hold(&f).await;
    assert!(matches!(
        f.execute(&id, &action).await,
        Err(AuthError::StaleVersion)
    ));
    assert!(!available(&f, &f.project).await);
    // The new reconciliation names both holds, and one proof releases both.
    let v = status(&f).await;
    assert_eq!(v["hold"]["restores"].as_array().unwrap().len(), 2);
    let action = release(&v);
    let id = f.prepare(&action).await;
    f.prove(&id).await;
    // Money changed after the proof: the reviewed evidence no longer describes the project.
    let ceiling = budget(0, 0, 500);
    let approval = f.prepare(&ceiling).await;
    f.prove(&approval).await;
    f.execute(&approval, &ceiling).await.unwrap();
    assert!(matches!(
        f.execute(&id, &action).await,
        Err(AuthError::StaleVersion)
    ));
    let action = release(&status(&f).await);
    let id = f.prepare(&action).await;
    f.prove(&id).await;
    f.execute(&id, &action).await.unwrap();
    assert!(available(&f, &f.project).await);
    assert_eq!(f.s.a.count("controller_restore_releases").await, 2);
}

#[tokio::test]
async fn unfinished_money_refuses_with_its_reason_until_it_is_settled() {
    let f = Fixture::new().await;
    let ceiling = budget(0, 0, 500);
    let approval = f.prepare(&ceiling).await;
    f.prove(&approval).await;
    f.execute(&approval, &ceiling).await.unwrap();
    // An unfinished liability as a backup could contain it.
    let revision = |version: i64, uncertain: i64, finalized: i64| {
        let pool = f.s.a.store.pool.clone();
        let project = f.project.clone();
        async move {
            let columns: Vec<String> =
                sqlx::query_scalar("SELECT name FROM pragma_table_info('financial_events')")
                    .fetch_all(&pool)
                    .await
                    .unwrap();
            let values: Vec<String> = columns
                .iter()
                .map(|c| match c.as_str() {
                    "sequence" => "(SELECT max(sequence)+1 FROM financial_events)".into(),
                    "request_id" => format!("'fixture-{version}'"),
                    "kind" => "'report'".into(),
                    other => other.to_owned(),
                })
                .collect();
            let sql = format!(
                "INSERT INTO financial_events({}) SELECT {} FROM financial_events WHERE project_id='{}' ORDER BY sequence LIMIT 1",
                columns.join(","),
                values.join(","),
                project.as_str()
            );
            sqlx::query(sqlx::AssertSqlSafe(sql))
                .execute(&pool)
                .await
                .unwrap();
            sqlx::query("INSERT INTO liability_revisions VALUES((SELECT max(sequence) FROM financial_events),?,'attempt-x',?,?,?)")
                .bind(project.as_str())
                .bind(version)
                .bind(uncertain)
                .bind(finalized)
                .execute(&pool)
                .await
                .unwrap();
        }
    };
    revision(1, 1, 0).await;
    hold(&f).await;
    let v = status(&f).await;
    assert_eq!(v["hold"]["blocked"], true);
    assert_eq!(
        v["hold"]["checks"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["open"] != 0)
            .map(|c| c["name"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["spending"]
    );
    assert!(matches!(
        try_prepare(&f, &release(&v)).await,
        Err(AuthError::Conflict)
    ));
    revision(2, 0, 1).await;
    let v = status(&f).await;
    assert_eq!(v["hold"]["blocked"], false);
    try_prepare(&f, &release(&v)).await.unwrap();
}

#[tokio::test]
async fn other_roles_forged_evidence_and_direct_rows_release_nothing() {
    let f = Fixture::new().await;
    let restore = hold(&f).await;
    let v = status(&f).await;
    let action = release(&v);
    for role in [ProjectRole::Editor, ProjectRole::Viewer] {
        let a = f
            .account(if role == ProjectRole::Editor { 7 } else { 8 }, true)
            .await;
        let t = f.invite(&a, role).await;
        f.redeem(&a, &t).await.unwrap();
        assert!(matches!(
            f.s.a
                .auth
                .prepare_owner_action(
                    &a.session.handle,
                    &f.project,
                    &action,
                    &f.ctx(&a.session, Operation::Write, 7)
                )
                .await,
            Err(AuthError::Denied)
        ));
        assert!(matches!(
            f.s.a
                .auth
                .restore_release(
                    &a.session.handle,
                    &f.project,
                    &f.ctx(&a.session, Operation::Read, 7)
                )
                .await
                .unwrap(),
            super::super::activity::ArchiveRead::Denied
        ));
    }
    let evidence = v["hold"]["evidence"].as_str().unwrap();
    for (r, e) in [
        (restore.as_str(), "0".repeat(64)),
        (&"0".repeat(64), evidence.to_owned()),
    ] {
        let forged = OwnerAction::restore_release(r, &e).unwrap();
        assert!(matches!(
            try_prepare(&f, &forged).await,
            Err(AuthError::StaleVersion)
        ));
    }
    assert!(OwnerAction::restore_release(&restore, "short").is_err());
    // A proven budget action is not consent to a release, even for a direct writer.
    let ceiling = budget(0, 0, 500);
    let approval = f.prepare(&ceiling).await;
    f.prove(&approval).await;
    assert!(
        sqlx::query("INSERT INTO controller_restore_releases VALUES(?,?,?,?,'{}',?,1)")
            .bind(&restore)
            .bind(f.project.as_str())
            .bind(approval.as_str())
            .bind(&f.s.user.0)
            .bind(evidence)
            .execute(&f.s.a.store.pool)
            .await
            .is_err()
    );
    assert!(!available(&f, &f.project).await);
}
