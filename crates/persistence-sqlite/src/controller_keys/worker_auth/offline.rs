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
        DeliveredPossession, ExpectedExecution, FargateIdentity, ProtectedDelivery, TaskArn,
        execution::FargateExecution,
        offline::{self as aws, OfflineAws},
    },
    https::{
        HttpsWorkerServer,
        client::{ClientError, ControllerEndpoint, WorkerHttpClient},
        coding_worker::CodingWorker,
        tls::ServerIdentity,
    },
};
use crate::{
    PlanStore, RequestId,
    admission::{Clock, LeaseRef, SchedulerPolicy, SystemClock},
    controller_keys::ControllerBootstrap,
    finance::EvidenceRef,
    offline::{OfflineGit, expected_value},
    orchestration::coding::FileChange,
    worker_control::{
        LaunchAdapter, LaunchAuthorization, LaunchCommand, LaunchResult, ProviderObservation,
    },
    worker_simulation::{FakeBehavior, FakeWorker, SimulatedInput, WorkerError},
};
use rolvya_domain::{
    ids::{AttemptId, CapabilityRef, PlanId, PlanVersion, ProjectId, TaskId},
    plan::{PlanKey, TaskRef},
    worker::{DeclaredCapabilities, Digest, ExecutionOutcome, WorkerBody, WorkerMessage},
};
use rustls::pki_types::CertificateDer;
use sha2::{Digest as _, Sha256};
use sqlx::Row;
use std::{
    collections::BTreeMap,
    sync::{Arc, RwLock},
    time::Duration,
};
use tokio::{net::TcpListener, sync::watch, task::JoinSet};

const TICK: Duration = Duration::from_millis(500);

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
        let account = aws::account_ref(&lease.task.task_id).map_err(closed)?;
        let now = clock.now().map_err(closed)?;
        self.world.register(&lease.task).map_err(closed)?;
        self.identity
            .offline_check(&lease.task.plan.project_id, &account)
            .await
            .map_err(closed)?;
        self.execution
            .prepare(
                &lease,
                &account,
                &aws::allocation(&lease.task, now).map_err(closed)?,
                &aws::exposure(cmd.reserved(), now).map_err(closed)?,
            )
            .await
            .map_err(closed)?;
        self.execution.launch(auth, clock).await
    }
}

/// One simulated task, as ECS would have started it.
struct SimulatedTask {
    arn: TaskArn,
    attempt: String,
    material: DeliveredPossession,
    coding: bool,
}

pub struct OfflineFleet {
    fargate: Arc<OfflineFargate>,
    server: Arc<HttpsWorkerServer>,
    store: PlanStore,
    git: Arc<OfflineGit>,
    root: CertificateDer<'static>,
    host: String,
}
impl OfflineFleet {
    /// `policy` is the multi-project scheduling policy of the worker boundary;
    /// `root` is the host's offline certificate, the simulated task's only trust.
    pub(in crate::controller_keys) async fn open(
        bootstrap: &ControllerBootstrap,
        policy: Arc<dyn SchedulerPolicy>,
        git: Arc<OfflineGit>,
        tls: ServerIdentity,
        root: CertificateDer<'static>,
        host: String,
    ) -> Result<Self, WorkerError> {
        let world = Arc::new(OfflineAws::default());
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
        let mut tasks = JoinSet::new();
        while !*stop.borrow() {
            self.fargate.refresh().await;
            // Unpinned coding leaves are not admitted; retried every tick.
            if !matches!(self.git.pin_pending().await, Ok(0)) {
                eprintln!("offline coding source unavailable");
            }
            let launched = self.launched().await.unwrap_or_else(|_| {
                eprintln!("offline launched attempts unavailable");
                Vec::new()
            });
            for (lease, coding) in launched {
                match self.start(&lease, coding).await {
                    Ok(task) => {
                        let (url, root, world) =
                            (url.clone(), self.root.clone(), self.fargate.world.clone());
                        tasks.spawn(async move {
                            let arn = task.arn.clone();
                            if run_task(&url, root, task).await.is_err() {
                                eprintln!("offline simulated task stopped without a result");
                            }
                            world.exited(&arn);
                        });
                    }
                    // Retried while no enrollment exists; otherwise the lease
                    // expires and the attempt is fenced, never relaunched.
                    Err(e) => eprintln!("offline worker bootstrap unavailable: {e:?}"),
                }
            }
            while tasks.try_join_next().is_some() {}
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
            .filter_map(|r| {
                let lease = LeaseRef {
                    task: TaskRef {
                        plan: PlanKey {
                            project_id: ProjectId::new(r.get::<String, _>(0)).ok()?,
                            plan_id: PlanId::new(r.get::<String, _>(1)).ok()?,
                            version: PlanVersion::new(r.get::<i64, _>(2) as u64).ok()?,
                        },
                        task_id: TaskId::new(r.get::<String, _>(3)).ok()?,
                    },
                    attempt_id: AttemptId::new(r.get::<String, _>(4)).ok()?,
                    epoch: r.get::<i64, _>(5) as u64,
                };
                Some((lease, r.get::<bool, _>(6)))
            })
            .collect())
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
        .and_then(|w| w.script(FakeBehavior::Success, start))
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
