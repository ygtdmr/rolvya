//! Option A of `docs/operations/aws-worker-trial.md`: the limits of one trial with real
//! worker programs at AWS. This is test code. It is not part of any built program, and
//! nothing here runs at AWS unless someone starts the ignored live test by hand.
//!
//! The approval names everything before the start: project, cluster, controller role,
//! permission limit, both images and the end. Every AWS request of the trial passes one
//! guard, which compares it with the approval and counts the launches. After the first
//! unclear launch or a failed check the trial only stops and removes.
//!
//! The guard limits this program. It does not prove that nobody else in the account could
//! read a secret: administrators of the account can.
use super::{
    super::secure::{
        AwsFuture, DeliveryVerification, RestrictedDistribution, broker_publish,
        broker_publish_verifier,
    },
    *,
};
use aws_smithy_runtime_api::client::{
    http::{
        HttpConnector, HttpConnectorFuture, SharedHttpClient, SharedHttpConnector, http_client_fn,
    },
    orchestrator::{HttpRequest, HttpResponse},
    result::ConnectorError,
};
use aws_smithy_types::body::SdkBody;
use rolvya_domain::ids::ProjectId;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Mutex,
};

pub mod cloud;
mod tests;

pub const LAUNCHES: usize = 4;
pub const RUNNING: usize = 2;
/// The whole trial, and one task of it.
pub const TRIAL_SECONDS: i64 = 3600;
pub const TASK_SECONDS: u32 = 600;
const MAX_REQUEST: usize = 64 * 1024;
const SECRETS: &str = "rolvya/attempt/";

/// One of the two programs that may run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    /// Image reference with its digest.
    pub image: String,
    /// Role with which ECS itself starts the container.
    pub execution_role: RoleArn,
}
/// What the Owner approved for this trial. It cannot be changed after the start.
#[derive(Debug, Clone)]
pub struct Approval {
    pub project: ProjectId,
    pub cluster: ClusterArn,
    pub controller_role: RoleArn,
    pub boundary: PolicyArn,
    pub coding: Program,
    pub verifier: Program,
    pub subnets: Vec<String>,
    pub security_groups: Vec<String>,
    /// Nothing is created or started from this time on.
    pub until: i64,
}
struct Launch {
    token: String,
    /// Unknown until AWS has named exactly one task.
    task: Option<String>,
    stopped: bool,
    /// AWS refused it as a whole, so nothing runs and the same request may come again.
    refused: bool,
}
#[derive(Default)]
struct State {
    launches: Vec<Launch>,
    definitions: BTreeSet<String>,
    /// Secret, role and task whose reading permission was read back at AWS.
    confirmed: BTreeSet<(String, String, String)>,
    halted: Option<E>,
    refused: Vec<(String, E)>,
    /// Stopped tasks with their program and its exit code, if AWS gave one.
    exits: BTreeMap<String, (&'static str, Option<u64>)>,
}
pub struct Trial {
    approval: Approval,
    clock: Arc<dyn Clock>,
    aws: SharedHttpConnector,
    state: Mutex<State>,
}
impl Trial {
    pub fn new(
        approval: Approval,
        clock: Arc<dyn Clock>,
        aws: SharedHttpConnector,
    ) -> Result<Arc<Self>, E> {
        let now = clock.now().map_err(|_| E::ExpiredEvidence)?;
        let cluster = &approval.cluster;
        if approval.until <= now || approval.until > now + TRIAL_SECONDS {
            return Err(E::ExpiredEvidence);
        }
        if cluster.partition().id() != "aws"
            || [
                approval.controller_role.account(),
                approval.coding.execution_role.account(),
                approval.verifier.execution_role.account(),
                approval.boundary.account(),
            ]
            .iter()
            .any(|a| *a != cluster.account())
            || approval.coding.image == approval.verifier.image
            || approval.coding.execution_role == approval.verifier.execution_role
            || !pinned(&approval.coding.image)
            || !pinned(&approval.verifier.image)
        {
            return Err(E::ScopeMismatch);
        }
        Ok(Arc::new(Self {
            approval,
            clock,
            aws,
            state: Mutex::default(),
        }))
    }
    pub fn http(self: &Arc<Self>) -> SharedHttpClient {
        let connector = SharedHttpConnector::new(Guard(self.clone()));
        http_client_fn(move |_, _| connector.clone())
    }
    /// From now on the trial only reads, stops and removes.
    pub fn halt(&self, why: E) {
        self.state.lock().unwrap().halted.get_or_insert(why);
    }
    pub fn halted(&self) -> Option<E> {
        self.state.lock().unwrap().halted
    }
    pub fn launched(&self) -> usize {
        self.state.lock().unwrap().launches.len()
    }
    /// Program and exit code of every task that was seen stopped.
    pub fn exits(&self) -> Vec<(&'static str, Option<u64>)> {
        self.state.lock().unwrap().exits.values().copied().collect()
    }
    /// Requests that the guard did not send, by operation.
    pub fn refused(&self) -> Vec<(String, E)> {
        self.state.lock().unwrap().refused.clone()
    }
    fn open(&self, s: &State) -> Result<(), E> {
        if s.halted.is_some() {
            return Err(E::Revoked);
        }
        let now = self.clock.now().map_err(|_| E::ExpiredEvidence)?;
        if now >= self.approval.until {
            return Err(E::ExpiredEvidence);
        }
        Ok(())
    }
    /// Whether something new may still be prepared, launched or authorized.
    pub(super) fn running(&self) -> Result<(), E> {
        self.open(&self.state.lock().unwrap())
    }
    /// Whether a launch belongs to this trial. It stays so after the end, because a started
    /// task must still be stopped then.
    pub(super) fn current(&self, r: &LaunchRequest) -> Result<(), E> {
        let (a, w) = (&self.approval, &r.workload);
        let program = match r.verifier {
            Some(_) => &a.verifier,
            None => &a.coding,
        };
        if r.binding.task.plan.project_id != a.project
            || w.cluster != a.cluster
            || w.controller_role != a.controller_role
            || w.execution_role != program.execution_role
            || w.image != program.image
            || w.subnets != a.subnets
            || w.security_groups != a.security_groups
            || w.attempt_resources.as_ref().map(|l| &l.boundary) != Some(&a.boundary)
        {
            return Err(E::ScopeMismatch);
        }
        if (w.cpu_units, w.memory_mib, w.ephemeral_gib) != (1024, 2048, 20)
            || w.runtime_seconds > TASK_SECONDS
        {
            return Err(E::ResourceLimit);
        }
        Ok(())
    }
    /// Decides about one request before it is sent. Everything unknown is refused.
    fn admit(&self, request: &http::Request<SdkBody>) -> Result<Operation, E> {
        let url = url::Url::parse(&request.uri().to_string()).map_err(|_| E::InvalidInput)?;
        let body = request.body().bytes().ok_or(E::InvalidInput)?;
        if url.scheme() != "https"
            || url.path() != "/"
            || url.query().is_some()
            || url.port().is_some()
            || !url.username().is_empty()
            || url.password().is_some()
            || request.method() != http::Method::POST
            || body.len() > MAX_REQUEST
        {
            return Err(E::InvalidInput);
        }
        let region = self.approval.cluster.region();
        let host = url.host_str().ok_or(E::InvalidInput)?;
        let target = request.headers().get("x-amz-target");
        let target = target.and_then(|t| t.to_str().ok());
        let form = || -> BTreeMap<String, String> {
            url::form_urlencoded::parse(body).into_owned().collect()
        };
        let json =
            || -> Result<Value, E> { serde_json::from_slice(body).map_err(|_| E::InvalidInput) };
        match (host, target) {
            ("iam.amazonaws.com", None) => self.iam(&form()),
            (h, None) if h == format!("sts.{region}.amazonaws.com") => {
                let f = form();
                if f.get("Action").map(String::as_str) != Some("GetCallerIdentity") || f.len() != 2
                {
                    return Err(E::LiveLaunchDisabled);
                }
                Ok(Operation::Other)
            }
            (h, Some(t)) if h == format!("ecs.{region}.amazonaws.com") => {
                let t = t.strip_prefix("AmazonEC2ContainerServiceV20141113.");
                self.ecs(t.ok_or(E::LiveLaunchDisabled)?, &json()?)
            }
            (h, Some(t)) if h == format!("secretsmanager.{region}.amazonaws.com") => {
                let t = t.strip_prefix("secretsmanager.");
                self.secrets(t.ok_or(E::LiveLaunchDisabled)?, &json()?)
            }
            _ => Err(E::ScopeMismatch),
        }
    }
    fn iam(&self, f: &BTreeMap<String, String>) -> Result<Operation, E> {
        let text = |k: &str| f.get(k).map(String::as_str).unwrap_or("");
        if !own_name(text("RoleName")) {
            return Err(E::ScopeMismatch);
        }
        match text("Action") {
            "GetRole"
            | "GetRolePolicy"
            | "ListRolePolicies"
            | "ListAttachedRolePolicies"
            | "DeleteRolePolicy"
            | "DeleteRole" => {}
            "PutRolePolicy" => self.open(&self.state.lock().unwrap())?,
            "CreateRole" => {
                self.open(&self.state.lock().unwrap())?;
                if text("Path") != "/rolvya/attempt/"
                    || text("PermissionsBoundary") != self.approval.boundary.as_str()
                {
                    return Err(E::RoleMismatch);
                }
                // The operator tool notes each name before it exists. So it can remove
                // everything of this attempt even when this program breaks off.
                println!("{}", json!({"attempt":text("RoleName")}));
            }
            _ => return Err(E::LiveLaunchDisabled),
        }
        Ok(Operation::Other)
    }
    fn secrets(&self, operation: &str, b: &Value) -> Result<Operation, E> {
        let (region, account) = (
            self.approval.cluster.region(),
            self.approval.cluster.account(),
        );
        let arn = format!(
            "arn:aws:secretsmanager:{region}:{}:secret:{SECRETS}",
            account.as_str()
        );
        let own = |v: &Value| {
            v.as_str()
                .is_some_and(|s| s.starts_with(SECRETS) || s.starts_with(&arn))
        };
        match operation {
            "DescribeSecret" | "GetResourcePolicy" | "DeleteSecret" if own(&b["SecretId"]) => {}
            "ValidateResourcePolicy" | "PutResourcePolicy" | "PutSecretValue"
                if own(&b["SecretId"]) =>
            {
                self.open(&self.state.lock().unwrap())?;
                if operation == "PutResourcePolicy" && b["BlockPublicPolicy"] != true {
                    return Err(E::SecureDeliveryUnverified);
                }
            }
            "CreateSecret" if own(&b["Name"]) => {
                self.open(&self.state.lock().unwrap())?;
                if b.get("SecretString").is_some() || b.get("SecretBinary").is_some() {
                    return Err(E::SecureDeliveryUnverified);
                }
            }
            "DescribeSecret"
            | "GetResourcePolicy"
            | "DeleteSecret"
            | "ValidateResourcePolicy"
            | "PutResourcePolicy"
            | "PutSecretValue"
            | "CreateSecret" => return Err(E::ScopeMismatch),
            // In particular the trial never reads a secret's value.
            _ => return Err(E::LiveLaunchDisabled),
        }
        Ok(Operation::Other)
    }
    fn ecs(&self, operation: &str, b: &Value) -> Result<Operation, E> {
        let a = &self.approval;
        let own_definition = |v: &Value| {
            v.as_str()
                .and_then(|s| TaskDefinitionArn::parse(s).ok())
                .is_some_and(|d| {
                    d.account() == a.cluster.account()
                        && d.region() == a.cluster.region()
                        && own_name(d.family())
                })
        };
        let own_cluster = || {
            if b["cluster"] == json!(a.cluster) {
                Ok(())
            } else {
                Err(E::ScopeMismatch)
            }
        };
        let allowed = |own: bool| own.then_some(()).ok_or(E::ScopeMismatch);
        match operation {
            "DescribeTaskDefinition" | "DeregisterTaskDefinition" => {
                allowed(own_definition(&b["taskDefinition"]))?
            }
            "ListTaskDefinitions" => allowed(b["familyPrefix"].as_str().is_some_and(own_name))?,
            "DeleteTaskDefinitions" => allowed(
                b["taskDefinitions"]
                    .as_array()
                    .is_some_and(|v| !v.is_empty() && v.iter().all(own_definition)),
            )?,
            "StopTask" => own_cluster()?,
            "DescribeTasks" | "ListTasks" => {
                own_cluster()?;
                return Ok(Operation::Tasks);
            }
            "RegisterTaskDefinition" => {
                self.open(&self.state.lock().unwrap())?;
                let containers = b["containerDefinitions"].as_array();
                let image = containers
                    .filter(|c| c.len() == 1)
                    .and_then(|c| c[0]["image"].as_str());
                if !b["family"].as_str().is_some_and(own_name)
                    || ![&a.coding, &a.verifier].iter().any(|p| {
                        Some(p.image.as_str()) == image
                            && b["executionRoleArn"] == json!(p.execution_role)
                    })
                {
                    return Err(E::ScopeMismatch);
                }
                if b["cpu"] != "1024"
                    || b["memory"] != "2048"
                    || b.get("ephemeralStorage").is_some()
                {
                    return Err(E::ResourceLimit);
                }
                return Ok(Operation::Register);
            }
            "RunTask" => {
                let mut s = self.state.lock().unwrap();
                self.open(&s)?;
                let n = &b["networkConfiguration"]["awsvpcConfiguration"];
                if b["cluster"] != json!(a.cluster)
                    || b["taskDefinition"]
                        .as_str()
                        .is_none_or(|d| !s.definitions.contains(d))
                    || b["launchType"] != "FARGATE"
                    || b.get("overrides").is_some()
                    || b["enableExecuteCommand"] == true
                    || n["subnets"] != json!(a.subnets)
                    || n["securityGroups"] != json!(a.security_groups)
                    || n["assignPublicIp"] != "DISABLED"
                {
                    return Err(E::ScopeMismatch);
                }
                let token = b["clientToken"].as_str().ok_or(E::InvalidInput)?;
                if b["count"] != 1 {
                    return Err(E::ResourceLimit);
                }
                // The same launch once more, which is no new one.
                if let Some(i) = s
                    .launches
                    .iter()
                    .position(|l| l.refused && l.token == token)
                    && s.launches.iter().all(|l| l.refused || l.task.is_some())
                {
                    s.launches[i].refused = false;
                    return Ok(Operation::Run(token.into()));
                }
                if s.launches.len() >= LAUNCHES
                    || s.launches.iter().filter(|l| !l.stopped).count() >= RUNNING
                {
                    return Err(E::ResourceLimit);
                }
                // An earlier launch without a known task may still become one.
                if s.launches
                    .iter()
                    .any(|l| l.task.is_none() || l.token == token)
                {
                    return Err(E::UnknownExecution);
                }
                // Counted before it is sent, so a lost answer cannot give a launch back.
                s.launches.push(Launch {
                    token: token.into(),
                    task: None,
                    stopped: false,
                    refused: false,
                });
                return Ok(Operation::Run(token.into()));
            }
            _ => return Err(E::LiveLaunchDisabled),
        }
        Ok(Operation::Other)
    }
    /// What an answer says about launches. An unclear one ends the trial.
    fn learn(&self, operation: &Operation, answer: Option<&Value>) {
        let mut s = self.state.lock().unwrap();
        match operation {
            Operation::Other => {}
            Operation::Register => {
                if let Some(arn) = answer
                    .and_then(|b| b["taskDefinition"]["taskDefinitionArn"].as_str())
                    .filter(|a| TaskDefinitionArn::parse(a).is_ok_and(|d| own_name(d.family())))
                {
                    s.definitions.insert(arn.into());
                }
            }
            Operation::Run(token) => {
                let tasks = answer.and_then(|b| b["tasks"].as_array());
                let clean =
                    answer.is_some_and(|b| b["failures"].as_array().is_none_or(|f| f.is_empty()));
                let task = tasks
                    .filter(|t| clean && t.len() == 1)
                    .and_then(|t| t[0]["taskArn"].as_str());
                match task {
                    Some(task) => {
                        if let Some(l) = s.launches.iter_mut().find(|l| l.token == *token) {
                            l.task = Some(task.into());
                        }
                    }
                    None => {
                        s.halted.get_or_insert(E::UnknownExecution);
                    }
                }
            }
            Operation::Tasks => {
                let Some(b) = answer else { return };
                for t in b["tasks"].as_array().into_iter().flatten() {
                    let c = &t["containers"][0];
                    let image = c["image"].as_str();
                    let verifier = image == Some(&self.approval.verifier.image);
                    let name = if verifier { "verifier" } else { "coding" };
                    if let Some(arn) = t["taskArn"].as_str()
                        && t["lastStatus"] == "STOPPED"
                    {
                        let code = c["exitCode"].as_u64();
                        s.exits.insert(arn.into(), (name, code));
                    }
                }
                let listed = b["taskArns"].as_array().into_iter().flatten();
                let listed = listed.map(|a| (a.as_str(), false));
                let described = b["tasks"].as_array().into_iter().flatten();
                let described =
                    described.map(|t| (t["taskArn"].as_str(), t["lastStatus"] == "STOPPED"));
                for (arn, stopped) in listed.chain(described) {
                    let unclear = s.launches.iter().any(|l| l.task.is_none());
                    let known = s
                        .launches
                        .iter_mut()
                        .find(|l| l.task.is_some() && l.task.as_deref() == arn);
                    match known {
                        Some(l) => l.stopped |= stopped,
                        None if unclear => {}
                        // A task that this trial did not start.
                        None => {
                            s.halted.get_or_insert(E::UnknownExecution);
                        }
                    }
                }
            }
        }
    }
    /// Whether AWS refused this launch only because its role is new.
    fn learn_refusal(&self, operation: &Operation, body: &Value) -> bool {
        let Operation::Run(token) = operation else {
            return false;
        };
        let code = body["__type"].as_str().and_then(|t| t.rsplit('#').next());
        if !sdk::role_not_ready(code, body["message"].as_str()) {
            return false;
        }
        let mut s = self.state.lock().unwrap();
        if let Some(l) = s.launches.iter_mut().find(|l| l.token == *token) {
            l.refused = true;
        }
        true
    }
    fn confirmed(p: &ProtectedDelivery) -> (String, String, String) {
        (
            p.secret.as_str().into(),
            p.task_role().as_str().into(),
            p.execution.task.as_str().into(),
        )
    }
}
/// `name@sha256:<64 hex digits>`
fn pinned(image: &str) -> bool {
    image.split_once("@sha256:").is_some_and(|(name, digest)| {
        !name.is_empty()
            && digest.len() == 64
            && digest
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}
fn own_name(name: &str) -> bool {
    name.strip_prefix(ATTEMPT_PREFIX).is_some_and(|n| {
        n.len() == 32
            && n.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}
enum Operation {
    Register,
    /// With its client token.
    Run(String),
    Tasks,
    Other,
}
#[derive(Clone)]
struct Guard(Arc<Trial>);
impl std::fmt::Debug for Guard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TrialGuard([redacted])")
    }
}
impl HttpConnector for Guard {
    fn call(&self, request: HttpRequest) -> HttpConnectorFuture {
        let trial = self.0.clone();
        HttpConnectorFuture::new(async move {
            let user = |e: E| ConnectorError::user(Box::new(e));
            let request = request
                .try_into_http1x()
                .map_err(|_| user(E::InvalidInput))?;
            let operation = match trial.admit(&request) {
                Ok(operation) => operation,
                Err(e) => {
                    let name = request.headers().get("x-amz-target");
                    let name = name.and_then(|n| n.to_str().ok()).unwrap_or("query");
                    let mut s = trial.state.lock().unwrap();
                    s.refused.push((name.into(), e));
                    return Err(user(e));
                }
            };
            let request = HttpRequest::try_from(request).map_err(|_| user(E::InvalidInput))?;
            let answer = trial.aws.call(request).await;
            let read: Option<Value> = answer
                .as_ref()
                .ok()
                .and_then(|r| r.body().bytes())
                .and_then(|b| serde_json::from_slice(b).ok());
            let success = answer.as_ref().is_ok_and(|r| r.status().is_success());
            let refused = !success
                && read
                    .as_ref()
                    .is_some_and(|b| trial.learn_refusal(&operation, b));
            if !refused {
                trial.learn(&operation, read.as_ref().filter(|_| success));
            }
            answer
        })
    }
}
/// The real connection to AWS, used only by the live test and only behind the guard.
#[derive(Clone)]
pub struct Live(reqwest::Client);
impl std::fmt::Debug for Live {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TrialAwsHttps([redacted])")
    }
}
impl Live {
    pub fn connector() -> Result<SharedHttpConnector, E> {
        let http = super::super::sdk::ReadOnlyHttps::transport()?;
        Ok(SharedHttpConnector::new(Self(http)))
    }
}
impl HttpConnector for Live {
    fn call(&self, request: HttpRequest) -> HttpConnectorFuture {
        let http = self.0.clone();
        HttpConnectorFuture::new(async move {
            let user = || ConnectorError::user(Box::new(E::InvalidInput));
            let request = request.try_into_http1x().map_err(|_| user())?;
            let url = url::Url::parse(&request.uri().to_string()).map_err(|_| user())?;
            super::super::sdk::send(&http, url, request).await
        })
    }
}
/// Before a secret gets a value, role, limit, policies and secret are read again at AWS.
pub(super) struct TrialDistribution {
    trial: Arc<Trial>,
    identity: Arc<FargateIdentity>,
    coding: FargateExecution,
    verifier: FargateExecution,
}
impl TrialDistribution {
    async fn new(identity: &Arc<FargateIdentity>, trial: &Arc<Trial>) -> Result<Arc<Self>, E> {
        let coding = execution(identity.clone(), trial).await?;
        let mut verifier = execution(identity.clone(), trial).await?;
        verifier.purpose = "verifier";
        Ok(Arc::new(Self {
            trial: trial.clone(),
            identity: identity.clone(),
            coding,
            verifier,
        }))
    }
}
impl RestrictedDistribution for TrialDistribution {
    fn model_proxy(&self) -> bool {
        true
    }
    fn verify<'a>(
        &'a self,
        p: &'a ProtectedDelivery,
        now: i64,
    ) -> AwsFuture<'a, DeliveryVerification> {
        Box::pin(async move {
            p.validate()?;
            self.trial.running()?;
            let reader = if p.execution.workload.image == self.trial.approval.verifier.image {
                &self.verifier
            } else {
                &self.coding
            };
            let read = reader
                .confirm_attempt_resources(&p.execution.lease(), p.task_role(), &p.secret)
                .await;
            if let Err(e) = read {
                if !matches!(e, E::Transient | E::Storage | E::Busy) {
                    self.trial.halt(e);
                }
                return Err(e);
            }
            let mut s = self.trial.state.lock().unwrap();
            s.confirmed.insert(Trial::confirmed(p));
            DeliveryVerification::trial(p, now)
        })
    }
    fn current(&self, p: &ProtectedDelivery, _: i64) -> Result<(), E> {
        let s = self.trial.state.lock().unwrap();
        self.trial.open(&s)?;
        if !s.confirmed.contains(&Trial::confirmed(p)) {
            return Err(E::SecureDeliveryUnverified);
        }
        Ok(())
    }
    fn publish<'a>(
        &'a self,
        p: &'a ProtectedDelivery,
        material: &'a super::super::DeliveredPossession,
    ) -> AwsFuture<'a, ()> {
        Box::pin(broker_publish(
            self,
            &self.identity,
            p,
            material,
            |credentials| {
                super::super::secrets_sdk::SecretSdk::with_http(p, credentials, self.trial.http())
            },
        ))
    }
    fn publish_verifier<'a>(
        &'a self,
        p: &'a ProtectedDelivery,
        body: zeroize::Zeroizing<String>,
    ) -> AwsFuture<'a, ()> {
        Box::pin(broker_publish_verifier(
            self,
            &self.identity,
            p,
            body,
            |credentials| {
                super::super::secrets_sdk::SecretSdk::with_http(p, credentials, self.trial.http())
            },
        ))
    }
}
/// A new name for a request or a secret's version.
pub fn fresh_id() -> String {
    super::super::super::new_id().unwrap()
}
/// The controller's view of AWS accounts, with the trial's guard in front of AWS.
pub async fn identity(
    bootstrap: &ControllerBootstrap,
    policy: Arc<dyn SchedulerPolicy>,
    trial: &Arc<Trial>,
) -> Arc<FargateIdentity> {
    let (clock, http) = (trial.clock.clone(), trial.http());
    super::super::fixture_receipt_open(bootstrap, policy, clock, None, http).await
}
/// A launch authority that belongs to this trial. It cannot deliver a secret yet.
pub async fn execution(
    identity: Arc<FargateIdentity>,
    trial: &Arc<Trial>,
) -> Result<FargateExecution, E> {
    let mut e = FargateExecution::from_identity(identity).await?;
    e.trial = Some(trial.clone());
    Ok(e)
}
/// The same for separate verifiers, with the delivery that reads everything back first.
pub async fn verification(
    identity: Arc<FargateIdentity>,
    trial: &Arc<Trial>,
    coordinator: crate::orchestration::SyntheticCoordinator,
    configuration: verifier::VerifierConfiguration,
    controller: super::super::super::https::tls::CertificatePin,
) -> Result<FargateExecution, E> {
    let mut e = execution(identity.clone(), trial).await?;
    e.distribution = TrialDistribution::new(&identity, trial).await?;
    e.configure_verifier(coordinator, configuration, controller)?;
    Ok(e)
}
/// The coding worker's side of the same delivery.
pub async fn bootstrap(
    identity: Arc<FargateIdentity>,
    trial: &Arc<Trial>,
    controller: super::super::super::https::tls::CertificatePin,
) -> Result<Arc<super::super::SecureFargateBootstrap>, E> {
    let distribution = TrialDistribution::new(&identity, trial).await?;
    Ok(super::super::SecureFargateBootstrap::open_offline(
        identity,
        distribution,
        controller,
    ))
}
