//! Role, secret and task definition per attempt against a stateful private AWS.
use super::*;
use run::resources_fixture::Cloud;

struct Attempt {
    f: Fixture<AwsAuthority>,
    lease: crate::admission::LeaseRef,
    pattern: ExpectedExecution,
    cloud: Arc<Cloud>,
}
impl Attempt {
    async fn new() -> Self {
        let f = Fixture::with_authority_runtime(AwsAuthority::default(), 60).await;
        let lease = f.lease("task-a").await;
        let mut tx = f.store.pool.begin().await.unwrap();
        let (cmd, _, _) = worker_control::command(&mut tx, &lease).await.unwrap();
        tx.commit().await.unwrap();
        let mut e = aws::fixture::expected("task-a");
        let key = f.bootstrap.load_existing().await.unwrap();
        e.installation = super::super::super::super::hex(&key.metadata().installation.0);
        e.binding = cmd.binding().clone();
        e.command_digest = Digest::new(cmd.digest().unwrap()).unwrap();
        e.authorization_until = synthetic::T + 120;
        let w = &mut e.workload;
        (w.task_role, w.task_definition) = FargateWorkload::pattern(&w.cluster).unwrap();
        w.coding_isolation = Some(CodingIsolation::CredentialProxyV1);
        w.command = vec!["rolvya-coding-worker".into(), "--provider-proxy".into()];
        w.attempt_resources = Some(Box::new(run::AttemptResources {
            boundary: PolicyArn::parse("arn:aws:iam::123456789012:policy/rolvya-attempt-boundary")
                .unwrap(),
            controller: "https://[2001:db8::1]:8444/".into(),
        }));
        w.validate().unwrap();
        e.operation_token = e.expected_operation_token().unwrap();
        let (identity, _) = Self::identity(&f, &e).await;
        identity
            .enroll_account(&aws::fixture::enrollment(&e))
            .await
            .unwrap();
        Self {
            f,
            lease,
            pattern: e,
            cloud: Arc::new(Cloud::default()),
        }
    }
    async fn identity(
        f: &Fixture<AwsAuthority>,
        e: &ExpectedExecution,
    ) -> (Arc<FargateIdentity>, Arc<aws::fixture::FixtureAuthority>) {
        let http = aws::fixture::AwsFixture::new(e).http();
        aws::fixture::open(&f.bootstrap, f.policy.clone(), f.clock.clone(), e, http).await
    }
    /// A freshly opened controller; `e` is what the simulated launch accepts.
    async fn open(
        &self,
        e: &ExpectedExecution,
    ) -> (run::FargateExecution, Arc<run::fixture::World>) {
        let (identity, _) = Self::identity(&self.f, e).await;
        let path = self.f.root.path().join("external-aws.sqlite");
        let world = run::fixture::World::new(&path, vec![e.clone()]).await;
        *world.resources.lock().unwrap() = Some(self.cloud.clone());
        (
            run::fixture::open(identity, world.clone(), true).await,
            world,
        )
    }
    async fn create(&self) -> Result<run::BootstrapAllocation, AwsIdentityError> {
        self.open(&self.pattern)
            .await
            .0
            .create_attempt_resources(&self.lease, &self.pattern.account_ref, synthetic::T + 90)
            .await
    }
    /// The approved workload with this attempt's own role and definition.
    fn launched(&self, a: &run::BootstrapAllocation) -> ExpectedExecution {
        let mut e = self.pattern.clone();
        let made = self.cloud.0.lock().unwrap();
        let arn = made.definitions.keys().next().unwrap();
        e.workload.task_role = a.task_role.clone();
        e.workload.task_definition = TaskDefinitionArn::parse(arn).unwrap();
        e.operation_token = e.expected_operation_token().unwrap();
        e
    }
    async fn dispatch(&self, adapter: &run::FargateExecution) -> DispatchState {
        let (policy, clock) = (self.f.policy.as_ref(), self.f.clock.as_ref());
        let d = OutboxDispatcher::new(self.f.store.clone());
        let ticket = d
            .claim(
                &self.lease,
                &self.f.policy.actor(),
                policy,
                clock,
                Limits::default(),
            )
            .await
            .unwrap();
        d.dispatch(&ticket, adapter, policy, clock, Limits::default())
            .await
            .unwrap()
    }
    async fn steps(&self) -> Vec<String> {
        sqlx::query_scalar("SELECT kind FROM aws_attempt_resource_events ORDER BY revision")
            .fetch_all(&self.f.store.pool)
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn attempt_resources_live_from_creation_through_launch_to_removal() {
    let a = Attempt::new().await;
    let allocation = a.create().await.unwrap();
    assert_eq!(a.cloud.count(), (1, 1, 1));
    {
        let s = a.cloud.0.lock().unwrap();
        let (role, policies) = s.roles.values().next().unwrap();
        assert_eq!(role["Path"], "/rolvya/attempt/");
        assert_eq!(
            role["PermissionsBoundary"],
            "arn:aws:iam::123456789012:policy/rolvya-attempt-boundary"
        );
        // The role may read this one secret and do nothing else.
        let policy: serde_json::Value =
            serde_json::from_str(policies.values().next().unwrap()).unwrap();
        assert_eq!(policies.len(), 1);
        assert_eq!(
            policy["Statement"],
            serde_json::json!([{"Effect":"Allow","Action":"secretsmanager:GetSecretValue","Resource":allocation.secret}])
        );
        let d = s.definitions.values().next().unwrap();
        assert_eq!(
            d["containerDefinitions"][0]["dockerLabels"],
            serde_json::json!({"rolvya.controller":"https://[2001:db8::1]:8444/","rolvya.bootstrap-secret":allocation.secret})
        );
    }
    // Again after a restart: the same resources, and nothing new at AWS.
    assert_eq!(a.create().await.unwrap(), allocation);
    assert_eq!(a.cloud.called("CreateRole"), 1);
    let e = a.launched(&allocation);
    let (adapter, world) = a.open(&e).await;
    let mut wrong = allocation.clone();
    wrong.secret = SecretArn::parse(
        "arn:aws:secretsmanager:eu-central-1:123456789012:secret:rolvya/attempt/other-AbCdEf",
    )
    .unwrap();
    let bounds = exposure(synthetic::T);
    assert_eq!(
        adapter
            .prepare(&a.lease, &e.account_ref, &wrong, &bounds)
            .await,
        Err(AwsIdentityError::ScopeMismatch)
    );
    let r = adapter
        .prepare(&a.lease, &e.account_ref, &allocation, &bounds)
        .await
        .unwrap();
    assert_eq!(r.workload, e.workload);
    assert_eq!(a.dispatch(&adapter).await, DispatchState::Active);
    assert_eq!(world.count().await, 1);
    // Nothing is taken away from a task that may still run, not even after its lease.
    a.f.clock.advance_to(synthetic::T + 60).unwrap();
    assert!(adapter.remove_attempt_resources(&a.lease).await.is_err());
    adapter
        .stop(&a.lease, run::StopReason::RuntimeLimit)
        .await
        .unwrap();
    assert!(adapter.remove_attempt_resources(&a.lease).await.is_err());
    assert_eq!(a.cloud.count(), (1, 1, 1));
    *world.status.lock().unwrap() = "STOPPED".into();
    adapter.reconcile(&a.lease).await.unwrap();
    adapter.request_cleanup(&a.lease).await.unwrap();
    adapter.remove_attempt_resources(&a.lease).await.unwrap();
    assert_eq!(a.cloud.count(), (0, 0, 0));
    adapter.remove_attempt_resources(&a.lease).await.unwrap();
    assert_eq!(a.cloud.called("DeleteRole"), 1);
    assert_eq!(a.steps().await, ["ready", "removal_requested", "removed"]);
}
#[tokio::test]
async fn attempt_resources_survive_every_lost_answer_without_duplicates() {
    for call in [
        "CreateRole",
        "CreateSecret",
        "PutRolePolicy",
        "RegisterTaskDefinition",
    ] {
        let a = Attempt::new().await;
        a.cloud.0.lock().unwrap().lose_answer = Some(call.into());
        assert!(a.create().await.is_err(), "{call}");
        assert!(a.steps().await.is_empty(), "{call}");
        a.create().await.unwrap();
        assert_eq!(a.cloud.count(), (1, 1, 1), "{call}");
        assert_eq!(a.steps().await, ["ready"]);
    }
    for call in [
        "DeregisterTaskDefinition",
        "DeleteTaskDefinitions",
        "DeleteSecret",
        "DeleteRolePolicy",
        "DeleteRole",
    ] {
        let a = Attempt::new().await;
        a.create().await.unwrap();
        let (adapter, _) = a.open(&a.pattern).await;
        // The attempt still lives, so its resources stay.
        assert_eq!(
            adapter.remove_attempt_resources(&a.lease).await,
            Err(AwsIdentityError::Conflict)
        );
        a.f.clock.advance_to(synthetic::T + 100_000).unwrap();
        a.cloud.0.lock().unwrap().lose_answer = Some(call.into());
        assert!(
            adapter.remove_attempt_resources(&a.lease).await.is_err(),
            "{call}"
        );
        assert_eq!(a.steps().await, ["ready", "removal_requested"]);
        adapter.remove_attempt_resources(&a.lease).await.unwrap();
        assert_eq!(a.cloud.count(), (0, 0, 0), "{call}");
    }
}
#[tokio::test]
async fn foreign_or_changed_attempt_resources_are_neither_used_nor_deleted() {
    // What exists under the name must carry this attempt's tag.
    let a = Attempt::new().await;
    a.create().await.unwrap();
    {
        let mut s = a.cloud.0.lock().unwrap();
        let role = s.roles.values_mut().next().unwrap();
        role.0.insert("Tags.member.1.Value".into(), "other".into());
        s.secrets.values_mut().next().unwrap()["Tags"][0]["Value"] = "other".into();
        s.definitions.values_mut().next().unwrap()["tags"][0]["value"] = "other".into();
    }
    a.f.clock.advance_to(synthetic::T + 100_000).unwrap();
    let (adapter, _) = a.open(&a.pattern).await;
    assert_eq!(
        adapter.remove_attempt_resources(&a.lease).await,
        Err(AwsIdentityError::Conflict)
    );
    assert_eq!(a.cloud.count(), (1, 1, 1));
    // A role without the limit, or that others may take, is refused before it is used.
    for (field, value) in [
        (
            "PermissionsBoundary",
            "arn:aws:iam::123456789012:policy/AdministratorAccess",
        ),
        (
            "AssumeRolePolicyDocument",
            r#"{"Version":"2012-10-17","Statement":[]}"#,
        ),
    ] {
        let a = Attempt::new().await;
        a.cloud.0.lock().unwrap().lose_answer = Some("CreateRole".into());
        assert!(a.create().await.is_err());
        {
            let mut s = a.cloud.0.lock().unwrap();
            let role = s.roles.values_mut().next().unwrap();
            role.0.insert(field.into(), value.into());
        }
        assert_eq!(a.create().await, Err(AwsIdentityError::RoleMismatch));
        assert_eq!(a.cloud.count(), (1, 0, 0));
    }
}
#[tokio::test]
async fn a_task_definition_with_other_labels_is_never_launched() {
    for label in ["rolvya.controller", "rolvya.bootstrap-secret"] {
        let a = Attempt::new().await;
        let allocation = a.create().await.unwrap();
        let e = a.launched(&allocation);
        let (adapter, world) = a.open(&e).await;
        adapter
            .prepare(
                &a.lease,
                &e.account_ref,
                &allocation,
                &exposure(synthetic::T),
            )
            .await
            .unwrap();
        a.cloud
            .0
            .lock()
            .unwrap()
            .definitions
            .values_mut()
            .next()
            .unwrap()["containerDefinitions"][0]["dockerLabels"][label] =
            "https://elsewhere.example/".into();
        assert_eq!(a.dispatch(&adapter).await, DispatchState::Reconcile);
        assert_eq!(world.count().await, 0);
    }
}
#[tokio::test]
async fn a_pattern_is_no_workload_and_production_creates_nothing() {
    let a = Attempt::new().await;
    let w = &a.pattern.workload;
    let allocation = run::BootstrapAllocation {
        secret: SecretArn::parse(
            "arn:aws:secretsmanager:eu-central-1:123456789012:secret:rolvya/attempt/none-AbCdEf",
        )
        .unwrap(),
        task_role: w.task_role.clone(),
        expires_at: synthetic::T + 90,
    };
    let (adapter, _) = a.open(&a.pattern).await;
    let account = &a.pattern.account_ref;
    assert!(
        adapter
            .prepare(&a.lease, account, &allocation, &exposure(synthetic::T))
            .await
            .is_err()
    );
    let mut other = w.clone();
    other.task_role = RoleArn::parse("arn:aws:iam::123456789012:role/worker/task").unwrap();
    assert_eq!(other.validate(), Err(AwsIdentityError::RoleMismatch));
    let production = run::FargateExecution::open(&a.f.bootstrap, a.f.policy.clone())
        .await
        .unwrap();
    assert_eq!(
        production
            .create_attempt_resources(&a.lease, account, synthetic::T + 90)
            .await,
        Err(AwsIdentityError::LiveLaunchDisabled)
    );
    assert_eq!(
        production.remove_attempt_resources(&a.lease).await,
        Err(AwsIdentityError::LiveLaunchDisabled)
    );
    let plans: i64 = sqlx::query_scalar("SELECT count(*) FROM aws_attempt_resources")
        .fetch_one(&a.f.store.pool)
        .await
        .unwrap();
    assert_eq!(plans, 0);
}
