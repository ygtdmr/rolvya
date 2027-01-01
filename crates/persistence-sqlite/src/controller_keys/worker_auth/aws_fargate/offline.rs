//! RC-04 offline-validation AWS simulator. Compiled only with the
//! `offline-validation` feature. It answers the official AWS SDK's serialized
//! requests in process: there is no socket, resolver or endpoint override here.
//!
//! The simulated account is the unassignable `000000000000` in the nonexistent
//! region `offline-region-1`. State is in memory: after a controller restart the
//! simulated tasks are gone, and the real journal must treat them as unknown.
use super::{
    AwsIdentityError as E, execution::BootstrapAllocation, execution::ExposureEnvelope,
    execution::UnitRate, execution::verifier::VerifierConfiguration, secrets_sdk::SecretSdk,
    secure::*, store::FargateIdentity, *,
};
use crate::{
    RequestId, admission::SchedulerPolicy, controller_keys::ControllerBootstrap,
    controller_keys::provider_accounts::CredentialReference,
    controller_keys::worker_auth::https::verifier::hash_file, finance::EvidenceRef,
    orchestration::coding,
};
use aws_smithy_runtime_api::client::{
    http::{
        HttpConnector, HttpConnectorFuture, SharedHttpClient, SharedHttpConnector, http_client_fn,
    },
    orchestrator::{HttpRequest, HttpResponse},
    result::ConnectorError,
};
use aws_smithy_types::body::SdkBody;
use rolvya_domain::{
    ids::{ProjectId, TaskId},
    money::{CostBreakdown, Money},
    plan::TaskRef,
    worker::Digest,
};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use sqlx::Row;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, MutexGuard},
};

pub(in crate::controller_keys) const ACCOUNT: &str = "000000000000";
pub(in crate::controller_keys) const CONNECTION: &str = "offline-aws";
pub(in crate::controller_keys) const RECORD: &str = "offline-aws-controller";
pub(in crate::controller_keys) const PURPOSE: &str = "aws-controller-inspection";
/// Every simulated access key carries this prefix; the simulator refuses others.
pub(in crate::controller_keys) const ACCESS_KEY_PREFIX: &str = "offline-";
const REGION: &str = "offline-region-1";
const ROLE_ID: &str = "AROAOFFLINECONTROLLER";
const RUNTIME_SECONDS: u32 = 60;
const BOOTSTRAP_SECONDS: i64 = 90;
const VERIFIER_CONTAINER: &str = "verifier";
const VERIFIER_PREFIX: &str = "offline-verifier-";
const RETRY_PREFIX: &str = "offline-retry-";
const WORKER_PREFIX: &str = "offline-aws-";

/// What one enrollment is for. Each purpose has its own account reference, task
/// role, secret and task definition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::controller_keys) enum Purpose {
    Worker,
    /// The second attempt of a task that the kernel may retry.
    Retry,
    Verifier,
}
impl Purpose {
    /// Derived from the exact account reference, never from a caller's claim.
    pub(in crate::controller_keys) fn of(account: &EvidenceRef, task: &TaskId) -> Result<Self, E> {
        [Self::Worker, Self::Retry, Self::Verifier]
            .into_iter()
            .find(|p| purpose_account(task, *p).is_ok_and(|a| a == *account))
            .ok_or(E::ScopeMismatch)
    }
    fn parse(account: &str) -> Option<(Self, TaskId)> {
        [
            (Self::Worker, WORKER_PREFIX),
            (Self::Retry, RETRY_PREFIX),
            (Self::Verifier, VERIFIER_PREFIX),
        ]
        .into_iter()
        .find_map(|(p, prefix)| Some((p, TaskId::new(account.strip_prefix(prefix)?).ok()?)))
    }
}

/// One account enrollment per task: a task role and a bootstrap secret are
/// exclusive to one attempt by schema, so an enrollment runs a single attempt.
pub(crate) fn account_ref(task: &TaskId) -> Result<EvidenceRef, E> {
    EvidenceRef::new(format!("{WORKER_PREFIX}{}", task.as_str())).map_err(|_| E::InvalidInput)
}
/// The retry's own enrollment. Refused for a task that is never retried.
pub(crate) fn retry_account_ref(task: &TaskId) -> Result<EvidenceRef, E> {
    if !crate::offline::retried(task) {
        return Err(E::ScopeMismatch);
    }
    EvidenceRef::new(format!("{RETRY_PREFIX}{}", task.as_str())).map_err(|_| E::InvalidInput)
}
fn key(project: &ProjectId, task: &TaskId) -> String {
    super::super::hex(&Sha256::digest(
        format!(
            "rolvya/offline-aws/v1\0{}\0{}",
            project.as_str(),
            task.as_str()
        )
        .as_bytes(),
    ))[..24]
        .to_owned()
}
fn secret(task: &TaskRef, kind: &str) -> Result<SecretArn, E> {
    let k = key(&task.plan.project_id, &task.task_id);
    SecretArn::parse(&format!(
        "arn:aws:secretsmanager:{REGION}:{ACCOUNT}:secret:offline/{kind}/{k}-{}",
        &k[..6]
    ))
}
/// The independent verifier's own enrollment, role, secret and task definition.
pub(crate) fn verifier_account_ref(task: &TaskId) -> Result<EvidenceRef, E> {
    EvidenceRef::new(format!("{VERIFIER_PREFIX}{}", task.as_str())).map_err(|_| E::InvalidInput)
}
pub(super) fn purpose_account(task: &TaskId, purpose: Purpose) -> Result<EvidenceRef, E> {
    match purpose {
        Purpose::Worker => account_ref(task),
        Purpose::Retry => retry_account_ref(task),
        Purpose::Verifier => verifier_account_ref(task),
    }
}
pub(super) fn purpose_secret(task: &TaskRef, purpose: Purpose) -> Result<SecretArn, E> {
    secret(
        task,
        match purpose {
            Purpose::Worker => "bootstrap",
            Purpose::Retry => "retry",
            Purpose::Verifier => "verifier",
        },
    )
}
pub(super) fn purpose_workload(task: &TaskRef, purpose: Purpose) -> Result<FargateWorkload, E> {
    workload_of(&task.plan.project_id, &task.task_id, purpose)
}
fn workload_of(project: &ProjectId, task: &TaskId, purpose: Purpose) -> Result<FargateWorkload, E> {
    match purpose {
        Purpose::Worker => workload(project, task),
        Purpose::Retry => retry_workload(project, task),
        Purpose::Verifier => verifier_workload(project, task),
    }
}
/// The worker's workload with its own task definition and role.
fn retry_workload(project: &ProjectId, task: &TaskId) -> Result<FargateWorkload, E> {
    retry_account_ref(task)?;
    let k = key(project, task);
    let mut w = workload(project, task)?;
    w.task_definition = TaskDefinitionArn::parse(&format!(
        "arn:aws:ecs:{REGION}:{ACCOUNT}:task-definition/offline-retry-{k}:1"
    ))?;
    w.task_role = RoleArn::parse(&format!("arn:aws:iam::{ACCOUNT}:role/offline/retry-{k}"))?;
    w.validate()?;
    Ok(w)
}
/// The measured executables of this host. Read, never executed, by the controller.
pub(in crate::controller_keys::worker_auth) fn verifier_configuration(
    task: &TaskId,
) -> Result<VerifierConfiguration, E> {
    let policy = crate::offline::verification(task).ok_or(E::ScopeMismatch)?;
    let executables = policy
        .commands
        .iter()
        .map(|argv| {
            let path = argv.first().ok_or(E::IsolationMismatch)?;
            let sha = hash_file(std::path::Path::new(path)).map_err(|_| E::IsolationMismatch)?;
            Ok((path.clone(), sha))
        })
        .collect::<Result<_, E>>()?;
    Ok(VerifierConfiguration { executables })
}
/// Refused for a task without a verification policy. The command commits to the policy and to the measured executables, so a changed host
/// executable no longer matches the Owner-approved enrollment.
pub(in crate::controller_keys) fn verifier_workload(
    project: &ProjectId,
    task: &TaskId,
) -> Result<FargateWorkload, E> {
    let policy = crate::offline::verification(task).ok_or(E::ScopeMismatch)?;
    let executables = verifier_configuration(task)?.executables;
    let commitment =
        |v: Result<Digest, crate::orchestration::OrchestrationError>| v.map_err(|_| E::Integrity);
    let k = key(project, task);
    let mut w = workload(project, task)?;
    w.task_definition = TaskDefinitionArn::parse(&format!(
        "arn:aws:ecs:{REGION}:{ACCOUNT}:task-definition/offline-verifier-{k}:1"
    ))?;
    let role = |name: &str| RoleArn::parse(&format!("arn:aws:iam::{ACCOUNT}:role/offline/{name}"));
    w.task_role = role(&format!("verifier-{k}"))?;
    w.execution_role = role("verifier-execution")?;
    w.image_digest = format!("sha256:{}", "1".repeat(64));
    w.image = format!("offline.invalid/verifier@{}", w.image_digest);
    w.container = VERIFIER_CONTAINER.into();
    w.command = vec![
        "/opt/rolvya/verifier".into(),
        "--policy".into(),
        commitment(coding::commitment(&policy))?.as_str().into(),
        "--executables".into(),
        commitment(coding::commitment(&executables))?
            .as_str()
            .into(),
    ];
    w.validate()?;
    Ok(w)
}
pub(in crate::controller_keys) fn workload(
    project: &ProjectId,
    task: &TaskId,
) -> Result<FargateWorkload, E> {
    let k = key(project, task);
    let digest = format!("sha256:{}", "0".repeat(64));
    let role = |name: &str| RoleArn::parse(&format!("arn:aws:iam::{ACCOUNT}:role/offline/{name}"));
    let review = || EvidenceRef::new("offline-simulated-review").map_err(|_| E::InvalidInput);
    let w = FargateWorkload {
        coding_isolation: None,
        attempt_resources: None,
        format: 1,
        cluster: ClusterArn::parse(&format!("arn:aws:ecs:{REGION}:{ACCOUNT}:cluster/offline"))?,
        task_definition: TaskDefinitionArn::parse(&format!(
            "arn:aws:ecs:{REGION}:{ACCOUNT}:task-definition/offline-worker-{k}:1"
        ))?,
        task_role: role(&format!("task-{k}"))?,
        execution_role: role("execution")?,
        controller_role: role("offline-controller")?,
        controller_role_id: ROLE_ID.into(),
        image: format!("offline.invalid/worker@{digest}"),
        image_digest: digest,
        container: "worker".into(),
        cpu_units: 1024,
        memory_mib: 2048,
        ephemeral_gib: 20,
        platform_version: "1.4.0".into(),
        architecture: "X86_64".into(),
        user: "10001:10001".into(),
        command: vec!["offline-worker".into()],
        vpc: "vpc-00000000000000000".into(),
        subnets: vec!["subnet-00000000000000000".into()],
        security_groups: vec!["sg-00000000000000000".into()],
        network_review: review()?,
        iam_review: review()?,
        runtime_seconds: RUNTIME_SECONDS,
    };
    w.validate()?;
    Ok(w)
}
/// The exact enrollment an Owner may consent to. It references a Broker record
/// and carries no secret.
pub(in crate::controller_keys) fn enrollment(
    project: &ProjectId,
    task: &TaskId,
    credential_version: i64,
    valid_until: i64,
) -> Result<AccountEnrollment, E> {
    simulated_enrollment(
        project,
        account_ref(task)?,
        workload(project, task)?,
        credential_version,
        valid_until,
    )
}
/// The second attempt's enrollment, for a task that the kernel may retry.
pub(in crate::controller_keys) fn retry_enrollment(
    project: &ProjectId,
    task: &TaskId,
    credential_version: i64,
    valid_until: i64,
) -> Result<AccountEnrollment, E> {
    simulated_enrollment(
        project,
        retry_account_ref(task)?,
        retry_workload(project, task)?,
        credential_version,
        valid_until,
    )
}
/// The verifier's enrollment, for a task that has a verification policy.
pub(in crate::controller_keys) fn verifier_enrollment(
    project: &ProjectId,
    task: &TaskId,
    credential_version: i64,
    valid_until: i64,
) -> Result<AccountEnrollment, E> {
    simulated_enrollment(
        project,
        verifier_account_ref(task)?,
        verifier_workload(project, task)?,
        credential_version,
        valid_until,
    )
}
fn simulated_enrollment(
    project: &ProjectId,
    account_ref: EvidenceRef,
    workload: FargateWorkload,
    credential_version: i64,
    valid_until: i64,
) -> Result<AccountEnrollment, E> {
    Ok(AccountEnrollment {
        project: project.clone(),
        request_id: RequestId::new(format!("enroll-{}", account_ref.as_str()))
            .map_err(|_| E::InvalidInput)?,
        account_ref,
        expected_version: 0,
        workload,
        credential: CredentialReference {
            connection: CONNECTION.into(),
            account: ACCOUNT.into(),
            provider: "aws".into(),
            record: RECORD.into(),
            purpose: PURPOSE.into(),
            version: credential_version,
        },
        consent_reference: EvidenceRef::new("offline-owner-consent")
            .map_err(|_| E::InvalidInput)?,
        valid_until,
        revoked: false,
    })
}
pub(in crate::controller_keys::worker_auth) fn allocation(
    task: &TaskRef,
    purpose: Purpose,
    now: i64,
) -> Result<BootstrapAllocation, E> {
    Ok(BootstrapAllocation {
        secret: purpose_secret(task, purpose)?,
        task_role: purpose_workload(task, purpose)?.task_role,
        expires_at: now + BOOTSTRAP_SECONDS,
    })
}
/// Zero unit rates: nothing is billable. The verifier's fixed share and the
/// worker's remainder add up to the one reservation that admission made.
pub(in crate::controller_keys::worker_auth) fn exposure(
    reserved: CostBreakdown,
    verifier: bool,
    now: i64,
) -> Result<ExposureEnvelope, E> {
    let money = |n: i64| Money::new(n, reserved.compute.currency()).map_err(|_| E::FinancialRisk);
    let share = CostBreakdown {
        ai_api: money(0)?,
        compute: money(1)?,
        storage: money(1)?,
        transfer: money(0)?,
    };
    let rest = |total: Money, part: Money| {
        money(
            total
                .minor_units()
                .checked_sub(part.minor_units())
                .ok_or(E::FinancialRisk)?,
        )
    };
    let fixed = if verifier {
        share
    } else {
        CostBreakdown {
            ai_api: rest(reserved.ai_api, share.ai_api)?,
            compute: rest(reserved.compute, share.compute)?,
            storage: rest(reserved.storage, share.storage)?,
            transfer: rest(reserved.transfer, share.transfer)?,
        }
    };
    let free = UnitRate {
        charge: money(0)?,
        units: 1,
    };
    Ok(ExposureEnvelope {
        format: 1,
        evidence: EvidenceRef::new("offline-zero-price").map_err(|_| E::InvalidInput)?,
        revision: 1,
        collected_at: now,
        valid_until: now + 600,
        runtime_seconds: RUNTIME_SECONDS,
        provisioning_seconds: 30,
        termination_seconds: 30,
        cpu_unit_second: free,
        memory_mib_second: free,
        extra_gib_second: free,
        fixed,
    })
}

struct Task {
    arn: String,
    started_by: String,
    digest: String,
    workload: FargateWorkload,
    running: bool,
}
#[derive(Default)]
struct State {
    definitions: BTreeMap<String, FargateWorkload>,
    /// Keyed by ECS client token, like the provider's idempotency.
    tasks: BTreeMap<String, Task>,
    policies: BTreeMap<String, Value>,
    secrets: BTreeMap<String, BTreeMap<String, zeroize::Zeroizing<Vec<u8>>>>,
}
#[derive(Default)]
pub(in crate::controller_keys::worker_auth) struct OfflineAws(Mutex<State>);
impl OfflineAws {
    fn state(&self) -> MutexGuard<'_, State> {
        // A panic under the lock leaves plain maps; the journal stays authority.
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
    /// The workload must be the exact simulated one for this task and purpose.
    pub(super) fn known(
        &self,
        task: &TaskRef,
        purpose: Purpose,
        w: &FargateWorkload,
    ) -> Result<(), E> {
        if *w != purpose_workload(task, purpose)? {
            return Err(E::ScopeMismatch);
        }
        Ok(())
    }
    pub(in crate::controller_keys::worker_auth) fn register(
        &self,
        task: &TaskRef,
        purpose: Purpose,
    ) -> Result<(), E> {
        let w = purpose_workload(task, purpose)?;
        self.state()
            .definitions
            .insert(w.task_definition.as_str().into(), w);
        Ok(())
    }
    /// The simulated container exited.
    pub(in crate::controller_keys::worker_auth) fn exited(&self, arn: &TaskArn) {
        for task in self.state().tasks.values_mut() {
            if task.arn == arn.as_str() {
                task.running = false;
            }
        }
    }
    /// Whether the simulator still knows this task, and that it has exited. After
    /// a restart nothing is known, so nothing can be billed.
    pub(in crate::controller_keys::worker_auth) fn stopped(&self, arn: &TaskArn) -> bool {
        self.state()
            .tasks
            .values()
            .any(|t| t.arn == arn.as_str() && !t.running)
    }
    pub(super) fn http(self: &Arc<Self>) -> SharedHttpClient {
        let c = SharedHttpConnector::new(Connector {
            world: self.clone(),
            secret: None,
        });
        http_client_fn(move |_, _| c.clone())
    }
    fn secrets(
        self: &Arc<Self>,
        plan: &ProtectedDelivery,
        role: Option<RoleArn>,
    ) -> SharedHttpClient {
        let c = SharedHttpConnector::new(Connector {
            world: self.clone(),
            secret: Some(Arc::new((plan.clone(), role))),
        });
        http_client_fn(move |_, _| c.clone())
    }
    /// What a container holding `role` can read. Authorization is by IAM role,
    /// as at AWS, never by a self-asserted task ARN.
    pub(in crate::controller_keys::worker_auth) async fn read_as_role(
        self: &Arc<Self>,
        role: &RoleArn,
        plan: &ProtectedDelivery,
        now: i64,
    ) -> Result<DeliveredPossession, E> {
        self.role_client(role, plan)?.fetch(now).await
    }
    /// The verifier payload, under the same role check.
    pub(in crate::controller_keys::worker_auth) async fn read_verifier_as_role(
        self: &Arc<Self>,
        role: &RoleArn,
        plan: &ProtectedDelivery,
        now: i64,
    ) -> Result<zeroize::Zeroizing<String>, E> {
        self.role_client(role, plan)?.fetch_payload(now).await
    }
    fn role_client(
        self: &Arc<Self>,
        role: &RoleArn,
        plan: &ProtectedDelivery,
    ) -> Result<SecretSdk, E> {
        SecretSdk::with_http(
            plan,
            aws_credential_types::Credentials::new(
                format!("{ACCESS_KEY_PREFIX}simulated-task"),
                "offline-simulated-task-secret",
                None,
                None,
                "offline-simulated-task-role",
            ),
            self.secrets(plan, Some(role.clone())),
        )
    }
    fn ecs(&self, target: &str, b: &Value) -> Result<Value, E> {
        let mut s = self.state();
        let text = |name: &str| b.get(name).and_then(Value::as_str).ok_or(E::InvalidInput);
        match target {
            "DescribeTaskDefinition" => {
                let w = s
                    .definitions
                    .get(text("taskDefinition")?)
                    .ok_or(E::TaskDefinitionMismatch)?;
                Ok(json!({"taskDefinition":definition(w)}))
            }
            "RunTask" => {
                let w = s
                    .definitions
                    .get(text("taskDefinition")?)
                    .ok_or(E::TaskDefinitionMismatch)?
                    .clone();
                let network = &b["networkConfiguration"]["awsvpcConfiguration"];
                if text("cluster")? != w.cluster.as_str()
                    || b["count"] != 1
                    || text("launchType")? != "FARGATE"
                    || text("platformVersion")? != w.platform_version
                    || network["assignPublicIp"] != "DISABLED"
                    || network["subnets"] != json!(w.subnets)
                    || network["securityGroups"] != json!(w.security_groups)
                    || b.get("overrides").is_some()
                {
                    return Err(E::IsolationMismatch);
                }
                let token = text("clientToken")?.to_owned();
                let started_by = text("startedBy")?.to_owned();
                let digest = super::super::hex(&Sha256::digest(b.to_string().as_bytes()));
                let arn = format!(
                    "arn:aws:ecs:{REGION}:{ACCOUNT}:task/offline/{}",
                    &super::super::hex(&Sha256::digest(token.as_bytes()))[..32]
                );
                let task = s.tasks.entry(token).or_insert(Task {
                    arn,
                    started_by,
                    digest: digest.clone(),
                    workload: w,
                    running: true,
                });
                // Same token with changed parameters is a provider error.
                if task.digest != digest {
                    return Err(E::Conflict);
                }
                Ok(json!({"tasks":[record(task)],"failures":[]}))
            }
            "DescribeTasks" => {
                let wanted = b["tasks"].as_array().ok_or(E::InvalidInput)?;
                let mut tasks = Vec::new();
                let mut failures = Vec::new();
                for arn in wanted.iter().filter_map(Value::as_str) {
                    match s.tasks.values().find(|t| t.arn == arn) {
                        Some(t) => tasks.push(record(t)),
                        None => failures.push(json!({"arn":arn,"reason":"MISSING"})),
                    }
                }
                Ok(json!({"tasks":tasks,"failures":failures}))
            }
            "ListTasks" => {
                let started_by = text("startedBy")?;
                let arns: Vec<_> = s
                    .tasks
                    .values()
                    .filter(|t| t.started_by == started_by)
                    .map(|t| t.arn.clone())
                    .collect();
                Ok(json!({"taskArns":arns}))
            }
            "StopTask" => {
                let arn = text("task")?.to_owned();
                let task = s
                    .tasks
                    .values_mut()
                    .find(|t| t.arn == arn)
                    .ok_or(E::UnknownExecution)?;
                task.running = false;
                Ok(json!({"task":record(task)}))
            }
            _ => Err(E::LiveLaunchDisabled),
        }
    }
    fn secrets_manager(
        &self,
        target: &str,
        b: &Value,
        plan: &ProtectedDelivery,
        role: Option<&RoleArn>,
    ) -> Result<Value, E> {
        let mut s = self.state();
        let arn = plan.secret.as_str();
        let name = "offline/bootstrap";
        let controller = role.is_none();
        match target {
            "DescribeSecret" if controller => {
                let versions: serde_json::Map<_, _> = s
                    .secrets
                    .get(arn)
                    .into_iter()
                    .flat_map(|v| v.keys())
                    .map(|v| (v.clone(), json!(["AWSPREVIOUS"])))
                    .collect();
                Ok(
                    json!({"ARN":arn,"Name":name,"RotationEnabled":false,"VersionIdsToStages":versions}),
                )
            }
            "ValidateResourcePolicy" if controller => {
                Ok(json!({"PolicyValidationPassed":true,"ValidationErrors":[]}))
            }
            "PutResourcePolicy" if controller => {
                let policy: Value =
                    serde_json::from_str(b["ResourcePolicy"].as_str().ok_or(E::InvalidInput)?)
                        .map_err(|_| E::InvalidInput)?;
                plan.check_policies(&policy, &plan.task_identity_policy()?)?;
                s.policies.insert(arn.into(), policy);
                Ok(json!({"ARN":arn,"Name":name}))
            }
            "GetResourcePolicy" if controller => {
                let policy = s.policies.get(arn).ok_or(E::SecureDeliveryUnverified)?;
                Ok(json!({"ARN":arn,"Name":name,"ResourcePolicy":policy.to_string()}))
            }
            "PutSecretValue" if controller => {
                // No value may exist before the restrictive policy does.
                if s.policies.get(arn) != Some(&plan.resource_policy()?) {
                    return Err(E::SecureDeliveryUnverified);
                }
                let value = b["SecretString"].as_str().ok_or(E::InvalidInput)?;
                let stored = s
                    .secrets
                    .entry(arn.into())
                    .or_default()
                    .entry(plan.version_id.clone())
                    .or_insert_with(|| zeroize::Zeroizing::new(value.as_bytes().to_vec()));
                if stored.as_slice() != value.as_bytes() {
                    return Err(E::Conflict);
                }
                Ok(json!({"ARN":arn,"Name":name,"VersionId":plan.version_id}))
            }
            "GetSecretValue" => {
                if role != Some(plan.task_role())
                    || s.policies.get(arn) != Some(&plan.resource_policy()?)
                {
                    return Err(E::UnverifiedControllerAuthority);
                }
                let value = s
                    .secrets
                    .get(arn)
                    .and_then(|v| v.get(&plan.version_id))
                    .ok_or(E::UnknownExecution)?;
                Ok(
                    json!({"ARN":arn,"Name":name,"VersionId":plan.version_id,"SecretString":std::str::from_utf8(value).map_err(|_| E::Integrity)?}),
                )
            }
            _ => Err(E::LiveLaunchDisabled),
        }
    }
}
fn record(t: &Task) -> Value {
    let w = &t.workload;
    let status = if t.running { "RUNNING" } else { "STOPPED" };
    json!({"taskArn":t.arn,"clusterArn":w.cluster,"taskDefinitionArn":w.task_definition,"startedBy":t.started_by,"launchType":"FARGATE","platformFamily":"Linux","platformVersion":w.platform_version,"cpu":w.cpu_units.to_string(),"memory":w.memory_mib.to_string(),"desiredStatus":status,"lastStatus":status,"enableExecuteCommand":false,"overrides":{"containerOverrides":[{"name":w.container}],"inferenceAcceleratorOverrides":[]},"containers":[{"name":w.container,"image":w.image,"imageDigest":w.image_digest,"lastStatus":status}],"attachments":[{"type":"ElasticNetworkInterface","status":"ATTACHED","details":[{"name":"subnetId","value":w.subnets[0]},{"name":"networkInterfaceId","value":"eni-00000000000000000"}]}]})
}
fn definition(w: &FargateWorkload) -> Value {
    let mut d = json!({"taskDefinitionArn":w.task_definition,"status":"ACTIVE","networkMode":"awsvpc","requiresCompatibilities":["FARGATE"],"cpu":w.cpu_units.to_string(),"memory":w.memory_mib.to_string(),"taskRoleArn":w.task_role,"executionRoleArn":w.execution_role,"runtimePlatform":{"operatingSystemFamily":"LINUX","cpuArchitecture":w.architecture},"containerDefinitions":[{"name":w.container,"image":w.image,"user":w.user,"command":w.command,"readonlyRootFilesystem":true,"privileged":false,"essential":true}]});
    // The one writable workspace and dropped capabilities that the verifier
    // correlation requires.
    if w.container == VERIFIER_CONTAINER {
        d["volumes"] = json!([{"name":"verifier-work","host":{}}]);
        d["containerDefinitions"][0]["mountPoints"] =
            json!([{"sourceVolume":"verifier-work","containerPath":"/workspace","readOnly":false}]);
        d["containerDefinitions"][0]["linuxParameters"] =
            json!({"initProcessEnabled":true,"capabilities":{"drop":["ALL"]}});
    }
    d
}
#[derive(Clone)]
struct Connector {
    world: Arc<OfflineAws>,
    secret: Option<Arc<(ProtectedDelivery, Option<RoleArn>)>>,
}
impl std::fmt::Debug for Connector {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("OfflineAwsConnector([redacted])")
    }
}
impl Connector {
    fn answer(&self, request: &http::Request<SdkBody>) -> Result<(&'static str, Vec<u8>), E> {
        let header = |name: &str| request.headers().get(name).and_then(|v| v.to_str().ok());
        // Only simulated keys: a real access key is never signed-for or accepted.
        if !header("authorization").is_some_and(|a| {
            a.starts_with(&format!("AWS4-HMAC-SHA256 Credential={ACCESS_KEY_PREFIX}"))
        }) {
            return Err(E::UnverifiedControllerAuthority);
        }
        let body = request.body().bytes().ok_or(E::InvalidInput)?;
        let Some(target) = header("x-amz-target") else {
            let form: BTreeMap<_, _> = url::form_urlencoded::parse(body).collect();
            if self.secret.is_some()
                || form.get("Action").map(|v| v.as_ref()) != Some("GetCallerIdentity")
            {
                return Err(E::LiveLaunchDisabled);
            }
            return Ok((
                "text/xml",
                format!("<GetCallerIdentityResponse xmlns=\"https://sts.amazonaws.com/doc/2011-06-15/\"><GetCallerIdentityResult><Account>{ACCOUNT}</Account><Arn>arn:aws:sts::{ACCOUNT}:assumed-role/offline-controller/offline-session</Arn><UserId>{ROLE_ID}:offline-session</UserId></GetCallerIdentityResult><ResponseMetadata><RequestId>offline</RequestId></ResponseMetadata></GetCallerIdentityResponse>").into_bytes(),
            ));
        };
        let value: Value = serde_json::from_slice(body).map_err(|_| E::InvalidInput)?;
        let reply = match (
            &self.secret,
            target.strip_prefix("AmazonEC2ContainerServiceV20141113."),
            target.strip_prefix("secretsmanager."),
        ) {
            (None, Some(op), None) => self.world.ecs(op, &value)?,
            (Some(scope), None, Some(op)) => {
                super::secrets_sdk::check_request(&scope.0, request)?;
                self.world
                    .secrets_manager(op, &value, &scope.0, scope.1.as_ref())?
            }
            _ => return Err(E::LiveLaunchDisabled),
        };
        Ok(("application/x-amz-json-1.1", reply.to_string().into_bytes()))
    }
}
impl HttpConnector for Connector {
    fn call(&self, request: HttpRequest) -> HttpConnectorFuture {
        let c = self.clone();
        HttpConnectorFuture::new(async move {
            let refused = |e: E| ConnectorError::user(Box::new(e));
            let request = request
                .try_into_http1x()
                .map_err(|_| refused(E::InvalidInput))?;
            let (kind, body) = c.answer(&request).map_err(refused)?;
            // The reply may carry protected delivery material.
            let body = crate::controller_keys::worker_auth::https::tls::SecretBytes(
                zeroize::Zeroizing::new(body),
            );
            let response = http::Response::builder()
                .status(200)
                .header("content-type", kind)
                .body(SdkBody::from(axum::body::Bytes::from_owner(body)))
                .map_err(|_| refused(E::Integrity))?;
            HttpResponse::try_from(response).map_err(|_| refused(E::Integrity))
        })
    }
}

/// Simulated role exclusivity. The Broker use, resource policy, encryption and
/// challenge state around it are production code.
pub(super) struct OfflineDistribution {
    identity: Arc<FargateIdentity>,
    world: Arc<OfflineAws>,
}
impl OfflineDistribution {
    pub(super) fn new(identity: Arc<FargateIdentity>, world: Arc<OfflineAws>) -> Self {
        Self { identity, world }
    }
}
impl RestrictedDistribution for OfflineDistribution {
    fn current(&self, p: &ProtectedDelivery, _: i64) -> Result<(), E> {
        let e = &p.execution;
        let task = &e.binding.task;
        let purpose = Purpose::of(&e.account_ref, &task.task_id)?;
        self.world.known(task, purpose, &e.workload)?;
        if p.secret != purpose_secret(task, purpose)? {
            return Err(E::SecureDeliveryUnverified);
        }
        Ok(())
    }
    fn verify<'a>(
        &'a self,
        p: &'a ProtectedDelivery,
        now: i64,
    ) -> AwsFuture<'a, DeliveryVerification> {
        Box::pin(async move {
            p.validate()?;
            self.current(p, now)?;
            DeliveryVerification::offline(p, now)
        })
    }
    fn publish<'a>(
        &'a self,
        p: &'a ProtectedDelivery,
        material: &'a DeliveredPossession,
    ) -> AwsFuture<'a, ()> {
        Box::pin(async move {
            broker_publish(self, &self.identity, p, material, |credentials| {
                SecretSdk::with_http(p, credentials, self.world.secrets(p, None))
            })
            .await
        })
    }
    fn publish_verifier<'a>(
        &'a self,
        p: &'a ProtectedDelivery,
        body: zeroize::Zeroizing<String>,
    ) -> AwsFuture<'a, ()> {
        Box::pin(async move {
            broker_publish_verifier(self, &self.identity, p, body, |credentials| {
                SecretSdk::with_http(p, credentials, self.world.secrets(p, None))
            })
            .await
        })
    }
}
pub(in crate::controller_keys::worker_auth) fn bootstrap(
    identity: Arc<FargateIdentity>,
    world: Arc<OfflineAws>,
    controller: super::super::https::tls::CertificatePin,
) -> Arc<SecureFargateBootstrap> {
    SecureFargateBootstrap::open_offline(
        identity.clone(),
        Arc::new(OfflineDistribution::new(identity, world)),
        controller,
    )
}
impl FargateIdentity {
    /// The reviewed Owner-consent/Broker composition over the simulator transport.
    pub(in crate::controller_keys::worker_auth) async fn open_offline(
        b: &ControllerBootstrap,
        policy: Arc<dyn SchedulerPolicy>,
        world: &Arc<OfflineAws>,
    ) -> Result<Arc<Self>, E> {
        let mut guard = super::super::WorkerSecurity::open(b)
            .await
            .map_err(super::store::auth_error)?;
        guard.policy = policy;
        let mut authority =
            super::trusted::ReviewedInfrastructure::new(b, guard.clock.clone()).await?;
        authority.http = Some(world.http());
        Ok(Arc::new(Self {
            guard,
            authority: Arc::new(authority),
            #[cfg(test)]
            hook: Box::new(|_| Ok(())),
        }))
    }
    /// Fresh short-lived controller check for the currently consented account.
    pub(in crate::controller_keys::worker_auth) async fn offline_check(
        &self,
        project: &ProjectId,
        account: &EvidenceRef,
    ) -> Result<AccountEnrollment, E> {
        let mut tx = self.guard.store.pool.begin().await?;
        let approved =
            consent::current(&mut tx, &self.guard.key, project, account, self.now()?).await?;
        tx.commit().await?;
        let request = RequestId::new(format!(
            "offline-check-{}",
            super::super::new_id().map_err(super::store::auth_error)?
        ))
        .map_err(|_| E::InvalidInput)?;
        self.verify_account(&approved.enrollment, &request).await?;
        Ok(approved.enrollment)
    }
    /// Enrolls newly consented simulated accounts and returns the usable ones.
    /// Anything that is not the exact simulated workload is left alone.
    pub(in crate::controller_keys::worker_auth) async fn offline_accounts(
        &self,
    ) -> Result<BTreeMap<(ProjectId, String), i64>, E> {
        let rows = sqlx::query(
            "SELECT project_id,account_ref FROM aws_account_consent_heads ORDER BY project_id,account_ref LIMIT 256",
        )
        .fetch_all(&self.guard.store.pool)
        .await?;
        let mut usable = BTreeMap::new();
        for row in rows {
            let project = ProjectId::new(row.try_get::<String, _>("project_id")?)
                .map_err(|_| E::Integrity)?;
            let account = EvidenceRef::new(row.try_get::<String, _>("account_ref")?)
                .map_err(|_| E::Integrity)?;
            let Some((purpose, task)) = Purpose::parse(account.as_str()) else {
                continue;
            };
            let mut tx = self.guard.store.pool.begin().await?;
            let Ok(approved) =
                consent::current(&mut tx, &self.guard.key, &project, &account, self.now()?).await
            else {
                continue;
            };
            let enrolled = self.account_optional(&mut tx, &project, &account).await?;
            tx.commit().await?;
            let r = approved.enrollment;
            if workload_of(&project, &task, purpose).ok().as_ref() != Some(&r.workload) {
                continue;
            }
            let current = enrolled
                .as_ref()
                .is_some_and(|a| a.version == r.expected_version + 1 && !a.revoked);
            // One unusable account must not close the others.
            if !current
                && (self.offline_check(&project, &account).await.is_err()
                    || self.enroll_account(&r).await.is_err())
            {
                continue;
            }
            usable.insert((project, account.as_str().to_owned()), r.valid_until);
        }
        Ok(usable)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controller_keys::worker_auth::aws_fargate::fixture;
    fn expected(task: &str) -> ExpectedExecution {
        let mut e = fixture::expected(task);
        e.workload = workload(&e.binding.task.plan.project_id, &e.binding.task.task_id).unwrap();
        e.task = TaskArn::parse(&format!(
            "arn:aws:ecs:{REGION}:{ACCOUNT}:task/offline/{}",
            "a".repeat(32)
        ))
        .unwrap();
        e
    }
    fn plan(task: &str) -> ProtectedDelivery {
        let execution = expected(task);
        ProtectedDelivery {
            format: 1,
            secret: purpose_secret(&execution.binding.task, Purpose::Worker).unwrap(),
            version_id: "a".repeat(32),
            expires_at: execution.authorized_at + 90,
            execution,
        }
    }
    fn run(w: &FargateWorkload) -> Value {
        json!({"cluster":w.cluster,"taskDefinition":w.task_definition,"count":1,"launchType":"FARGATE","platformVersion":w.platform_version,"clientToken":"t".repeat(64),"startedBy":"rv-offline","networkConfiguration":{"awsvpcConfiguration":{"assignPublicIp":"DISABLED","subnets":w.subnets,"securityGroups":w.security_groups}}})
    }
    fn request(key: &str, target: &str, body: &Value) -> http::Request<SdkBody> {
        http::Request::builder()
            .method("POST")
            .uri("https://ecs.offline-region-1.amazonaws.com/")
            .header(
                "authorization",
                format!("AWS4-HMAC-SHA256 Credential={key}/20270101/x"),
            )
            .header("x-amz-target", target)
            .body(SdkBody::from(body.to_string()))
            .unwrap()
    }
    #[test]
    fn simulator_accepts_only_simulated_keys_and_registered_exact_launches() {
        let world = Arc::new(OfflineAws::default());
        let e = expected("task-a");
        let body = run(&e.workload);
        let c = Connector {
            world: world.clone(),
            secret: None,
        };
        let target = "AmazonEC2ContainerServiceV20141113.RunTask";
        // Unregistered definition, real-looking key, and other services.
        assert!(c.answer(&request("offline-k", target, &body)).is_err());
        world.register(&e.binding.task, Purpose::Worker).unwrap();
        assert!(
            c.answer(&request("AKIAIOSFODNN7EXAMPLE", target, &body))
                .is_err()
        );
        for other in [
            "AmazonEC2ContainerServiceV20141113.RegisterTaskDefinition",
            "secretsmanager.GetSecretValue",
        ] {
            assert!(c.answer(&request("offline-k", other, &body)).is_err());
        }
        assert!(world.state().tasks.is_empty());
        for (path, value) in [
            ("/count", json!(2)),
            ("/platformVersion", json!("LATEST")),
            (
                "/networkConfiguration/awsvpcConfiguration/assignPublicIp",
                json!("ENABLED"),
            ),
            (
                "/networkConfiguration/awsvpcConfiguration/subnets",
                json!(["subnet-0123456789abcdef0"]),
            ),
        ] {
            let mut changed = body.clone();
            *changed.pointer_mut(path).unwrap() = value;
            assert!(
                c.answer(&request("offline-k", target, &changed)).is_err(),
                "{path}"
            );
        }
        let mut overridden = body.clone();
        overridden["overrides"] = json!({"taskRoleArn":"x"});
        assert!(
            c.answer(&request("offline-k", target, &overridden))
                .is_err()
        );
        assert!(world.state().tasks.is_empty());
        // Idempotent replay launches once; a changed replay is refused.
        assert!(c.answer(&request("offline-k", target, &body)).is_ok());
        assert!(c.answer(&request("offline-k", target, &body)).is_ok());
        let mut changed = body.clone();
        changed["startedBy"] = json!("rv-other");
        assert!(c.answer(&request("offline-k", target, &changed)).is_err());
        assert_eq!(world.state().tasks.len(), 1);
    }
    #[test]
    fn only_the_exact_simulated_workload_is_known() {
        let world = OfflineAws::default();
        let e = expected("task-a");
        assert!(
            world
                .known(&e.binding.task, Purpose::Worker, &e.workload)
                .is_ok()
        );
        // Another task's role, and the protocol fixture's real-looking account.
        assert!(
            world
                .known(
                    &e.binding.task,
                    Purpose::Worker,
                    &expected("task-b").workload
                )
                .is_err()
        );
        assert!(
            world
                .known(
                    &e.binding.task,
                    Purpose::Worker,
                    &fixture::expected("task-a").workload
                )
                .is_err()
        );
        let mut other = e.binding.task.clone();
        other.plan.project_id = ProjectId::new("another-project").unwrap();
        assert!(world.known(&other, Purpose::Worker, &e.workload).is_err());
    }
    #[test]
    fn only_the_retried_task_has_a_retry_scope_and_it_is_its_own() {
        let e = expected("task-c");
        let task = &e.binding.task;
        let retry = purpose_workload(task, Purpose::Retry).unwrap();
        assert_ne!(e.workload.task_role, retry.task_role);
        assert_ne!(e.workload.task_definition, retry.task_definition);
        assert_ne!(
            purpose_secret(task, Purpose::Worker).unwrap(),
            purpose_secret(task, Purpose::Retry).unwrap()
        );
        let world = OfflineAws::default();
        assert!(world.known(task, Purpose::Retry, &retry).is_ok());
        assert!(world.known(task, Purpose::Retry, &e.workload).is_err());
        assert!(world.known(task, Purpose::Worker, &retry).is_err());
        let purpose = |s: &str| Purpose::of(&EvidenceRef::new(s).unwrap(), &task.task_id).ok();
        assert_eq!(purpose("offline-aws-task-c"), Some(Purpose::Worker));
        assert_eq!(purpose("offline-retry-task-c"), Some(Purpose::Retry));
        assert_eq!(purpose("offline-verifier-task-c"), Some(Purpose::Verifier));
        for other in ["offline-retry-task-a", "offline-aws-task-a", "other-task-c"] {
            assert_eq!(purpose(other), None, "{other}");
        }
        // The kernel never retries a coding leaf, so it has no second enrollment.
        for task in ["task-a", "task-b"] {
            let task = TaskId::new(task).unwrap();
            assert!(retry_account_ref(&task).is_err());
            assert!(retry_enrollment(&e.binding.task.plan.project_id, &task, 1, 100).is_err());
            assert!(
                Purpose::of(&EvidenceRef::new("offline-retry-task-a").unwrap(), &task).is_err()
            );
        }
    }
    #[test]
    fn a_verifier_has_its_own_scope_and_shares_one_reservation() {
        let e = expected("task-a");
        let task = &e.binding.task;
        let (worker, verifier) = (
            &e.workload,
            purpose_workload(task, Purpose::Verifier).unwrap(),
        );
        assert_ne!(worker.task_role, verifier.task_role);
        assert_ne!(worker.execution_role, verifier.execution_role);
        assert_ne!(worker.task_definition, verifier.task_definition);
        assert_ne!(worker.image, verifier.image);
        assert_ne!(
            purpose_secret(task, Purpose::Worker).unwrap(),
            purpose_secret(task, Purpose::Verifier).unwrap()
        );
        // Neither purpose accepts the other's workload.
        let world = OfflineAws::default();
        assert!(world.known(task, Purpose::Verifier, &verifier).is_ok());
        assert!(world.known(task, Purpose::Verifier, worker).is_err());
        assert!(world.known(task, Purpose::Worker, &verifier).is_err());
        // A task without a verification policy has no verifier.
        let other = TaskId::new("task-c").unwrap();
        assert!(verifier_workload(&task.plan.project_id, &other).is_err());
        // Other executables would not be the enrolled command.
        assert!(verifier.command[4].len() == 64 && verifier.command[2] != verifier.command[4]);
        let reserved = crate::offline::attempt_maximum();
        let bound = |verifier: bool, w: &FargateWorkload| {
            exposure(reserved, verifier, 10)
                .unwrap()
                .upper_bound(w, 10)
                .unwrap()
        };
        let (a, b) = (bound(false, worker), bound(true, &verifier));
        for (worker, verifier, total) in [
            (a.ai_api, b.ai_api, reserved.ai_api),
            (a.compute, b.compute, reserved.compute),
            (a.storage, b.storage, reserved.storage),
            (a.transfer, b.transfer, reserved.transfer),
        ] {
            assert_eq!(worker.checked_add(verifier).unwrap(), total);
        }
        // A reservation that cannot hold both executions is refused.
        let mut small = reserved;
        small.compute = Money::new(0, reserved.compute.currency()).unwrap();
        assert!(exposure(small, false, 10).is_err());
    }
    #[tokio::test]
    async fn secret_is_readable_only_by_its_exact_role_after_the_policy() {
        let world = Arc::new(OfflineAws::default());
        let p = plan("task-a");
        let controller = SecretSdk::with_http(
            &p,
            aws_credential_types::Credentials::new("offline-k", "s", None, None, "t"),
            world.secrets(&p, None),
        )
        .unwrap();
        // A value cannot precede its restrictive policy.
        let put = json!({"SecretId":p.secret,"ClientRequestToken":p.version_id,"SecretString":"v"});
        assert!(
            world
                .secrets_manager("PutSecretValue", &put, &p, None)
                .is_err()
        );
        controller
            .publish_payload(
                zeroize::Zeroizing::new("offline-payload".into()),
                std::slice::from_ref(&p.version_id),
            )
            .await
            .unwrap();
        let read = |role: RoleArn, plan: ProtectedDelivery| {
            let world = world.clone();
            async move {
                SecretSdk::with_http(
                    &plan,
                    aws_credential_types::Credentials::new("offline-k", "s", None, None, "t"),
                    world.secrets(&plan, Some(role)),
                )
                .unwrap()
                .fetch_payload(plan.execution.authorized_at)
                .await
            }
        };
        assert_eq!(
            read(p.task_role().clone(), p.clone())
                .await
                .unwrap()
                .as_str(),
            "offline-payload"
        );
        // Another task's role, the execution role, and another version.
        assert!(
            read(plan("task-b").task_role().clone(), p.clone())
                .await
                .is_err()
        );
        assert!(
            read(p.execution.workload.execution_role.clone(), p.clone())
                .await
                .is_err()
        );
        let mut version = p.clone();
        version.version_id = "b".repeat(32);
        assert!(read(p.task_role().clone(), version).await.is_err());
        // A task role can never write.
        assert!(
            world
                .secrets_manager("PutSecretValue", &put, &p, Some(p.task_role()))
                .is_err()
        );
    }
}
