//! Simulated AWS for the whole trial: it adds secret values, tasks and the caller's
//! identity to the stateful role, secret and definition service of `resources_fixture`.
//! A started task is handed to the test, which runs the worker's or verifier's own code.
use super::{super::resources_fixture, *};
use crate::admission::SystemClock;
use crate::controller_keys::worker_auth::aws_fargate::sdk::tests::credentials;
use crate::controller_keys::worker_auth::{
    https::{client::ControllerEndpoint, confine::Confinement},
    task::{self, TaskError},
};
use rolvya_domain::worker::Digest;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

pub const ACCOUNT: &str = "123456789012";

struct Task {
    definition: Value,
    started_by: String,
    token: String,
    network: Value,
    status: &'static str,
    /// Of the container, as soon as it has ended.
    exit: Option<u8>,
    since: std::time::Instant,
}
#[derive(Default)]
struct Tasks {
    tasks: BTreeMap<String, Task>,
    /// Secret name: resource policy, and the current version with its value.
    policies: BTreeMap<String, Value>,
    values: BTreeMap<String, (String, String)>,
    /// Roles that a launch may use. At first AWS does not know a new one everywhere.
    ready: std::collections::BTreeSet<String>,
}
/// What a container of a started task finds in its own description.
#[derive(Debug, Clone)]
pub struct Started {
    pub task: TaskArn,
    pub role: RoleArn,
    pub secret: SecretArn,
    pub controller: String,
    pub command: Vec<String>,
}
pub struct Cloud {
    resources: Arc<resources_fixture::Cloud>,
    controller: (RoleArn, String),
    state: Mutex<Tasks>,
    started: UnboundedSender<Started>,
    /// The next launch happens, but its answer does not arrive.
    pub lose_launch: AtomicBool,
    /// Another role policy than the controller wrote, as after a change by someone else.
    pub widen_roles: AtomicBool,
    /// Each new role is usable at once, other than at AWS.
    pub roles_ready: AtomicBool,
}
impl Cloud {
    pub fn new(controller: RoleArn, id: &str) -> (Arc<Self>, UnboundedReceiver<Started>) {
        let (started, receive) = unbounded_channel();
        let cloud = Arc::new(Self {
            resources: Arc::default(),
            controller: (controller, id.into()),
            state: Mutex::default(),
            started,
            lose_launch: AtomicBool::new(false),
            widen_roles: AtomicBool::new(false),
            roles_ready: AtomicBool::new(false),
        });
        (cloud, receive)
    }
    pub fn connector(self: &Arc<Self>) -> SharedHttpConnector {
        SharedHttpConnector::new(Connector {
            cloud: self.clone(),
            role: None,
        })
    }
    /// How many secrets have a value.
    pub fn values(&self) -> usize {
        self.state.lock().unwrap().values.len()
    }
    /// Roles, secrets and definitions that exist.
    pub fn resources(&self) -> (usize, usize, usize) {
        self.resources.count()
    }
    /// The container of a started task: the worker's or verifier's own code, which learns
    /// everything from its labels, its command and the one secret that its role may read.
    pub async fn run(self: &Arc<Self>, s: &Started) -> u8 {
        self.set_status(&s.task, "RUNNING");
        let code = self.program(s).await.unwrap_or_else(TaskError::exit_code);
        {
            let mut state = self.state.lock().unwrap();
            state.tasks.get_mut(s.task.as_str()).unwrap().exit = Some(code);
        }
        // AWS shows the end of a container with a delay.
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        self.set_status(&s.task, "STOPPED");
        code
    }
    async fn program(self: &Arc<Self>, s: &Started) -> Result<u8, TaskError> {
        let workspace = tempfile::tempdir().unwrap();
        let endpoint = ControllerEndpoint::parse(&s.controller)?;
        let now = || SystemClock.now().unwrap();
        if s.command == ["rolvya-coding-worker", "--provider-proxy"] {
            let parse = |version: &str, bytes: &[u8]| {
                super::super::super::DeliveredPossession::parse_first(
                    &s.secret,
                    version,
                    &s.task,
                    bytes,
                    now(),
                )
            };
            let keep = |version: &str, bytes: &[u8]| {
                parse(version, bytes).map(|_| (version.to_owned(), bytes.to_vec()))
            };
            let (version, value) = self.read(&s.role, &s.secret, keep).await?;
            // The released worker. In this test build it could accept what the real one refuses.
            let names = (s.secret.as_str(), version.as_str(), s.task.as_str());
            let end = rolvya_persistence_sqlite::controller_keys::worker_auth::task::run_delivered(
                &s.controller,
                names,
                &value,
                workspace.path(),
            )
            .await;
            return Ok(end.map_or_else(|e| e.exit_code(), |end| end.exit_code()));
        }
        let [_, _, policy, _, executables] = s.command.as_slice() else {
            panic!("unknown program")
        };
        let digest = |d: &String| Digest::new(d.clone()).unwrap();
        let parse = |version: &str, bytes: &[u8]| {
            verifier::VerifierCredential::parse_first(&s.secret, version, &s.task, bytes, now())
        };
        let credential = self.read(&s.role, &s.secret, parse).await?;
        // The filter would also hold this test's own threads.
        let confinement = Confinement::fixture();
        let pinned = (digest(policy), digest(executables));
        task::report(endpoint, credential, workspace.path(), pinned, confinement).await?;
        Ok(0)
    }
    fn set_status(&self, task: &TaskArn, status: &'static str) {
        let mut s = self.state.lock().unwrap();
        let t = s.tasks.get_mut(task.as_str()).unwrap();
        // A stopped task never runs again.
        if t.status != "STOPPED" {
            t.status = status;
        }
    }
    /// Tasks that were started, and how many of them have not stopped.
    pub fn tasks(&self) -> (usize, usize) {
        let s = self.state.lock().unwrap();
        let live = s.tasks.values().filter(|t| t.status != "STOPPED").count();
        (s.tasks.len(), live)
    }
    /// Waits for the one-use secret as the task's own role.
    async fn read<T>(
        self: &Arc<Self>,
        role: &RoleArn,
        secret: &SecretArn,
        parse: impl Fn(&str, &[u8]) -> Result<T, E>,
    ) -> Result<T, E> {
        for _ in 0..300 {
            let connector = SharedHttpConnector::new(Connector {
                cloud: self.clone(),
                role: Some(role.clone()),
            });
            let http = http_client_fn(move |_, _| connector.clone());
            match super::super::super::secrets_sdk::first_read(secret, credentials(), http, &parse)
                .await
            {
                Err(E::Transient) => {
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await
                }
                other => return other,
            }
        }
        Err(E::Transient)
    }
    fn task(&self, arn: &str, t: &Task) -> Value {
        let d = &t.definition;
        let c = &d["containerDefinitions"][0];
        let digest = c["image"].as_str().unwrap().split_once('@').unwrap().1;
        json!({"taskArn":arn,"clusterArn":CLUSTER,"taskDefinitionArn":d["taskDefinitionArn"],
            "startedBy":t.started_by,"launchType":"FARGATE","platformFamily":"Linux",
            "platformVersion":"1.4.0","cpu":d["cpu"],"memory":d["memory"],
            "desiredStatus":if t.status == "STOPPED" {"STOPPED"} else {"RUNNING"},
            "lastStatus":t.status,"enableExecuteCommand":false,
            "overrides":{"containerOverrides":[{"name":c["name"]}],"inferenceAcceleratorOverrides":[]},
            "containers":[{"name":c["name"],"image":c["image"],"imageDigest":digest,"lastStatus":t.status,"exitCode":t.exit}],
            "attachments":[{"type":"ElasticNetworkInterface","status":"ATTACHED","details":[
                {"name":"subnetId","value":t.network["subnets"][0]},
                {"name":"networkInterfaceId","value":"eni-0123456789abcdef0"}]}]})
    }
    fn secret_name(b: &Value) -> String {
        let id = b["SecretId"].as_str().unwrap();
        match id.split_once(":secret:") {
            // AWS appends a hyphen and six characters to the name.
            Some((_, name)) => name[..name.len() - 7].into(),
            None => id.into(),
        }
    }
    /// `None` leaves the request to the service behind this one.
    fn answer(&self, operation: &str, b: &Value, role: Option<&RoleArn>) -> Option<(u16, Value)> {
        let refused = |kind: &str| Some((400, json!({"__type":kind,"message":"none"})));
        let mut s = self.state.lock().unwrap();
        if let Some(role) = role {
            // A task's role may do one thing.
            assert_eq!(operation, "GetSecretValue");
            let name = Self::secret_name(b);
            let arn = b["SecretId"].as_str().unwrap();
            let own = format!(
                "rolvya/attempt/{}",
                &role.role_name()[ATTEMPT_PREFIX.len()..]
            );
            let permitted = {
                let r = self.resources.0.lock().unwrap();
                r.roles
                    .get(role.role_name())
                    .is_some_and(|(_, p)| p.get("read-own-secret").is_some_and(|p| p.contains(arn)))
                    && own == name
            };
            let named = s.policies.get(&name).is_some_and(|p| {
                p["Statement"][2]["Principal"]["AWS"] == json!(role)
                    && p["Statement"][0]["Effect"] == "Deny"
            });
            return match s.values.get(&name) {
                None => refused("ResourceNotFoundException"),
                Some(_) if !permitted || !named => refused("AccessDeniedException"),
                Some((version, value)) => Some((
                    200,
                    json!({"ARN":arn,"Name":name,"VersionId":version,"SecretString":value}),
                )),
            };
        }
        Some(match operation {
            "DescribeSecret" => {
                let name = Self::secret_name(b);
                let r = self.resources.0.lock().unwrap();
                let Some(mut v) = r.secrets.get(&name).cloned() else {
                    return refused("ResourceNotFoundException");
                };
                if let Some((version, _)) = s.values.get(&name) {
                    v["VersionIdsToStages"] = json!({version:["AWSCURRENT"]});
                }
                (200, v)
            }
            "ValidateResourcePolicy" => (
                200,
                json!({"PolicyValidationPassed":true,"ValidationErrors":[]}),
            ),
            "PutResourcePolicy" => {
                let name = Self::secret_name(b);
                let policy = serde_json::from_str(b["ResourcePolicy"].as_str().unwrap()).unwrap();
                s.policies.insert(name.clone(), policy);
                (200, json!({"ARN":b["SecretId"],"Name":name}))
            }
            "GetResourcePolicy" => {
                let name = Self::secret_name(b);
                let policy = s.policies[&name].to_string();
                (
                    200,
                    json!({"ARN":b["SecretId"],"Name":name,"ResourcePolicy":policy}),
                )
            }
            "PutSecretValue" => {
                let name = Self::secret_name(b);
                assert!(s.policies.contains_key(&name), "policy before the value");
                let text = |k: &str| b[k].as_str().unwrap().to_owned();
                let version = text("ClientRequestToken");
                s.values
                    .insert(name.clone(), (version.clone(), text("SecretString")));
                (
                    200,
                    json!({"ARN":b["SecretId"],"Name":name,"VersionId":version}),
                )
            }
            "DeleteSecret" => {
                let name = Self::secret_name(b);
                s.values.remove(&name);
                s.policies.remove(&name);
                return None;
            }
            "RunTask" => {
                let arn = b["taskDefinition"].as_str().unwrap();
                let definition = self.resources.0.lock().unwrap().definitions[arn].clone();
                if s.ready.insert(definition["taskRoleArn"].to_string())
                    && !self.roles_ready.load(Ordering::SeqCst)
                {
                    let message = resources_fixture::ROLE_NOT_READY;
                    return Some((
                        400,
                        json!({"__type":"com.amazonaws.ecs#ClientException","message":message}),
                    ));
                }
                let id = super::super::digest(&b["clientToken"]).unwrap();
                let task = format!(
                    "arn:aws:ecs:eu-central-1:{ACCOUNT}:task/rolvya/{}",
                    &id[..32]
                );
                let c = &definition["containerDefinitions"][0];
                let text = |v: &Value| v.as_str().unwrap().to_owned();
                let started = Started {
                    task: TaskArn::parse(&task).unwrap(),
                    role: RoleArn::parse(&text(&definition["taskRoleArn"])).unwrap(),
                    secret: SecretArn::parse(&text(&c["dockerLabels"]["rolvya.bootstrap-secret"]))
                        .unwrap(),
                    controller: text(&c["dockerLabels"]["rolvya.controller"]),
                    command: c["command"].as_array().unwrap().iter().map(text).collect(),
                };
                let made = Task {
                    definition,
                    started_by: text(&b["startedBy"]),
                    token: text(&b["clientToken"]),
                    network: b["networkConfiguration"]["awsvpcConfiguration"].clone(),
                    status: "PENDING",
                    exit: None,
                    since: std::time::Instant::now(),
                };
                let answer = self.task(&task, &made);
                assert!(s.tasks.values().all(|t| t.token != made.token));
                s.tasks.insert(task, made);
                let _ = self.started.send(started);
                (200, json!({"tasks":[answer],"failures":[]}))
            }
            "DescribeTasks" => {
                let arn = b["tasks"][0].as_str().unwrap();
                match s.tasks.get(arn) {
                    // AWS may not know a new task everywhere at first.
                    Some(t) if t.since.elapsed().as_millis() >= 1000 => {
                        (200, json!({"tasks":[self.task(arn, t)],"failures":[]}))
                    }
                    _ => (
                        200,
                        json!({"tasks":[],"failures":[{"arn":arn,"reason":"MISSING"}]}),
                    ),
                }
            }
            "ListTasks" => {
                let found: Vec<_> = s
                    .tasks
                    .iter()
                    .filter(|(_, t)| b["startedBy"] == json!(t.started_by))
                    .map(|(a, _)| a)
                    .collect();
                (200, json!({"taskArns":found}))
            }
            "StopTask" => {
                let arn = b["task"].as_str().unwrap();
                s.tasks.get_mut(arn).unwrap().status = "STOPPED";
                (200, json!({"task":self.task(arn, &s.tasks[arn])}))
            }
            _ => return None,
        })
    }
}
pub const CLUSTER: &str = "arn:aws:ecs:eu-central-1:123456789012:cluster/rolvya";
#[derive(Clone)]
struct Connector {
    cloud: Arc<Cloud>,
    /// A task's role, or the controller when absent.
    role: Option<RoleArn>,
}
impl std::fmt::Debug for Connector {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SimulatedTrialAws([redacted])")
    }
}
impl HttpConnector for Connector {
    fn call(&self, request: HttpRequest) -> HttpConnectorFuture {
        let c = self.clone();
        HttpConnectorFuture::new(async move {
            let request = request.try_into_http1x().unwrap();
            let bytes = request.body().bytes().unwrap();
            let target = request.headers().get("x-amz-target");
            let (status, kind, body) = if let Some(target) = target {
                let op = target
                    .to_str()
                    .unwrap()
                    .rsplit('.')
                    .next()
                    .unwrap()
                    .to_owned();
                let b: Value = serde_json::from_slice(bytes).unwrap();
                let Some((status, body)) = c.cloud.answer(&op, &b, c.role.as_ref()) else {
                    return c.forward(request, &b).await;
                };
                if op == "RunTask"
                    && status == 200
                    && c.cloud.lose_launch.swap(false, Ordering::SeqCst)
                {
                    return Err(ConnectorError::io(Box::new(E::Transient)));
                }
                (status, "application/x-amz-json-1.1", body.to_string())
            } else if request.uri().host() == Some("sts.eu-central-1.amazonaws.com") {
                let (role, id) = &c.cloud.controller;
                (
                    200,
                    "text/xml",
                    format!(
                        "<GetCallerIdentityResponse xmlns=\"https://sts.amazonaws.com/doc/2011-06-15/\"><GetCallerIdentityResult><Account>{ACCOUNT}</Account><Arn>arn:aws:sts::{ACCOUNT}:assumed-role/{}/trial</Arn><UserId>{id}:trial</UserId></GetCallerIdentityResult><ResponseMetadata><RequestId>simulated</RequestId></ResponseMetadata></GetCallerIdentityResponse>",
                        role.role_name()
                    ),
                )
            } else {
                if c.cloud.widen_roles.load(Ordering::SeqCst) {
                    for (_, policies) in c.cloud.resources.0.lock().unwrap().roles.values_mut() {
                        for p in policies.values_mut() {
                            let mut v: Value = serde_json::from_str(p).unwrap();
                            v["Statement"][0]["Resource"] = json!("*");
                            *p = v.to_string();
                        }
                    }
                }
                return c.forward(request, &Value::Null).await;
            };
            let response = http::Response::builder()
                .status(status)
                .header("content-type", kind)
                .body(SdkBody::from(body))
                .unwrap();
            Ok(HttpResponse::try_from(response).unwrap())
        })
    }
}
impl Connector {
    async fn forward(
        &self,
        request: http::Request<SdkBody>,
        b: &Value,
    ) -> Result<HttpResponse, ConnectorError> {
        let (parts, body) = request.into_parts();
        // That service knows secrets by name only.
        let body = if b.get("SecretId").is_some() {
            let mut b = b.clone();
            b["SecretId"] = json!(Cloud::secret_name(&b));
            SdkBody::from(b.to_string())
        } else {
            body
        };
        let request = HttpRequest::try_from(http::Request::from_parts(parts, body)).unwrap();
        self.cloud.resources.clone().connector().call(request).await
    }
}
