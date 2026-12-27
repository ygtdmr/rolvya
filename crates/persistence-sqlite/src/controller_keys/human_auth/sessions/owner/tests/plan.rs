//! RC-03: Owner-only planning, deliberate review and exact-action first
//! activation of the frozen plan. Planner output is untrusted.
use super::*;
use crate::orchestration::planning::{PlanningAuthority, synthetic::SyntheticPlanner};
use rolvya_domain::{
    ids::{PlanVersion, TaskId},
    plan::{PlanContent, TaskRef},
};

fn planner(f: &mut Fixture) -> Arc<SyntheticPlanner> {
    let p = Arc::new(SyntheticPlanner::default());
    f.s.a.auth.planning = p.clone() as Arc<dyn PlanningAuthority>;
    p
}
impl Fixture {
    async fn draft(&self, s: &SessionTicket) -> Result<PlanDraftReceipt, AuthError> {
        self.s
            .a
            .auth
            .request_plan_draft(
                &s.handle,
                &self.project,
                "Deliver the reviewed synthetic goal",
                &self.ctx(s, Operation::Write, 7),
            )
            .await
    }
    async fn review(&self, s: &SessionTicket) -> Result<Option<PlanReview>, AuthError> {
        match self
            .s
            .a
            .auth
            .plan_review(&s.handle, &self.project, &self.ctx(s, Operation::Read, 8))
            .await?
        {
            PlanReviewRead::Review(r) => Ok(Some(*r)),
            PlanReviewRead::Denied => Ok(None),
            PlanReviewRead::NoPlan => panic!("an existing head must be reviewable"),
        }
    }
}
fn activation(r: &PlanDraftReceipt) -> OwnerAction {
    OwnerAction::plan_activation(
        &rolvya_domain::ids::PlanId::new(r.plan_id.clone()).unwrap(),
        r.version,
        &r.fingerprint,
    )
    .unwrap()
}
async fn scalar(f: &Fixture, sql: &str) -> i64 {
    sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
        .fetch_one(&f.s.a.store.pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn owner_drafts_reviews_and_activates_the_exact_frozen_plan_once() {
    let mut f = Fixture::new().await;
    let p = planner(&mut f);
    // Only an explicit absence of any head may lead to a draft request.
    let none =
        f.s.a
            .auth
            .plan_review(
                &f.owner.handle,
                &f.project,
                &f.ctx(&f.owner, Operation::Read, 8),
            )
            .await;
    assert!(matches!(none, Ok(PlanReviewRead::NoPlan)), "{none:?}");
    let draft = f.draft(&f.owner).await.unwrap();
    assert_eq!(
        (draft.plan_id.as_str(), draft.version, draft.tasks),
        ("main", 1, 4)
    );
    // The planner received only the controller-assigned key and bounded goal.
    let requests = p.requests.lock().unwrap().clone();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].key.project_id, f.project);
    // Drafting creates no activation, runtime, admission or spending state.
    for table in [
        "activation_events",
        "task_runtime",
        "task_attempts",
        "budget_approvals",
    ] {
        assert_eq!(f.s.a.count(table).await, 0, "{table}");
    }
    let review = f.review(&f.owner).await.unwrap().unwrap();
    assert_eq!(review.state, "draft");
    assert_eq!(review.fingerprint, draft.fingerprint);
    assert_eq!(review.tasks.len(), 4);
    assert!(review.budget.is_none());
    let leaf = review.tasks.iter().find(|t| t.id == "task-c").unwrap();
    assert_eq!(leaf.dependencies, vec!["group-g".to_owned()]);
    assert_eq!(leaf.model.as_deref(), Some("synthetic/model"));
    // Private task material never reaches the review read model.
    let text = serde_json::to_string(&review).unwrap();
    for private in [
        "synthetic-connection",
        "synthetic/context",
        "Exercise pure domain behavior only",
    ] {
        assert!(!text.contains(private), "{private}");
    }
    let a = activation(&draft);
    let id = f.prepare(&a).await;
    // No fresh proof, no activation.
    assert!(f.execute(&id, &a).await.is_err());
    assert_eq!(f.s.a.count("activation_events").await, 0);
    f.prove(&id).await;
    let receipt = f.execute(&id, &a).await.unwrap();
    let sequence = receipt.activation_sequence.unwrap();
    assert!(receipt.financial_sequence.is_none());
    // The verified human Owner, not the legacy owner_actor, is the recorded actor.
    let actor: String = sqlx::query_scalar("SELECT actor FROM activation_events WHERE sequence=?")
        .bind(sequence)
        .fetch_one(&f.s.a.store.pool)
        .await
        .unwrap();
    assert_eq!(actor, f.s.user.0);
    assert_eq!(f.s.a.count("task_runtime").await, 4);
    assert_eq!(f.s.a.count("task_attempts").await, 0);
    // A consumed proof cannot be replayed into a second effect.
    assert!(f.execute(&id, &a).await.is_err());
    assert_eq!(f.s.a.count("activation_events").await, 1);
    assert_eq!(f.review(&f.owner).await.unwrap().unwrap().state, "active");
    // One active plan per project: no further draft or activation.
    assert!(matches!(f.draft(&f.owner).await, Err(AuthError::Conflict)));
    assert_eq!(
        scalar(
            &f,
            "SELECT count(*) FROM human_governance_events WHERE event IN ('plan_drafted','action_committed')"
        )
        .await,
        2
    );
}

#[tokio::test]
async fn frozen_active_graph_rejects_every_mutation() {
    let mut f = Fixture::new().await;
    planner(&mut f);
    let draft = f.draft(&f.owner).await.unwrap();
    let a = activation(&draft);
    let id = f.prepare(&a).await;
    f.prove(&id).await;
    f.execute(&id, &a).await.unwrap();
    for sql in [
        "UPDATE plan_versions SET fingerprint=fingerprint WHERE state='active'",
        "DELETE FROM plan_versions WHERE state='active'",
        "INSERT INTO tasks(project_id,plan_id,version,task_id,parent_task_id,kind,definition) VALUES('project-a','main',1,'task-z',NULL,'executable_leaf','{}')",
        "UPDATE activation_events SET actor='other'",
        "DELETE FROM activation_events",
    ] {
        assert!(
            sqlx::query(sql).execute(&f.s.a.store.pool).await.is_err(),
            "{sql}"
        );
    }
    assert_eq!(f.s.a.count("tasks").await, 4);
}

#[tokio::test]
async fn editor_viewer_and_closed_planner_cannot_draft_review_or_activate() {
    let mut f = Fixture::new().await;
    planner(&mut f);
    let draft = f.draft(&f.owner).await.unwrap();
    let a = activation(&draft);
    for (n, role) in [(2, ProjectRole::Editor), (3, ProjectRole::Viewer)] {
        let member = f.account(n, true).await;
        let t = f.invite(&member, role).await;
        f.redeem(&member, &t).await.unwrap();
        assert!(matches!(
            f.draft(&member.session).await,
            Err(AuthError::Denied)
        ));
        assert!(f.review(&member.session).await.unwrap().is_none());
        assert!(
            f.s.a
                .auth
                .prepare_owner_action(
                    &member.session.handle,
                    &f.project,
                    &a,
                    &f.ctx(&member.session, Operation::Write, n)
                )
                .await
                .is_err()
        );
    }
    // The Owner's prepared action cannot be executed from another member's session.
    let id = f.prepare(&a).await;
    f.prove(&id).await;
    let editor = f.account(4, true).await;
    let t = f.invite(&editor, ProjectRole::Editor).await;
    f.redeem(&editor, &t).await.unwrap();
    assert!(
        f.s.a
            .auth
            .execute_owner_action(
                &editor.session.handle,
                &f.project,
                &id,
                &a,
                Confirmation::Affirmative,
                &f.ctx(&editor.session, Operation::Write, 4),
            )
            .await
            .is_err()
    );
    assert_eq!(f.s.a.count("activation_events").await, 0);
    // Production composition: no planner is installed.
    f.s.a.auth.planning = Arc::new(crate::orchestration::planning::ClosedPlanning);
    let other = ProjectId::new("project-b").unwrap();
    f.bind(&other).await;
    let closed =
        f.s.a
            .auth
            .request_plan_draft(
                &f.owner.handle,
                &other,
                "goal",
                &f.ctx(&f.owner, Operation::Write, 7),
            )
            .await;
    assert!(matches!(closed, Err(AuthError::Unavailable)));
    // A head the installed policy cannot re-validate is unreadable, never "no plan".
    let read =
        f.s.a
            .auth
            .plan_review(
                &f.owner.handle,
                &f.project,
                &f.ctx(&f.owner, Operation::Read, 8),
            )
            .await;
    assert!(matches!(read, Err(AuthError::Unavailable)), "{read:?}");
}

#[tokio::test]
async fn untrusted_planner_output_is_never_stored_when_invalid_or_rekeyed() {
    let mut f = Fixture::new().await;
    let p = planner(&mut f);
    let tampers: [fn(&mut PlanContent); 4] = [
        // A planner cannot choose another plan identity.
        |p| p.key.version = PlanVersion::new(9).unwrap(),
        // Cyclic dependency.
        |p| {
            let c = TaskRef {
                plan: p.key.clone(),
                task_id: TaskId::new("task-c").unwrap(),
            };
            p.tasks[1].dependencies.push(c);
        },
        // Unauthorized model assignment.
        |p| p.tasks[1].execution.as_mut().unwrap().model = "paid/unknown".into(),
        // Dangling parent.
        |p| p.tasks[2].parent.as_mut().unwrap().task_id = TaskId::new("missing").unwrap(),
    ];
    for tamper in tampers {
        *p.tamper.lock().unwrap() = Some(tamper);
        assert!(matches!(f.draft(&f.owner).await, Err(AuthError::Denied)));
        assert_eq!(f.s.a.count("plan_versions").await, 0);
    }
    assert_eq!(
        scalar(
            &f,
            "SELECT count(*) FROM human_governance_events WHERE event='plan_drafted'"
        )
        .await,
        0
    );
}

#[tokio::test]
async fn stale_or_substituted_revision_does_not_consume_the_proof() {
    let mut f = Fixture::new().await;
    planner(&mut f);
    let first = f.draft(&f.owner).await.unwrap();
    let a = activation(&first);
    let id = f.prepare(&a).await;
    f.prove(&id).await;
    // A substituted fingerprint is not the action the proof binds.
    let mut other = first.clone();
    other.fingerprint = "f".repeat(64);
    assert!(f.execute(&id, &activation(&other)).await.is_err());
    // A newer draft makes the reviewed revision stale.
    let second = f.draft(&f.owner).await.unwrap();
    assert_eq!(second.version, 2);
    assert!(matches!(
        f.execute(&id, &a).await,
        Err(AuthError::StaleVersion)
    ));
    assert_eq!(f.s.a.count("activation_events").await, 0);
    assert_eq!(f.s.a.count("human_owner_effects").await, 0);
    // Preparing the stale revision is refused outright.
    assert!(
        f.s.a
            .auth
            .prepare_owner_action(
                &f.owner.handle,
                &f.project,
                &a,
                &f.ctx(&f.owner, Operation::Write, 2)
            )
            .await
            .is_err()
    );
}

#[tokio::test]
async fn legacy_plan_authority_cannot_draft_or_activate_a_human_bound_project() {
    let mut f = Fixture::new().await;
    planner(&mut f);
    let draft = f.draft(&f.owner).await.unwrap();
    let store = &f.s.a.store;
    let legacy = crate::PrincipalId::new("legacy-only-actor").unwrap();
    struct Any;
    impl crate::PlanAuthorization for Any {
        fn permits(
            &self,
            _: &crate::PrincipalId,
            _: &crate::PrincipalId,
            _: &crate::Revision,
            _: crate::PlanOperation,
        ) -> bool {
            true
        }
    }
    let key = rolvya_domain::plan::PlanKey {
        project_id: f.project.clone(),
        plan_id: rolvya_domain::ids::PlanId::new(draft.plan_id.clone()).unwrap(),
        version: PlanVersion::new(draft.version).unwrap(),
    };
    let revision = crate::Revision {
        key,
        fingerprint: draft.fingerprint.clone(),
    };
    let activated = store
        .activate(
            &revision,
            &crate::RequestId::new("legacy-activation").unwrap(),
            &legacy,
            &Any,
            &crate::resilience::synthetic::Authority::default(),
            rolvya_plan_validator::Limits::default(),
        )
        .await;
    assert!(matches!(activated, Err(crate::StoreError::Forbidden)));
    assert_eq!(f.s.a.count("activation_events").await, 0);
}

impl Fixture {
    async fn conversations(&self, s: &SessionTicket) -> Option<super::super::PlanConversations> {
        match self
            .s
            .a
            .auth
            .plan_conversations(&s.handle, &self.project, &self.ctx(s, Operation::Read, 9))
            .await
            .unwrap()
        {
            super::super::PlanConversationsRead::List(l) => Some(l),
            super::super::PlanConversationsRead::Denied => None,
        }
    }
    async fn archive(&self, s: &SessionTicket, version: u64, on: bool) -> Result<(), AuthError> {
        self.s
            .a
            .auth
            .archive_plan_conversation(
                &s.handle,
                &self.project,
                "main",
                version,
                on,
                &self.ctx(s, Operation::Write, 10),
            )
            .await
    }
    async fn delete(&self, s: &SessionTicket, version: u64, fp: &str) -> Result<(), AuthError> {
        self.s
            .a
            .auth
            .delete_plan_draft(
                &s.handle,
                &self.project,
                "main",
                version,
                fp,
                &self.ctx(s, Operation::Write, 11),
            )
            .await
    }
    async fn review_at(&self, version: u64) -> PlanReview {
        match self
            .s
            .a
            .auth
            .plan_review_at(
                &self.owner.handle,
                &self.project,
                Some(("main", version)),
                &self.ctx(&self.owner, Operation::Read, 12),
            )
            .await
            .unwrap()
        {
            PlanReviewRead::Review(r) => *r,
            other => panic!("{other:?}"),
        }
    }
}

#[tokio::test]
async fn plan_conversations_keep_goals_archive_reversibly_and_delete_only_drafts() {
    let mut f = Fixture::new().await;
    planner(&mut f);
    let first = f.draft(&f.owner).await.unwrap();
    let second = f.draft(&f.owner).await.unwrap();
    assert_eq!((first.version, second.version), (1, 2));
    let list = f.conversations(&f.owner).await.unwrap();
    assert!(list.can_draft && list.blocked.is_none() && !list.truncated);
    let shown: Vec<_> = list
        .conversations
        .iter()
        .map(|c| (c.version, c.state, c.head, c.archived, c.goal.as_deref()))
        .collect();
    assert_eq!(
        shown,
        vec![
            (
                2,
                "draft",
                true,
                false,
                Some("Deliver the reviewed synthetic goal")
            ),
            (
                1,
                "draft",
                false,
                false,
                Some("Deliver the reviewed synthetic goal")
            ),
        ]
    );
    let events = |kind: &'static str| {
        let f = &f;
        async move {
            sqlx::query_scalar::<_, i64>(
                "SELECT count(*) FROM human_governance_events WHERE event=?",
            )
            .bind(kind)
            .fetch_one(&f.s.a.store.pool)
            .await
            .unwrap()
        }
    };
    // Archive is reversible, idempotent and recorded once per change.
    f.archive(&f.owner, 1, true).await.unwrap();
    f.archive(&f.owner, 1, true).await.unwrap();
    assert!(f.conversations(&f.owner).await.unwrap().conversations[1].archived);
    assert_eq!(events("plan_archived").await, 1);
    f.archive(&f.owner, 1, false).await.unwrap();
    assert!(!f.conversations(&f.owner).await.unwrap().conversations[1].archived);
    assert_eq!(events("plan_unarchived").await, 1);
    assert!(matches!(
        f.archive(&f.owner, 7, true).await,
        Err(AuthError::StaleVersion)
    ));
    // Deleting needs the exact draft; the head falls back to the newest version.
    assert!(matches!(
        f.delete(&f.owner, 2, &first.fingerprint).await,
        Err(AuthError::StaleVersion)
    ));
    f.delete(&f.owner, 2, &second.fingerprint).await.unwrap();
    assert_eq!(events("plan_draft_deleted").await, 1);
    let review = f.review(&f.owner).await.unwrap().unwrap();
    assert_eq!((review.version, review.head), (1, true));
    assert_eq!(
        review.goal.as_deref(),
        Some("Deliver the reviewed synthetic goal")
    );
    assert_eq!(
        scalar(&f, "SELECT count(*) FROM tasks WHERE version=2").await,
        0
    );
    assert_eq!(
        scalar(
            &f,
            "SELECT count(*) FROM plan_conversations WHERE version=2 AND goal IS NULL AND deleted_at IS NOT NULL"
        )
        .await,
        1
    );
    assert!(matches!(
        f.delete(&f.owner, 2, &second.fingerprint).await,
        Err(AuthError::StaleVersion)
    ));
    // A deleted version number is never reused.
    let third = f.draft(&f.owner).await.unwrap();
    assert_eq!(third.version, 3);
    let older = f.review_at(1).await;
    assert_eq!((older.state, older.head), ("draft", false));
    // The active plan can be archived but never deleted, and blocks new drafts.
    let a = activation(&third);
    let id = f.prepare(&a).await;
    f.prove(&id).await;
    f.execute(&id, &a).await.unwrap();
    assert!(matches!(
        f.delete(&f.owner, 3, &third.fingerprint).await,
        Err(AuthError::Conflict)
    ));
    assert!(
        sqlx::query("UPDATE plan_conversations SET deleted_at=1,goal=NULL WHERE version=3")
            .execute(&f.s.a.store.pool)
            .await
            .is_err(),
        "the schema itself keeps an active plan's conversation"
    );
    f.archive(&f.owner, 3, true).await.unwrap();
    let list = f.conversations(&f.owner).await.unwrap();
    assert_eq!((list.can_draft, list.blocked), (false, Some("active_plan")));
    assert_eq!(
        (list.conversations[0].version, list.conversations[0].state),
        (3, "active")
    );
    // An older draft beside the active plan can still be deleted; the head stays.
    let v1 = f.review_at(1).await.fingerprint;
    f.delete(&f.owner, 1, &v1).await.unwrap();
    let review = f.review(&f.owner).await.unwrap().unwrap();
    assert_eq!(
        (review.version, review.state, review.head),
        (3, "active", true)
    );
    // The panel snapshot now carries the goal the plan was requested with.
    let snapshot =
        f.s.a
            .auth
            .panel_snapshot(
                &f.owner.handle,
                &f.project,
                &f.ctx(&f.owner, Operation::Read, 13),
            )
            .await
            .unwrap();
    assert_eq!(snapshot.project.goal, "Deliver the reviewed synthetic goal");
    // Tombstones and conversations are never removed.
    assert!(
        sqlx::query("DELETE FROM plan_conversations")
            .execute(&f.s.a.store.pool)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn only_the_owner_lists_archives_or_deletes_plan_conversations() {
    let mut f = Fixture::new().await;
    planner(&mut f);
    let draft = f.draft(&f.owner).await.unwrap();
    for (n, role) in [(2, ProjectRole::Editor), (3, ProjectRole::Viewer)] {
        let member = f.account(n, true).await;
        let t = f.invite(&member, role).await;
        f.redeem(&member, &t).await.unwrap();
        assert!(f.conversations(&member.session).await.is_none());
        assert!(matches!(
            f.archive(&member.session, 1, true).await,
            Err(AuthError::Denied)
        ));
        assert!(matches!(
            f.delete(&member.session, 1, &draft.fingerprint).await,
            Err(AuthError::Denied)
        ));
    }
    assert_eq!(f.s.a.count("plan_versions").await, 1);
    assert_eq!(
        scalar(
            &f,
            "SELECT count(*) FROM plan_conversations WHERE archived_at IS NOT NULL OR deleted_at IS NOT NULL"
        )
        .await,
        0
    );
}
