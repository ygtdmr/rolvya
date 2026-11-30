//! RC-04 offline-validation worker infrastructure: the real `FargateExecution`
//! journal, protected bootstrap and worker HTTPS listener, driven over the
//! network-free AWS simulator. Compiled only with `offline-validation`.
//!
//! [`OfflineFleet`] plays two separate parties. The controller part binds a
//! durable receipt and prepares the bootstrap. The simulated task part has only
//! its role's secret and a TLS endpoint, and reaches the controller exactly as a
//! remote worker does.
use super::{
    PrepareBootstrap,
    aws_fargate::{
        DeliveredPossession, EcsLifecycle, ExpectedExecution, FargateIdentity, ProtectedDelivery,
        TaskArn,
        execution::{FargateExecution, verifier::VerifierCredential},
        offline::{self as aws, OfflineAws, Purpose},
    },
    https::{
        HttpsWorkerServer,
        client::{ClientError, ControllerEndpoint, WorkerHttpClient},
        coding_worker::CodingWorker,
        tls::ServerIdentity,
        verifier::RemoteExecution,
    },
};
use crate::{
    PlanStore, RequestId,
    admission::{Clock, LeaseRef, SchedulerPolicy, SystemClock},
    controller_keys::{
        ControllerBootstrap,
        provider_accounts::{CapacityRelease, ProviderRegistry},
    },
    finance::EvidenceRef,
    offline::{
        OfflineGit, OfflineWorkerPolicy,
        billing::{self, Invoice, OfflineBilling},
        expected_value, lease,
    },
    orchestration::coding::FileChange,
    worker_control::{
        DispatchState, LaunchAdapter, LaunchAuthorization, LaunchCommand, LaunchResult,
        OutboxDispatcher, ProviderObservation,
    },
    worker_simulation::{FakeBehavior, FakeWorker, SimulatedInput, WorkerError},
};
use rolvya_domain::{
    ids::{CapabilityRef, ProjectId},
    worker::{DeclaredCapabilities, Digest, ExecutionOutcome, WorkerBody, WorkerMessage},
};
use rolvya_plan_validator::Limits;
use rustls::pki_types::CertificateDer;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use sqlx::Row;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, RwLock},
    time::Duration,
};
use tokio::{net::TcpListener, sync::watch, task::JoinSet};
use zeroize::Zeroizing;

const TICK: Duration = Duration::from_millis(500);
/// Interval of provider inspections while a verifier runs.
const REINSPECT: Duration = Duration::from_secs(5);
/// Inside the verifier's 90 s launch and delivery window.
const VERIFIER_LIMIT: Duration = Duration::from_secs(60);
/// Fail closed: a verification or publication that keeps failing is not retried
/// by this process again.
const TRIES: u8 = 3;

fn closed<E>(_: E) -> WorkerError {
    WorkerError::Unauthorized
}

/// Launch adapter over the real execution journal.
pub struct OfflineFargate {
    identity: Arc<FargateIdentity>,
    execution: FargateExecution,
    world: Arc<OfflineAws>,
    ready: RwLock<BTreeMap<(ProjectId, String), i64>>,
}
impl OfflineFargate {
    /// Validity end of the enrolled, currently Owner-consented account. Advisory
    /// for admission only: the journal re-reads every authority from SQLite.
    pub(crate) fn ready(&self, project: &ProjectId, account: &EvidenceRef) -> Option<i64> {
        let ready = self.ready.read().ok()?;
        ready
            .get(&(project.clone(), account.as_str().to_owned()))
            .copied()
    }
    async fn refresh(&self) {
        // Fail closed: an unreadable state makes every account unusable.
        let usable = self.identity.offline_accounts().await.unwrap_or_default();
        if let Ok(mut ready) = self.ready.write() {
            *ready = usable;
        }
    }
}
impl LaunchAdapter for OfflineFargate {
    async fn inspect(&self, cmd: &LaunchCommand) -> Result<ProviderObservation, WorkerError> {
        self.execution.inspect(cmd).await
    }
    async fn launch(
        &self,
        auth: &LaunchAuthorization,
        clock: &impl Clock,
    ) -> Result<LaunchResult, WorkerError> {
        let cmd = auth.command();
        let lease = cmd.lease();
        // The account that admission reserved. The journal checks it again, and
        // refuses a verifier account for a worker.
        let account = cmd.account().clone();
        let purpose = Purpose::of(&account, &lease.task.task_id).map_err(closed)?;
        let now = clock.now().map_err(closed)?;
        self.world.register(&lease.task, purpose).map_err(closed)?;
        self.identity
            .offline_check(&lease.task.plan.project_id, &account)
            .await
            .map_err(closed)?;
        self.execution
            .prepare(
                &lease,
                &account,
                &aws::allocation(&lease.task, purpose, now).map_err(closed)?,
                &aws::exposure(cmd.reserved(), false, now).map_err(closed)?,
            )
            .await
            .map_err(closed)?;
        self.execution.launch(auth, clock).await
    }
}

fn attempt(tries: &mut BTreeMap<(ProjectId, String), u8>, key: &(ProjectId, String)) -> bool {
    let n = tries.entry(key.clone()).or_default();
    *n = n.saturating_add(1);
    *n <= TRIES
}

/// What the verifier process receives on standard input, and all it receives:
/// its role's payload, where to connect, and the launched container command.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct VerifierInput<'a> {
    url: &'a str,
    root: &'a str,
    delivery: ProtectedDelivery,
    /// Base64, so that parsing never copies the payload into a plain buffer.
    payload: &'a str,
}
/// A separate process of this executable: cleared environment, private empty
/// working directory, no configuration, database or key path. It runs as the
/// same operating-system user on the same host, so it is not sandbox evidence.
struct VerifierProcess {
    child: tokio::process::Child,
    directory: std::path::PathBuf,
}
impl VerifierProcess {
    async fn start(
        url: &str,
        root: &CertificateDer<'static>,
        delivery: &ProtectedDelivery,
        payload: &Zeroizing<String>,
    ) -> Result<Self, WorkerError> {
        use base64::Engine as _;
        use std::os::unix::fs::DirBuilderExt as _;
        use tokio::io::AsyncWriteExt as _;
        let base64 = base64::engine::general_purpose::STANDARD;
        let encoded = Zeroizing::new(base64.encode(payload.as_bytes()));
        let input = Zeroizing::new(
            serde_json::to_vec(&VerifierInput {
                url,
                root: &base64.encode(root),
                delivery: delivery.clone(),
                payload: &encoded,
            })
            .map_err(closed)?,
        );
        let mut random = [0u8; 16];
        getrandom::fill(&mut random).map_err(closed)?;
        let directory =
            std::env::temp_dir().join(format!("rolvya-offline-verifier-{}", super::hex(&random)));
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&directory)
            .map_err(closed)?;
        let mut command = tokio::process::Command::new(std::env::current_exe().map_err(closed)?);
        command.env_clear();
        #[cfg(not(test))]
        command.arg("offline-verify");
        #[cfg(test)]
        command
            .args(["--exact", process_tests::DRIVER, "--nocapture"])
            .env(process_tests::MARKER, "1");
        // Owns the directory from here on, whatever fails next.
        let mut process = Self {
            child: command
                .current_dir(&directory)
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .kill_on_drop(true)
                .spawn()
                .map_err(|e| {
                    let _ = std::fs::remove_dir(&directory);
                    closed(e)
                })?,
            directory,
        };
        let mut stdin = process
            .child
            .stdin
            .take()
            .ok_or(WorkerError::Unauthorized)?;
        stdin.write_all(&input).await.map_err(closed)?;
        drop(stdin);
        Ok(process)
    }
    /// Whether the process ended successfully within `wait`; a failed process is
    /// an error. Exit status grants nothing: acceptance reads the sealed report.
    async fn finished(&mut self, wait: Duration) -> Result<bool, WorkerError> {
        match tokio::time::timeout(wait, self.child.wait()).await {
            Err(_) => Ok(false),
            Ok(Ok(status)) if status.success() => Ok(true),
            Ok(_) => Err(WorkerError::Unauthorized),
        }
    }
}
impl Drop for VerifierProcess {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}
/// Entry point of the separate verifier process: fetch and re-derive everything
/// over TLS, run the pinned commands, and submit one signed report.
pub async fn run_verifier_process(input: &[u8]) -> Result<(), WorkerError> {
    use base64::Engine as _;
    let base64 = base64::engine::general_purpose::STANDARD;
    let input: VerifierInput<'_> = serde_json::from_slice(input).map_err(closed)?;
    let now = || SystemClock.now().map_err(closed);
    let root = base64.decode(input.root).map_err(closed)?;
    let payload = Zeroizing::new(base64.decode(input.payload).map_err(closed)?);
    // The launched command pins policy and executables, whatever TLS replies.
    let [_, policy_flag, policy, image_flag, image] =
        input.delivery.execution.workload.command.as_slice()
    else {
        return Err(WorkerError::Unauthorized);
    };
    if policy_flag != "--policy" || image_flag != "--executables" {
        return Err(WorkerError::Unauthorized);
    }
    let client = VerifierCredential::offline_parse(&input.delivery, &payload, now()?)
        .map_err(closed)?
        .offline_client(
            ControllerEndpoint::parse(input.url).map_err(closed)?,
            CertificateDer::from(root),
        )
        .map_err(closed)?;
    let inputs = client.inputs(now()?).await.map_err(closed)?;
    let host = RemoteExecution::offline(
        std::env::current_dir().map_err(closed)?.join("tree"),
        &inputs,
        Digest::new(policy.as_str()).map_err(closed)?,
        Digest::new(image.as_str()).map_err(closed)?,
        now()?,
    )
    .map_err(closed)?;
    let report = client.execute(&inputs, host).await.map_err(closed)?;
    client.submit(report).await.map_err(closed)?;
    Ok(())
}

/// One simulated task, as ECS would have started it.
struct SimulatedTask {
    arn: TaskArn,
    attempt: String,
    material: DeliveredPossession,
    coding: bool,
    behavior: FakeBehavior,
}

pub struct OfflineFleet {
    fargate: Arc<OfflineFargate>,
    server: Arc<HttpsWorkerServer>,
    store: PlanStore,
    git: Arc<OfflineGit>,
    registry: Arc<ProviderRegistry>,
    billing: Arc<OfflineBilling>,
    root: CertificateDer<'static>,
    host: String,
}
impl OfflineFleet {
    /// `registry` backs the multi-project policy of the worker boundary; `root` is the host's offline certificate, the simulated task's only trust.
    pub(in crate::controller_keys) async fn open(
        bootstrap: &ControllerBootstrap,
        registry: Arc<ProviderRegistry>,
        billing: Arc<OfflineBilling>,
        git: Arc<OfflineGit>,
        tls: ServerIdentity,
        root: CertificateDer<'static>,
        host: String,
    ) -> Result<Self, WorkerError> {
        let world = Arc::new(OfflineAws::default());
        let policy: Arc<dyn SchedulerPolicy> = Arc::new(OfflineWorkerPolicy::new(registry.clone()));
        let identity = FargateIdentity::open_offline(bootstrap, policy.clone(), &world)
            .await
            .map_err(closed)?;
        let execution = FargateExecution::open_offline(bootstrap, identity.clone(), world.clone())
            .await
            .map_err(closed)?;
        let server = HttpsWorkerServer::open_offline(
            bootstrap,
            policy,
            tls,
            aws::bootstrap(identity.clone(), world.clone()),
            git.clone(),
        )
        .await
        .map_err(closed)?;
        Ok(Self {
            fargate: Arc::new(OfflineFargate {
                identity,
                execution,
                world,
                ready: RwLock::default(),
            }),
            server,
            store: bootstrap.store.clone(),
            git,
            registry,
            billing,
            root,
            host,
        })
    }
    pub(in crate::controller_keys) fn adapter(&self) -> Arc<OfflineFargate> {
        self.fargate.clone()
    }
    /// Serves the worker listener on an ephemeral loopback port and advances
    /// launched attempts until `stop`.
    pub(in crate::controller_keys) async fn run(self, mut stop: watch::Receiver<bool>) {
        let Ok(listener) = TcpListener::bind(("127.0.0.1", 0)).await else {
            eprintln!("offline worker listener unavailable");
            return;
        };
        let Ok(address) = listener.local_addr() else {
            eprintln!("offline worker listener unavailable");
            return;
        };
        println!(
            "{{\"event\":\"offline_worker_https_listener_bound\",\"billable_execution_allowed\":false}}"
        );
        let url = format!("https://{}:{}/", self.host, address.port());
        let (close, closing) = tokio::sync::oneshot::channel::<()>();
        let server = tokio::spawn(self.server.clone().serve(listener, async move {
            let _ = closing.await;
        }));
        let fleet = Arc::new(self);
        let mut tasks = JoinSet::new();
        let mut tries: BTreeMap<(ProjectId, String), u8> = BTreeMap::new();
        let mut running = BTreeSet::new();
        while !*stop.borrow() {
            fleet.fargate.refresh().await;
            // Unpinned coding leaves are not admitted; retried every tick.
            if !matches!(fleet.git.pin_pending().await, Ok(0)) {
                eprintln!("offline coding source unavailable");
            }
            let launched = fleet.launched().await.unwrap_or_else(|_| {
                eprintln!("offline launched attempts unavailable");
                Vec::new()
            });
            for (lease, coding) in launched {
                match fleet.start(&lease, coding).await {
                    Ok(task) => {
                        let (url, root, world) =
                            (url.clone(), fleet.root.clone(), fleet.fargate.world.clone());
                        tasks.spawn(async move {
                            let arn = task.arn.clone();
                            if run_task(&url, root, task).await.is_err() {
                                eprintln!("offline simulated task stopped without a result");
                            }
                            world.exited(&arn);
                            None
                        });
                    }
                    // Retried while no enrollment exists; otherwise the lease
                    // expires and the attempt is fenced, never relaunched.
                    Err(e) => eprintln!("offline worker bootstrap unavailable: {e:?}"),
                }
            }
            for l in fleet.received().await.unwrap_or_default() {
                let project = &l.task.plan.project_id;
                let key = (project.clone(), l.attempt_id.as_str().to_owned());
                // Without the Owner's consent to the verifier's account the
                // result stays untrusted.
                let ready = aws::verifier_account_ref(&l.task.task_id)
                    .is_ok_and(|a| fleet.fargate.ready(project, &a).is_some());
                if !ready || running.contains(&key) || !attempt(&mut tries, &key) {
                    continue;
                }
                running.insert(key.clone());
                let (fleet, url) = (fleet.clone(), url.clone());
                tasks.spawn(async move {
                    if let Err(e) = fleet.verify(&l, &url).await {
                        eprintln!("offline independent verification unavailable: {e:?}");
                    }
                    Some(key)
                });
            }
            for l in fleet.git.unpublished().await.unwrap_or_default() {
                let key = (
                    l.task.plan.project_id.clone(),
                    format!("publish-{}", l.attempt_id.as_str()),
                );
                if attempt(&mut tries, &key)
                    && let Err(e) = fleet.git.publish(&l).await
                {
                    eprintln!("offline publication unavailable: {e:?}");
                }
            }
            for l in fleet.unsettled().await.unwrap_or_default() {
                let key = (
                    l.task.plan.project_id.clone(),
                    format!("settle-{}", l.attempt_id.as_str()),
                );
                // Only failures are counted; waiting for evidence is not one.
                if tries.get(&key).is_none_or(|n| *n < TRIES)
                    && let Err(e) = fleet.close(&l).await
                {
                    attempt(&mut tries, &key);
                    eprintln!("offline settlement unavailable: {e:?}");
                }
            }
            while let Some(done) = tasks.try_join_next() {
                if let Ok(Some(key)) = done {
                    running.remove(&key);
                }
            }
            tokio::select! {
                _ = stop.changed() => {}
                _ = tokio::time::sleep(TICK) => {}
            }
        }
        tasks.abort_all();
        while tasks.join_next().await.is_some() {}
        let _ = close.send(());
        let _ = server.await;
    }
    /// Active dispatched attempts with work (a synthetic job or a pinned coding
    /// source) and no worker enrollment yet. The flag marks coding work.
    async fn launched(&self) -> Result<Vec<(LeaseRef, bool)>, sqlx::Error> {
        let rows = sqlx::query("SELECT a.project_id,a.plan_id,a.version,a.task_id,a.attempt_id,a.epoch,s2.task_id IS NOT NULL AS coding FROM aws_launch_requests r JOIN task_attempts a USING(project_id,attempt_id) JOIN attempt_states s USING(project_id,attempt_id) JOIN dispatch_operations d USING(project_id,attempt_id) LEFT JOIN synthetic_jobs j ON j.project_id=a.project_id AND j.attempt_id=a.attempt_id LEFT JOIN coding_sources s2 ON s2.project_id=a.project_id AND s2.plan_id=a.plan_id AND s2.version=a.version AND s2.task_id=a.task_id WHERE (j.attempt_id IS NOT NULL OR s2.task_id IS NOT NULL) AND r.purpose='coding' AND s.state='admitted' AND d.state='active' AND NOT EXISTS(SELECT 1 FROM worker_enrollments e WHERE e.project_id=a.project_id AND e.attempt_id=a.attempt_id) ORDER BY a.project_id,a.attempt_id LIMIT 16")
            .fetch_all(&self.store.pool)
            .await?;
        Ok(rows
            .iter()
            .filter_map(|r| Some((lease(r)?, r.get::<bool, _>(6))))
            .collect())
    }
    /// Received coding results with no acceptance. Their bytes are untrusted.
    async fn received(&self) -> Result<Vec<LeaseRef>, sqlx::Error> {
        let rows = sqlx::query("SELECT a.project_id,a.plan_id,a.version,a.task_id,a.attempt_id,a.epoch FROM coding_artifacts c JOIN task_attempts a USING(project_id,attempt_id) JOIN attempt_states s USING(project_id,attempt_id) JOIN dispatch_operations d USING(project_id,attempt_id) JOIN worker_sessions w USING(project_id,attempt_id) WHERE s.state='admitted' AND d.state='active' AND json_extract(w.state,'$.phase')='ResultReceived' AND NOT EXISTS(SELECT 1 FROM task_acceptances t WHERE t.project_id=a.project_id AND t.attempt_id=a.attempt_id) ORDER BY a.project_id,a.attempt_id LIMIT 16")
            .fetch_all(&self.store.pool)
            .await?;
        Ok(rows.iter().filter_map(lease).collect())
    }
    /// Ended attempts whose capacity is still reserved.
    async fn unsettled(&self) -> Result<Vec<LeaseRef>, sqlx::Error> {
        let rows = sqlx::query("SELECT a.project_id,a.plan_id,a.version,a.task_id,a.attempt_id,a.epoch FROM provider_capacity_reservations r JOIN task_attempts a USING(project_id,attempt_id) JOIN attempt_states s USING(project_id,attempt_id) WHERE r.state='held' AND s.state IN ('succeeded','fenced') ORDER BY a.project_id,a.attempt_id LIMIT 64")
            .fetch_all(&self.store.pool)
            .await?;
        Ok(rows.iter().filter_map(lease).collect())
    }
    /// Closes one ended attempt: the stop of every launched task is journaled from
    /// a provider inspection, then the simulated final invoice goes through the
    /// ledger and the capacity kernel. `false` means the evidence is not there.
    async fn close(&self, l: &LeaseRef) -> Result<bool, WorkerError> {
        let f = &self.fargate;
        let verified: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM aws_launch_requests WHERE project_id=? AND attempt_id=? AND purpose='verifier')")
            .bind(l.task.plan.project_id.as_str())
            .bind(l.attempt_id.as_str())
            .fetch_one(&self.store.pool)
            .await
            .map_err(closed)?;
        let verifier = if verified {
            Some(
                f.execution
                    .offline_verifier(
                        self.git
                            .coordinator(&l.task.plan.project_id)
                            .await
                            .map_err(closed)?,
                        aws::verifier_configuration(&l.task.task_id).map_err(closed)?,
                    )
                    .map_err(closed)?,
            )
        } else {
            None
        };
        let mut tasks = Vec::new();
        for execution in std::iter::once(&f.execution).chain(verifier.as_ref()) {
            let Ok(status) = execution.status(l).await else {
                return Ok(false);
            };
            // Asked only about a task the simulator knows to be stopped, so that
            // missing state never turns into an unknown exposure here.
            let Some(arn) = status.task.filter(|t| f.world.stopped(t)) else {
                return Ok(false);
            };
            let status = if status.lifecycle == EcsLifecycle::Stopped {
                execution.status(l).await
            } else {
                execution.reconcile(l).await
            }
            .map_err(closed)?;
            if status.lifecycle != EcsLifecycle::Stopped || status.unknown_exposure {
                return Ok(false);
            }
            tasks.push(arn.as_str().to_owned());
        }
        let dispatcher = OutboxDispatcher::new(self.store.clone());
        let policy = OfflineWorkerPolicy::new(self.registry.clone());
        if dispatcher
            .reconcile(l, f.as_ref(), &policy, &SystemClock, Limits::default())
            .await?
            != DispatchState::Finished
        {
            return Ok(false);
        }
        let invoice = Invoice::new(l, tasks).ok_or(WorkerError::Unauthorized)?;
        if !billing::settle(&self.store, &invoice)
            .await
            .map_err(closed)?
        {
            return Ok(false);
        }
        let evidence = self
            .billing
            .close(&invoice)
            .ok_or(WorkerError::Unauthorized)?;
        self.registry
            .reconcile_capacity(
                &CapacityRelease {
                    lease: l.clone(),
                    request_id: RequestId::new(format!("release-{}", evidence.as_str()))?,
                    evidence,
                },
                &SystemClock,
            )
            .await
            .map_err(closed)?;
        Ok(true)
    }
    /// Independent verification of one received result: the verifier's own
    /// launch, protected delivery and process, then the kernel's acceptance.
    /// The controller neither runs the commands nor judges the report here.
    async fn verify(&self, l: &LeaseRef, url: &str) -> Result<(), WorkerError> {
        let f = &self.fargate;
        let (project, task) = (&l.task.plan.project_id, &l.task.task_id);
        let account = aws::verifier_account_ref(task).map_err(closed)?;
        let coding = f.execution.offline_request(l).await.map_err(closed)?;
        let co = self.git.coordinator(project).await.map_err(closed)?;
        let verifier = f
            .execution
            .offline_verifier(co, aws::verifier_configuration(task).map_err(closed)?)
            .map_err(closed)?;
        f.world
            .register(&l.task, Purpose::Verifier)
            .map_err(closed)?;
        f.identity
            .offline_check(project, &account)
            .await
            .map_err(closed)?;
        // A durable request is never replaced, and its launch never repeated.
        if verifier.offline_request(l).await.is_err() {
            let now = SystemClock.now().map_err(closed)?;
            verifier
                .prepare(
                    l,
                    &account,
                    &aws::allocation(&l.task, Purpose::Verifier, now).map_err(closed)?,
                    &aws::exposure(coding.maximum, true, now).map_err(closed)?,
                )
                .await
                .map_err(closed)?;
        }
        verifier
            .launch_verifier(l, &SystemClock)
            .await
            .map_err(closed)?;
        let delivery = verifier.verifier_delivery(l).await.map_err(closed)?;
        let arn = delivery.execution.task.clone();
        let result = async {
            verifier.authorize_verifier(l).await.map_err(closed)?;
            let payload = f
                .world
                .read_verifier_as_role(
                    delivery.task_role(),
                    &delivery,
                    SystemClock.now().map_err(closed)?,
                )
                .await
                .map_err(closed)?;
            let mut process = VerifierProcess::start(url, &self.root, &delivery, &payload).await?;
            let deadline = tokio::time::Instant::now() + VERIFIER_LIMIT;
            // Each verifier request needs a provider inspection younger than 15 s.
            while !process.finished(REINSPECT).await? {
                if tokio::time::Instant::now() >= deadline {
                    return Err(WorkerError::Unauthorized);
                }
                verifier.authorize_verifier(l).await.map_err(closed)?;
            }
            self.git.accept(l).await.map_err(closed)
        }
        .await;
        f.world.exited(&arn);
        result
    }
    /// Controller part: receipt binding and protected bootstrap, then what the
    /// container can read with its own role.
    async fn start(&self, lease: &LeaseRef, coding: bool) -> Result<SimulatedTask, WorkerError> {
        let f = &self.fargate;
        let expected = f.execution.bind_receipt(lease).await.map_err(closed)?;
        let request = f.execution.offline_request(lease).await.map_err(closed)?;
        let plan = ProtectedDelivery {
            format: 1,
            execution: expected.clone(),
            secret: request.bootstrap.secret.clone(),
            // Stable across retries of the same durable request.
            version_id: request.digest().map_err(closed)?[..32].to_owned(),
            expires_at: request.bootstrap.expires_at,
        };
        let challenge = self
            .server
            .prepare_fargate_bootstrap(
                &PrepareBootstrap {
                    lease: lease.clone(),
                    request_id: RequestId::new(format!(
                        "offline-bootstrap-{}",
                        &request.client_token[..32]
                    ))?,
                    evidence: EvidenceRef::new("offline-protected-resource").map_err(closed)?,
                },
                &plan,
            )
            .await
            .map_err(closed)?;
        let delivered = ProtectedDelivery {
            version_id: challenge.secret_version.clone(),
            expires_at: challenge.expires_at,
            ..plan
        };
        let material = f
            .world
            .read_as_role(
                &expected.workload.task_role,
                &delivered,
                SystemClock.now().map_err(closed)?,
            )
            .await
            .map_err(closed)?;
        Ok(SimulatedTask {
            arn: expected.task,
            attempt: lease.attempt_id.as_str().to_owned(),
            material,
            coding,
            behavior: crate::offline::behavior(
                &lease.task.task_id,
                match Purpose::of(&request.account_ref, &lease.task.task_id).map_err(closed)? {
                    Purpose::Retry => 2,
                    _ => 1,
                },
            ),
        })
    }
}
/// Simulated container: possession proof over its own TLS channel, then the
/// ordinary worker protocol. The script's idle waits are not simulated.
async fn run_task(
    url: &str,
    root: CertificateDer<'static>,
    task: SimulatedTask,
) -> Result<(), ClientError> {
    let mut client = WorkerHttpClient::offline(ControllerEndpoint::parse(url)?, root)?;
    let suffix: String = task.attempt.chars().rev().take(32).collect();
    let request =
        |kind: &str| RequestId::new(format!("{kind}-{suffix}")).map_err(|_| ClientError::Protocol);
    let execution = task.material.challenge().execution.clone();
    task.material
        .authenticate(&mut client, request("offline-claim")?)
        .await?;
    if task.coding {
        return run_coding(client, &execution).await;
    }
    let assignment = client.assignment(request("offline-assign")?).await?;
    let start = SystemClock.now().map_err(|_| ClientError::Protocol)?;
    let script = FakeWorker::new(assignment.binding, assignment.capabilities, assignment.seed)
        .and_then(|w| w.with_inputs(assignment.inputs))
        .and_then(|w| w.script(task.behavior, start))
        .map_err(|_| ClientError::Protocol)?;
    for event in &script.events {
        let SimulatedInput::Message(bytes) = &event.input else {
            continue;
        };
        let message: WorkerMessage =
            serde_json::from_slice(bytes).map_err(|_| ClientError::Protocol)?;
        let artifact = match &message.body {
            WorkerBody::SubmitResult {
                outcome: ExecutionOutcome::Succeeded { .. },
            } => script.artifact.as_ref().map(|a| a.bytes.as_slice()),
            _ => None,
        };
        client.message(message, artifact).await?;
    }
    Ok(())
}
/// Simulated coding container: sealed work and pinned source over HTTPS, one
/// deterministic edit, and an untrusted result. No model and no repository access.
async fn run_coding(client: WorkerHttpClient, e: &ExpectedExecution) -> Result<(), ClientError> {
    let now = || SystemClock.now().map_err(|_| ClientError::Protocol);
    // Same request identity as `CodingWorker::begin`: an idempotent replay.
    let work = client
        .coding_work(
            RequestId::new("coding-work-v1").map_err(|_| ClientError::Protocol)?,
            now()?,
        )
        .await?;
    let capabilities = DeclaredCapabilities {
        models: vec![work.profile.model.clone()],
        efforts: vec![work.profile.effort],
        access_modes: vec![work.profile.access_mode],
        cpu_millis: e.workload.cpu_units * 1000 / 1024,
        memory_mib: e.workload.memory_mib,
        evidence: Some(
            CapabilityRef::new(format!("aws-approved-{}", &e.operation_token[..32]))
                .map_err(|_| ClientError::Protocol)?,
        ),
    };
    let mut worker = CodingWorker::begin(client, capabilities, now()?).await?;
    let mut changes = Vec::new();
    for path in &worker.work().context.paths {
        let file = worker
            .source()
            .files
            .iter()
            .find(|f| f.path == *path)
            .ok_or(ClientError::Protocol)?;
        let name = path
            .strip_prefix("src/")
            .and_then(|n| n.strip_suffix(".txt"))
            .ok_or(ClientError::Protocol)?;
        changes.push(FileChange::Modify {
            path: path.clone(),
            original_sha256: Digest::new(super::hex(&Sha256::digest(&file.bytes)))
                .map_err(|_| ClientError::Protocol)?,
            content: format!("{name}={}\n", expected_value(name)),
        });
    }
    let verification = format!("offline-verify-{}", e.binding.attempt_id.as_str());
    worker.submit(changes, verification).await?;
    Ok(())
}

#[cfg(test)]
pub(in crate::controller_keys) mod process_tests {
    pub(super) const MARKER: &str = "ROLVYA_OFFLINE_VERIFIER_PROCESS";
    pub(super) const DRIVER: &str =
        "controller_keys::worker_auth::offline::process_tests::offline_verifier_process_child";
    /// Entry point of the separate process in installed tests; the offline
    /// binary's `offline-verify` command calls the same function.
    #[tokio::test]
    async fn offline_verifier_process_child() {
        if std::env::var_os(MARKER).is_none() {
            return;
        }
        // Nothing but the marker and an empty private directory is inherited.
        assert_eq!(std::env::vars_os().count(), 1);
        assert_eq!(std::fs::read_dir(".").unwrap().count(), 0);
        let mut input = zeroize::Zeroizing::new(Vec::new());
        std::io::Read::read_to_end(&mut std::io::stdin(), &mut input).unwrap();
        super::run_verifier_process(&input).await.unwrap();
    }
    #[tokio::test]
    async fn offline_verifier_process_refuses_anything_but_its_exact_delivery() {
        use crate::controller_keys::worker_auth::aws_fargate::fixture;
        for raw in [&b""[..], b"{}", b"not json"] {
            assert!(super::run_verifier_process(raw).await.is_err());
        }
        let e = fixture::expected("task-a");
        let delivery = super::ProtectedDelivery {
            format: 1,
            secret: super::aws::allocation(&e.binding.task, super::Purpose::Verifier, 0)
                .unwrap()
                .secret,
            version_id: "a".repeat(32),
            expires_at: e.authorized_at + 90,
            execution: e,
        };
        // Not a verifier command, and a payload that names no grant.
        for command in [
            vec!["worker"],
            vec!["v", "--policy", "x", "--executables", "y"],
        ] {
            let mut delivery = delivery.clone();
            delivery.execution.workload.command = command.into_iter().map(str::to_owned).collect();
            let input = serde_json::to_vec(&super::VerifierInput {
                url: "https://localhost:1/",
                root: "AA==",
                delivery,
                payload: "e30=",
            })
            .unwrap();
            assert!(super::run_verifier_process(&input).await.is_err());
        }
    }
    #[test]
    fn a_failing_effect_is_tried_a_bounded_number_of_times() {
        let mut tries = Default::default();
        let key = (
            rolvya_domain::ids::ProjectId::new("p").unwrap(),
            "a".to_owned(),
        );
        for _ in 0..super::TRIES {
            assert!(super::attempt(&mut tries, &key));
        }
        assert!(!super::attempt(&mut tries, &key));
    }
}
