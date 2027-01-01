//! The whole trial of `docs/operations/aws-worker-trial.md`: two coding tasks from
//! admission to an accepted and a refused result. The same scenario runs against a
//! simulated AWS here and, started by hand after a separate approval, against the real one.
//!
//! Everything except AWS is private to this program: its database and keys, a made-up
//! Owner and project, a simulated Git remote and scripted answers instead of a model.
use super::*;
use crate::{
    RequestId,
    controller_keys::{
        provider_accounts::RegistryPolicy,
        worker_auth::{
            PrepareBootstrap,
            aws_fargate::{
                self as aws,
                execution::{
                    self as run,
                    trial::{self, Program, Trial, cloud::Cloud},
                    verifier::VerifierConfiguration,
                },
            },
            https::{
                HttpsWorkerServer,
                agent::{Adapter, fixture::proxy_provider},
                proxy::fixture_route,
                sources::AddressRange,
                tests::CodingNetwork,
            },
        },
    },
    finance::EvidenceRef,
};
use aws_smithy_runtime_api::client::http::SharedHttpConnector;
use run::ExecutionAdapter;
use std::{sync::Mutex, time::Duration};
use zeroize::Zeroizing;

type Policy = RegistryPolicy<synthetic::Authority>;
/// Time that stays for stopping and removing after the trial may start nothing more.
const CLEANUP_SECONDS: i64 = 900;
/// A launch must have delivered its secret after this time.
const LAUNCH_SECONDS: i64 = 90;
const VERIFIER_SECONDS: u32 = 120;

/// Where the trial runs. Nothing here can change after the start.
struct Place {
    /// The approved workload of a coding worker, without controller address.
    workload: aws::FargateWorkload,
    boundary: aws::PolicyArn,
    verifier: Program,
    /// SHA-256 of `/usr/bin/dash` in the verifier image.
    shell: Digest,
    listener: tokio::net::TcpListener,
    /// The worker listener's name or address, and its port.
    controller: (String, u16),
    sources: Option<Vec<AddressRange>>,
    /// The controller role's session, in the format of the encrypted credential record.
    session: Zeroizing<Vec<u8>>,
    session_until: i64,
    poll: Duration,
    /// Another project than the approved one, for the refusal test.
    project: Option<ProjectId>,
}

fn now() -> i64 {
    SystemClock.now().unwrap()
}
fn at<T, E: std::fmt::Debug>(step: &str, r: Result<T, E>) -> Result<T, String> {
    r.map_err(|e| format!("{step}: {e:?}"))
}
/// What exists while the trial runs. The fixture that owns the database outlives it.
struct Scenario {
    store: crate::PlanStore,
    co: SyntheticCoordinator,
    policy: Arc<Policy>,
    trial: Arc<Trial>,
    identity: Arc<aws::FargateIdentity>,
    server: Arc<HttpsWorkerServer>,
    coding: run::FargateExecution,
    verifier: run::FargateExecution,
    accounts: BTreeMap<String, aws::AccountEnrollment>,
    requests: Vec<AdmissionRequest>,
    leases: Mutex<Vec<LeaseRef>>,
    models: Mutex<Vec<tokio::task::JoinHandle<()>>>,
    /// The guard refuses a launch while the answer to another one is missing.
    launching: tokio::sync::Mutex<()>,
    poll: Duration,
    /// Seconds from a launch to its running task, for the record.
    starts: Mutex<Vec<i64>>,
}
struct Running {
    scenario: Arc<Scenario>,
    fixture: Fixture,
    stop: tokio::sync::oneshot::Sender<()>,
    serving: tokio::task::JoinHandle<()>,
}
/// Everything that needs no AWS yet: project, Owner consent, listener and the limits.
async fn prepare(place: Place, cloud: SharedHttpConnector) -> Running {
    let f = Fixture::new_trial().await;
    let authority = || synthetic::Authority {
        fargate: true,
        coding_agents: true,
        ..Default::default()
    };
    let policy = Arc::new(f.policy.fixture_reuse(authority()));
    let coordinator = async || {
        f.bootstrap
            .coding_coordinator(&f.project, policy.as_ref(), Limits::default())
            .await
            .unwrap()
    };
    let until = place.session_until - CLEANUP_SECONDS;
    let approval = trial::Approval {
        project: place.project.unwrap_or_else(|| f.project.clone()),
        cluster: place.workload.cluster.clone(),
        controller_role: place.workload.controller_role.clone(),
        boundary: place.boundary.clone(),
        coding: Program {
            image: place.workload.image.clone(),
            execution_role: place.workload.execution_role.clone(),
        },
        verifier: place.verifier.clone(),
        subnets: place.workload.subnets.clone(),
        security_groups: place.workload.security_groups.clone(),
        until,
    };
    let trial = Trial::new(approval, Arc::new(SystemClock), cloud).unwrap();

    let (host, port) = &place.controller;
    let mut coding = place.workload.clone();
    (coding.task_role, coding.task_definition) =
        aws::FargateWorkload::pattern(&coding.cluster).unwrap();
    coding.attempt_resources = Some(Box::new(run::AttemptResources {
        boundary: place.boundary.clone(),
        controller: format!("https://{host}:{port}/"),
    }));
    coding.coding_isolation = Some(aws::CodingIsolation::CredentialProxyV1);
    coding.command = vec!["rolvya-coding-worker".into(), "--provider-proxy".into()];
    coding.runtime_seconds = trial::TASK_SECONDS;
    let executables = vec![("/usr/bin/dash".to_owned(), place.shell.clone())];
    let verifier = |task: &TaskId| {
        let mut w = coding.clone();
        w.coding_isolation = None;
        w.execution_role = place.verifier.execution_role.clone();
        w.image = place.verifier.image.clone();
        w.image_digest = w.image.split_once('@').unwrap().1.into();
        w.runtime_seconds = VERIFIER_SECONDS;
        w.command = vec![
            "/opt/rolvya/verifier".into(),
            "--policy".into(),
            commitment(&f.contexts[task].verification)
                .unwrap()
                .as_str()
                .into(),
            "--executables".into(),
            commitment(&executables).unwrap().as_str().into(),
        ];
        w
    };
    let (a, b) = (
        TaskId::new("task-a").unwrap(),
        TaskId::new("task-b").unwrap(),
    );
    let accounts = f
        .owner
        .approve_infrastructure(
            &place.session,
            vec![
                (account(&a, "coding"), coding.clone()),
                (account(&b, "coding"), coding.clone()),
                (account(&a, "verifier"), verifier(&a)),
                (account(&b, "verifier"), verifier(&b)),
            ],
            now(),
            place.session_until,
        )
        .await;

    let identity = trial::identity(&f.bootstrap, policy.clone(), &trial).await;
    for account in &accounts {
        check(&identity, account).await.unwrap();
        identity.enroll_account(account).await.unwrap();
    }
    let mut worker_side = coordinator().await;
    worker_side.fixture_agent_enable(0);
    let mut net = CodingNetwork::named(
        &f.bootstrap,
        policy.clone(),
        Arc::new(SystemClock),
        worker_side,
        host.trim_matches(['[', ']']),
    )
    .await;
    net.enable_proxy(&f.bootstrap).await;
    let pin = net.pin();
    let service = trial::bootstrap(identity.clone(), &trial, pin).await;
    net.deliver_with(service.unwrap(), place.sources);
    let (stop, stopped) = tokio::sync::oneshot::channel();
    let server = net.server.clone();
    let listener = place.listener;
    let serving = tokio::spawn(async move {
        let stopped = async {
            let _ = stopped.await;
        };
        server.serve(listener, stopped).await.unwrap();
    });
    let configuration = VerifierConfiguration { executables };
    let scenario = Scenario {
        store: f.store.clone(),
        co: coordinator().await,
        coding: trial::execution(identity.clone(), &trial).await.unwrap(),
        verifier: trial::verification(
            identity.clone(),
            &trial,
            coordinator().await,
            configuration,
            pin,
        )
        .await
        .unwrap(),
        policy,
        trial,
        identity,
        server: net.server.clone(),
        accounts: accounts
            .into_iter()
            .map(|a| (a.account_ref.as_str().to_owned(), a))
            .collect(),
        requests: f.coding_requests().await,
        leases: Mutex::default(),
        models: Mutex::default(),
        launching: tokio::sync::Mutex::default(),
        poll: place.poll,
        starts: Mutex::default(),
    };
    Running {
        scenario: Arc::new(scenario),
        fixture: f,
        stop,
        serving,
    }
}
/// Reference of the approval for one task and purpose.
fn account(task: &TaskId, purpose: &str) -> EvidenceRef {
    synthetic::e(match (task.as_str(), purpose) {
        ("task-a", "coding") => "synthetic-account",
        (_, "coding") => "synthetic-account-b",
        ("task-a", _) => "verifier-account-a",
        _ => "verifier-account-b",
    })
}
/// Who the session belongs to, asked at AWS. An answer holds for one minute.
async fn check(
    identity: &aws::FargateIdentity,
    account: &aws::AccountEnrollment,
) -> Result<(), aws::AwsIdentityError> {
    let request = RequestId::new(format!("trial-check-{}", trial::fresh_id())).unwrap();
    identity.verify_account(account, &request).await.map(|_| ())
}
/// Made-up amounts for the made-up budget. The trial's own limits bound the real cost.
fn exposure(w: &aws::FargateWorkload, now: i64, verifier: bool) -> run::ExposureEnvelope {
    let mut e = super::fargate::envelope(now, verifier);
    e.runtime_seconds = w.runtime_seconds;
    e.valid_until = now + 1800;
    e
}
impl Scenario {
    /// Both tasks at the same time, each from admission to the decision.
    async fn perform(&self) -> Result<[bool; 2], String> {
        let (a, b) = tokio::join!(
            Box::pin(self.task(&self.requests[0])),
            Box::pin(self.task(&self.requests[1]))
        );
        Ok([a?, b?])
    }
    /// Whether the result of this task was accepted.
    async fn task(&self, request: &AdmissionRequest) -> Result<bool, String> {
        // A new lease lasts 90 seconds; only a worker with its credential extends it.
        let mut request = request.clone();
        request.permit.valid_until = now() + 3600;
        let admitted = self
            .store
            .admit(
                &request,
                self.policy.as_ref(),
                &SystemClock,
                Limits::default(),
            )
            .await;
        let l = at("admission", admitted)?.lease;
        self.leases.lock().unwrap().push(l.clone());
        let claimed = OutboxDispatcher::new(self.store.clone())
            .claim(
                &l,
                &common::owner(),
                self.policy.as_ref(),
                &SystemClock,
                Limits::default(),
            )
            .await;
        let ticket = at("coding claim", claimed)?;
        // The verifier's own role, secret and definition exist before its launch is due.
        let (coding, verifier) = tokio::join!(
            self.create(&self.coding, "coding", &l),
            self.create(&self.verifier, "verifier", &l)
        );
        let (coding, _) = (coding?, verifier?);
        let expected = self.launch_coding(&l, &coding, &ticket).await?;
        self.running(&self.coding, &l).await?;
        let delivery = aws::ProtectedDelivery {
            format: 1,
            execution: expected,
            secret: coding.secret.clone(),
            version_id: trial::fresh_id(),
            expires_at: coding.expires_at,
        };
        self.deliver(&l, delivery).await?;
        self.recorded(&self.coding, &l, "coding_artifacts").await?;
        self.stopped(&self.coding, &l).await?;
        self.verify(&l).await
    }
    async fn create(
        &self,
        adapter: &run::FargateExecution,
        purpose: &str,
        l: &LeaseRef,
    ) -> Result<run::BootstrapAllocation, String> {
        let account = &self.accounts[account(&l.task.task_id, purpose).as_str()];
        at("account", check(&self.identity, account).await)?;
        // A second call returns what the first one created, with a current end.
        let until = now() + LAUNCH_SECONDS;
        let made = adapter
            .create_attempt_resources(l, &account.account_ref, until)
            .await;
        at(&format!("{purpose} resources"), made)
    }
    async fn launch_coding(
        &self,
        l: &LeaseRef,
        made: &run::BootstrapAllocation,
        ticket: &crate::worker_control::DispatchTicket,
    ) -> Result<aws::ExpectedExecution, String> {
        let account = &self.accounts[account(&l.task.task_id, "coding").as_str()];
        let bounds = exposure(&account.workload, now(), false);
        let prepared = self
            .coding
            .prepare(l, &account.account_ref, made, &bounds)
            .await;
        at("coding launch request", prepared)?;
        let _one = self.launching.lock().await;
        let d = OutboxDispatcher::new(self.store.clone());
        let (policy, limits) = (self.policy.as_ref(), Limits::default);
        let state = d
            .dispatch(ticket, &self.coding, policy, &SystemClock, limits())
            .await;
        match at("coding launch", state)? {
            DispatchState::Active => at("coding receipt", self.coding.bind_receipt(l).await),
            other => Err(format!("coding launch: {other:?}")),
        }
    }
    /// The scripted model of this task, and the one-use secret of its worker.
    async fn deliver(&self, l: &LeaseRef, p: aws::ProtectedDelivery) -> Result<(), String> {
        let mut tx = self.store.pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
        let work = self.co.coding_work_in(&mut tx, l, now()).await;
        let work = at("coding work", work)?;
        tx.commit().await.unwrap();
        let (endpoint, model, _) = proxy_provider(&work, Adapter::OpenAiApi).await;
        self.models.lock().unwrap().push(model);
        fixture_route(&self.server, &work, endpoint);
        let request = PrepareBootstrap {
            lease: l.clone(),
            request_id: RequestId::new(format!("trial-deliver-{}", l.task.task_id.as_str()))
                .unwrap(),
            evidence: synthetic::e("trial-delivery"),
        };
        let delivered = self.server.prepare_fargate_bootstrap(&request, &p).await;
        at("coding secret", delivered).map(|_| ())
    }
    async fn verify(&self, l: &LeaseRef) -> Result<bool, String> {
        let made = self.create(&self.verifier, "verifier", l).await?;
        let account = &self.accounts[account(&l.task.task_id, "verifier").as_str()];
        let bounds = exposure(&account.workload, now(), true);
        let prepared = self
            .verifier
            .prepare(l, &account.account_ref, &made, &bounds)
            .await;
        at("verifier launch request", prepared)?;
        {
            let _one = self.launching.lock().await;
            let launched = self.verifier.launch_verifier(l, &SystemClock).await;
            if at("verifier launch", launched)?.unknown_exposure {
                return Err("verifier launch: unknown".into());
            }
        }
        self.running(&self.verifier, l).await?;
        let authorized = Box::pin(self.verifier.authorize_verifier(l)).await;
        at("verifier secret", authorized)?;
        let signed = self.signed(l).await;
        let mut decided = self.decide(l).await;
        // The controller refuses to accept across a clock second; only that is repeated.
        for _ in 0..4 {
            if signed.is_err()
                || !matches!(decided, Err(OrchestrationError::VerificationUnavailable))
            {
                break;
            }
            decided = self.decide(l).await;
        }
        match (signed, decided) {
            (Ok(()), Ok(CodingState::Accepted(_))) => Ok(true),
            (Err(e), Err(_)) => {
                // The controller stores no failing report. That the verifier had fetched its
                // work shows at least that it did not stop for another reason before.
                let asked: i64 = sqlx::query_scalar(
                    "SELECT count(*) FROM coding_verifier_requests r
                     JOIN coding_verifier_executions e USING(execution_id) WHERE e.attempt_id=?",
                )
                .bind(l.attempt_id.as_str())
                .fetch_one(&self.store.pool)
                .await
                .unwrap();
                if asked < 3 {
                    return Err(format!("the verifier never had its work: {e}"));
                }
                Ok(false)
            }
            (s, d) => Err(format!("decision: {s:?} {:?}", d.map(|_| "decided"))),
        }
    }
    /// Looks at the task. A busy database or a short failure at AWS says nothing about it, so
    /// only then it looks again.
    async fn inspected(
        &self,
        adapter: &run::FargateExecution,
        l: &LeaseRef,
    ) -> Result<run::ExecutionStatus, String> {
        use aws::AwsIdentityError as E;
        for _ in 0..4 {
            match adapter.reconcile(l).await {
                Err(E::Busy | E::Transient | E::Throttled) => tokio::time::sleep(self.poll).await,
                other => return at("inspection", other),
            }
        }
        at("inspection", adapter.reconcile(l).await)
    }
    async fn running(&self, adapter: &run::FargateExecution, l: &LeaseRef) -> Result<(), String> {
        let start = now();
        // AWS shows a new task with a delay, and the controller keeps a task that it once
        // could not find as unclear for good. So it does not look at once.
        tokio::time::sleep(Duration::from_secs(3)).await;
        while now() < start + LAUNCH_SECONDS {
            match self.inspected(adapter, l).await?.lifecycle {
                aws::EcsLifecycle::Running => {
                    self.starts.lock().unwrap().push(now() - start);
                    return Ok(());
                }
                aws::EcsLifecycle::Stopped => return Err("stopped before its start".into()),
                _ => tokio::time::sleep(self.poll).await,
            }
        }
        Err("not running in time".into())
    }
    async fn decide(&self, l: &LeaseRef) -> Result<CodingState, OrchestrationError> {
        let policy = self.policy.as_ref();
        self.co.accept_coding_result(l, policy, &SystemClock).await
    }
    /// Waits for the signed report. Every request of a verifier, and the decision, need an
    /// inspection younger than 15 seconds that saw its task running. So this asks for the
    /// report often and looks at the task only between two refreshed inspections.
    async fn signed(&self, l: &LeaseRef) -> Result<(), String> {
        loop {
            for _ in 0..25 {
                if self.stored(l, "coding_verifier_reports").await {
                    return Ok(());
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
            if Box::pin(self.verifier.authorize_verifier(l)).await.is_err() {
                return self
                    .recorded(&self.verifier, l, "coding_verifier_reports")
                    .await;
            }
        }
    }
    async fn stored(&self, l: &LeaseRef, table: &str) -> bool {
        let exists = format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE attempt_id=?)");
        sqlx::query_scalar(sqlx::AssertSqlSafe(exists))
            .bind(l.attempt_id.as_str())
            .fetch_one(&self.store.pool)
            .await
            .unwrap()
    }
    /// Waits until the controller has stored what this task submits.
    async fn recorded(
        &self,
        adapter: &run::FargateExecution,
        l: &LeaseRef,
        table: &str,
    ) -> Result<(), String> {
        loop {
            // Inspected first: what a stopped task had submitted is visible afterwards.
            let status = self.inspected(adapter, l).await?;
            if self.stored(l, table).await {
                return Ok(());
            }
            if status.lifecycle == aws::EcsLifecycle::Stopped {
                return Err(format!("stopped without an entry in {table}"));
            }
            at("trial", self.trial.halted().map_or(Ok(()), Err))?;
            tokio::time::sleep(self.poll).await;
        }
    }
    async fn stopped(&self, adapter: &run::FargateExecution, l: &LeaseRef) -> Result<(), String> {
        for _ in 0..120 {
            let status = self.inspected(adapter, l).await?;
            if status.lifecycle == aws::EcsLifecycle::Stopped {
                return Ok(());
            }
            tokio::time::sleep(self.poll).await;
        }
        Err("still running".into())
    }
    /// Stops what still runs and removes everything, whatever happened before. Each part is
    /// attempted, and every failure is reported.
    async fn clean(&self) -> Vec<String> {
        let mut failures = Vec::new();
        let leases = self.leases.lock().unwrap().clone();
        for l in leases {
            // Ends the attempt, so that its task may be stopped and its resources removed.
            let request = FenceRequest {
                lease: l.clone(),
                request_id: RequestId::new(format!("trial-end-{}", l.task.task_id.as_str()))
                    .unwrap(),
                actor: common::owner(),
                evidence: synthetic::e("trial-ended"),
            };
            let _ = self
                .store
                .fence_attempt(&request, self.policy.as_ref(), &SystemClock)
                .await;
            for (purpose, adapter) in [("verifier", &self.verifier), ("coding", &self.coding)] {
                for attempt in 1..=3 {
                    match Box::pin(self.remove(adapter, &l)).await {
                        Ok(()) => break,
                        Err(e) if attempt == 3 => {
                            failures.push(format!("{} {purpose}: {e}", l.task.task_id.as_str()));
                        }
                        Err(_) => tokio::time::sleep(self.poll).await,
                    }
                }
            }
        }
        failures
    }
    async fn remove(&self, adapter: &run::FargateExecution, l: &LeaseRef) -> Result<(), String> {
        // No launch request, or one that was never sent, has no task.
        if let Ok(status) = adapter.status(l).await
            && status.kind != "prepared"
        {
            let status = self.inspected(adapter, l).await?;
            if status.lifecycle != aws::EcsLifecycle::Stopped {
                let stop = adapter.stop(l, run::StopReason::Terminal).await;
                at("stop", stop)?;
                self.stopped(adapter, l).await?;
            }
            at("cleanup", adapter.request_cleanup(l).await)?;
        }
        match adapter.remove_attempt_resources(l).await {
            // Nothing was planned, so nothing was created.
            Err(aws::AwsIdentityError::UnknownExecution) if adapter.status(l).await.is_err() => {
                Ok(())
            }
            other => at("removal", other),
        }
    }
}
/// The outcome of the two tasks, and what could not be cleaned up.
type Outcome = (Result<[bool; 2], String>, Vec<String>);
impl Running {
    async fn finish(self) -> (Outcome, Arc<Trial>, Fixture) {
        // In a task of its own, so that even a panic cannot skip the cleanup.
        let s = self.scenario.clone();
        let outcome = tokio::spawn(async move { s.perform().await }).await;
        let outcome = outcome.unwrap_or_else(|e| Err(format!("scenario: {e}")));
        let failures = self.scenario.clean().await;
        let _ = self.stop.send(());
        self.serving.await.unwrap();
        for model in self.scenario.models.lock().unwrap().drain(..) {
            model.abort();
        }
        let trial = self.scenario.trial.clone();
        ((outcome, failures), trial, self.fixture)
    }
}

/// A place at the simulated AWS, whose containers run in this process.
async fn simulated() -> (Place, Arc<Cloud>, Containers) {
    let workload = aws::fixture_workload();
    let role = |name: &str| aws::RoleArn::parse(&format!("arn:aws:iam::123456789012:role/{name}"));
    let (cloud, started) = Cloud::new(
        workload.controller_role.clone(),
        &workload.controller_role_id,
    );
    // As at AWS: an IPv6 address instead of a name, and only one range may connect.
    let listener = tokio::net::TcpListener::bind("[::1]:0").await.unwrap();
    let session_until = now() + trial::TRIAL_SECONDS;
    let session = json!({"format":1,"account_id":"123456789012",
        "access_key_id":"simulated-access-key","secret_access_key":"simulated-secret-key",
        "session_token":"simulated-session","expires_at":session_until});
    let place = Place {
        boundary: aws::PolicyArn::parse("arn:aws:iam::123456789012:policy/attempt-limit").unwrap(),
        verifier: Program {
            image: format!("example.invalid/verifier@sha256:{}", "b".repeat(64)),
            execution_role: role("worker/verifier-execution").unwrap(),
        },
        shell: commitment_bytes(&std::fs::read("/usr/bin/dash").unwrap()),
        controller: ("[::1]".into(), listener.local_addr().unwrap().port()),
        listener,
        sources: Some(vec![serde_json::from_value(json!("::1/128")).unwrap()]),
        session: Zeroizing::new(serde_json::to_vec(&session).unwrap()),
        session_until,
        poll: Duration::from_millis(100),
        project: None,
        workload,
    };
    (place, cloud, started)
}
type Containers = tokio::sync::mpsc::UnboundedReceiver<trial::cloud::Started>;
/// Runs every started container until the trial is over.
fn containers(
    cloud: &Arc<Cloud>,
    mut started: Containers,
    before: impl Fn(&Cloud) + Send + 'static,
) -> tokio::task::JoinHandle<()> {
    let cloud = cloud.clone();
    tokio::spawn(async move {
        let mut tasks = tokio::task::JoinSet::new();
        while let Some(s) = started.recv().await {
            before(&cloud);
            let cloud = cloud.clone();
            tasks.spawn(async move { println!("container ended: {}", cloud.run(&s).await) });
        }
    })
}
/// Nothing is left, whatever the trial did.
fn clean(cloud: &Cloud, failures: &[String]) {
    assert!(failures.is_empty(), "{failures:?}");
    assert_eq!(cloud.resources(), (0, 0, 0));
    assert_eq!(cloud.tasks().1, 0);
    assert_eq!(cloud.values(), 0);
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_trial_accepts_the_verified_result_refuses_the_wrong_one_and_leaves_nothing() {
    let (place, cloud, started) = simulated().await;
    let containers = containers(&cloud, started, |_| {});
    let running = prepare(place, cloud.connector()).await;
    assert_eq!((cloud.tasks(), cloud.resources()), ((0, 0), (0, 0, 0)));
    let ((outcome, failures), trial, f) = running.finish().await;
    assert_eq!(outcome, Ok([true, false]));
    clean(&cloud, &failures);
    assert_eq!((cloud.tasks().0, trial.launched()), (4, 4));
    assert_eq!((trial.halted(), trial.refused()), (None, vec![]));
    // What the live run can say about its tasks. The second verifier left no good report.
    let exits = trial.exits();
    let coding = exits.iter().filter(|(name, _)| *name == "coding");
    assert_eq!(
        coding.map(|(_, c)| *c).collect::<Vec<_>>(),
        [Some(0); 2],
        "{exits:?}"
    );
    assert_eq!(f.count("coding_artifacts").await, 2);
    assert_eq!(f.count("coding_verifier_executions").await, 2);
    assert_eq!(f.count("coding_verifier_reports").await, 1);
    assert_eq!(f.count("task_acceptances").await, 1);
    containers.abort();
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_lost_launch_answer_ends_the_trial_and_its_task_is_still_found_and_stopped() {
    let (place, cloud, started) = simulated().await;
    cloud.lose_launch.store(true, Ordering::SeqCst);
    let containers = containers(&cloud, started, |_| {});
    let running = prepare(place, cloud.connector()).await;
    let ((outcome, failures), trial, f) = running.finish().await;
    assert!(outcome.is_err());
    clean(&cloud, &failures);
    assert_eq!(
        trial.halted(),
        Some(aws::AwsIdentityError::UnknownExecution)
    );
    // The other task was not launched any more.
    assert_eq!((cloud.tasks().0, trial.launched()), (1, 1));
    assert_eq!(f.count("worker_credentials").await, 0);
    containers.abort();
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_role_that_changed_after_the_launch_never_gets_a_secret() {
    let (place, cloud, started) = simulated().await;
    // Otherwise the other launch may just wait for its role when the trial ends. The product
    // then keeps it as unclear, and only the operator tool removes its resources.
    cloud.roles_ready.store(true, Ordering::SeqCst);
    let widen = |c: &Cloud| c.widen_roles.store(true, Ordering::SeqCst);
    let containers = containers(&cloud, started, widen);
    let running = prepare(place, cloud.connector()).await;
    let ((outcome, failures), trial, f) = running.finish().await;
    assert!(outcome.is_err());
    clean(&cloud, &failures);
    assert_eq!(trial.halted(), Some(aws::AwsIdentityError::RoleMismatch));
    assert_eq!(f.count("worker_credentials").await, 0);
    containers.abort();
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn another_project_than_the_approved_one_launches_nothing() {
    let (mut place, cloud, started) = simulated().await;
    place.project = Some(ProjectId::new("another-project").unwrap());
    let containers = containers(&cloud, started, |_| {});
    let running = prepare(place, cloud.connector()).await;
    let ((outcome, failures), trial, _) = running.finish().await;
    assert!(outcome.unwrap_err().contains("ScopeMismatch"));
    clean(&cloud, &failures);
    assert_eq!((cloud.tasks().0, trial.launched()), (0, 0));
    containers.abort();
}

const MAX_INPUT: u64 = 16 * 1024;
/// What `deploy/aws-qualification/qualify.py trial` sends over standard input. Nothing of
/// it is stored in a file.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Input<'a> {
    settings: Settings,
    #[serde(borrow)]
    session: Session<'a>,
}
impl<'a> Input<'a> {
    fn read(text: &'a str) -> Result<Self, String> {
        // The cause could quote the session.
        serde_json::from_str(text).map_err(|_| "the input has another shape".into())
    }
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    cluster: String,
    vpc: String,
    subnet: String,
    security_group: String,
    controller_role: String,
    controller_role_id: String,
    boundary: String,
    worker: Image,
    verifier: Image,
    /// SHA-256 of `/usr/bin/dash` in the verifier image.
    shell_sha256: String,
    /// The single address that the test network can reach, and the port opened for it.
    address: std::net::IpAddr,
    port: u16,
    /// The only network that may connect to that port.
    workers: AddressRange,
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Image {
    image: String,
    execution_role: String,
}
/// The answer of `aws sts assume-role`.
#[derive(serde::Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Session<'a> {
    #[serde(borrow)]
    credentials: SessionKeys<'a>,
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "PascalCase")]
struct SessionKeys<'a> {
    access_key_id: &'a str,
    secret_access_key: &'a str,
    session_token: &'a str,
    expiration: &'a str,
}
/// The record for the encrypted database, and the end of the session.
fn session(s: &Session<'_>, account: &str, now: i64) -> Result<(Zeroizing<Vec<u8>>, i64), String> {
    use aws_smithy_types::date_time::{DateTime, Format};
    let keys = &s.credentials;
    let until = DateTime::from_str(keys.expiration, Format::DateTimeWithOffset)
        .map_err(|_| "the session has no end")?
        .secs();
    if until <= now + CLEANUP_SECONDS || until > now + trial::TRIAL_SECONDS {
        return Err("the session must end within the next hour, but not at once".into());
    }
    let record = json!({"format":1,"account_id":account,"access_key_id":keys.access_key_id,
        "secret_access_key":keys.secret_access_key,"session_token":keys.session_token,
        "expires_at":until});
    Ok((
        Zeroizing::new(serde_json::to_vec(&record).map_err(|_| "unusable session")?),
        until,
    ))
}
impl Settings {
    fn workload(&self) -> Result<aws::FargateWorkload, aws::AwsIdentityError> {
        let mut w = aws::fixture_workload();
        w.cluster = aws::ClusterArn::parse(&self.cluster)?;
        w.controller_role = aws::RoleArn::parse(&self.controller_role)?;
        w.controller_role_id = self.controller_role_id.clone();
        w.execution_role = aws::RoleArn::parse(&self.worker.execution_role)?;
        w.image = self.worker.image.clone();
        w.image_digest = match w.image.split_once('@') {
            Some((_, digest)) => digest.into(),
            None => return Err(aws::AwsIdentityError::ImageMismatch),
        };
        w.vpc = self.vpc.clone();
        w.subnets = vec![self.subnet.clone()];
        w.security_groups = vec![self.security_group.clone()];
        Ok(w)
    }
    async fn place(self, given: &Session<'_>) -> Result<Place, String> {
        let workload = at("settings", self.workload())?;
        let (session, session_until) = session(given, workload.cluster.account().as_str(), now())?;
        let host = match self.address {
            std::net::IpAddr::V4(a) => a.to_string(),
            std::net::IpAddr::V6(a) => format!("[{a}]"),
        };
        Ok(Place {
            boundary: at("boundary", aws::PolicyArn::parse(&self.boundary))?,
            verifier: Program {
                image: self.verifier.image,
                execution_role: at(
                    "verifier role",
                    aws::RoleArn::parse(&self.verifier.execution_role),
                )?,
            },
            shell: at("shell", Digest::new(self.shell_sha256))?,
            listener: at(
                "listener",
                tokio::net::TcpListener::bind((self.address, self.port)).await,
            )?,
            controller: (host, self.port),
            sources: Some(vec![self.workers]),
            session,
            session_until,
            poll: Duration::from_secs(3),
            project: None,
            workload,
        })
    }
}
/// The operator tool's own tests compare what it sends with the same file.
#[tokio::test]
async fn the_input_of_the_operator_tool_is_understood_and_never_quoted() {
    const INPUT: &str = include_str!("../../../../../../../deploy/aws-qualification/trial.json");
    let start = synthetic::T; // 2027-01-15T08:00:00Z
    let input = Input::read(INPUT).unwrap();
    let (record, until) = session(&input.session, "123456789012", start).unwrap();
    assert_eq!(until, start + 3300);
    let record: serde_json::Value = serde_json::from_slice(&record).unwrap();
    assert_eq!(record["session_token"], "example-session");
    for end in [
        "2027-01-15T09:00:01+00:00",
        "2027-01-15T08:15:00+00:00",
        "later",
    ] {
        let text = INPUT.replace("2027-01-15T08:55:00+00:00", end);
        let refused = session(&Input::read(&text).unwrap().session, "123456789012", start);
        assert!(!refused.unwrap_err().contains("example"));
    }
    let refused = Input::read("\"example-session\"").err().unwrap();
    assert!(!refused.contains("example"));

    let w = input.settings.workload().unwrap();
    assert_eq!(
        w.image,
        format!(
            "{}@sha256:{}",
            "123456789012.dkr.ecr.eu-central-1.amazonaws.com/rolvya-qualification-probe",
            "a".repeat(64)
        )
    );
    // The same limits as for every trial, for exactly these programs and roles.
    let approval = trial::Approval {
        project: ProjectId::new("trial").unwrap(),
        cluster: w.cluster.clone(),
        controller_role: w.controller_role.clone(),
        boundary: aws::PolicyArn::parse(&input.settings.boundary).unwrap(),
        coding: Program {
            image: w.image,
            execution_role: w.execution_role,
        },
        verifier: Program {
            image: input.settings.verifier.image.clone(),
            execution_role: aws::RoleArn::parse(&input.settings.verifier.execution_role).unwrap(),
        },
        subnets: w.subnets,
        security_groups: w.security_groups,
        until: now() + 60,
    };
    Trial::new(
        approval,
        Arc::new(SystemClock),
        Cloud::new(w.controller_role, "unused").0.connector(),
    )
    .unwrap();
    assert!(
        input
            .settings
            .workers
            .contains("2001:db8:5:1a00::7".parse().unwrap())
    );
    Digest::new(input.settings.shell_sha256).unwrap();
}
/// The paid run at AWS. It needs its own approval of the Owner. `qualify.py trial` in
/// `deploy/aws-qualification` starts it, creates its environment and removes everything.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "starts paid tasks at AWS"]
async fn live_trial_at_aws() {
    let mut text = Zeroizing::new(String::with_capacity(MAX_INPUT as usize));
    let mut limited = std::io::Read::take(std::io::stdin(), MAX_INPUT);
    std::io::Read::read_to_string(&mut limited, &mut text).unwrap();
    let input = Input::read(&text).unwrap();
    let place = input.settings.place(&input.session).await.unwrap();
    drop(text);
    let running = prepare(place, trial::Live::connector().unwrap()).await;
    let scenario = running.scenario.clone();
    let ((outcome, failures), trial, _) = running.finish().await;
    // Names and numbers only. Memory is the peak of this whole process.
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let memory = status
        .lines()
        .find(|l| l.starts_with("VmHWM"))
        .unwrap_or("");
    println!(
        "{}",
        json!({"passed":outcome == Ok([true, false]) && failures.is_empty(),
            "launches":trial.launched(),"seconds_to_start":*scenario.starts.lock().unwrap(),
            "halted":trial.halted().map(|e| format!("{e:?}")),"memory":memory,
            "outcome":format!("{outcome:?}"),"exits":trial.exits()})
    );
    assert!(failures.is_empty(), "REMOVE BY HAND: {failures:?}");
    assert_eq!(outcome, Ok([true, false]));
}
