//! Private stateful IAM, Secrets Manager and task-definition service. It speaks the
//! real protocols to the real SDKs and reaches no network.
use super::*;
use aws_smithy_runtime_api::client::{
    http::{
        HttpConnector, HttpConnectorFuture, SharedHttpClient, SharedHttpConnector, http_client_fn,
    },
    orchestrator::{HttpRequest, HttpResponse},
    result::ConnectorError,
};
use aws_smithy_types::body::SdkBody;
use serde_json::{Value, json};
use std::{collections::BTreeMap, sync::Mutex};

type Form = BTreeMap<String, String>;
#[derive(Default)]
pub(in crate::controller_keys::worker_auth) struct State {
    /// Role name, its creation request, and its inline policies.
    pub roles: BTreeMap<String, (Form, BTreeMap<String, String>)>,
    pub secrets: BTreeMap<String, Value>,
    pub definitions: BTreeMap<String, Value>,
    pub calls: Vec<String>,
    /// The effect of this call happens, but its answer is lost once.
    pub lose_answer: Option<String>,
}
#[derive(Default)]
pub(in crate::controller_keys::worker_auth) struct Cloud(pub Mutex<State>);
/// How AWS refuses a launch with a role that was created a moment ago, as read on 2027-01-01.
pub(super) const ROLE_NOT_READY: &str = "ECS was unable to assume the role 'arn:aws:iam::123456789012:role/rolvya/attempt/x' that was provided for this task. Please verify that the role being passed has the proper trust relationship and permissions and that your IAM user has permissions to pass this role.";
/// A stored request as AWS describes it. It adds these values, as read from a real
/// registration on 2027-01-01.
fn described(mut d: Value) -> Value {
    if let Some(volumes) = d.get_mut("volumes") {
        for v in volumes.as_array_mut().unwrap() {
            v["host"] = json!({});
        }
    }
    let c = &mut d["containerDefinitions"][0];
    c["cpu"] = json!(0);
    for empty in [
        "portMappings",
        "environment",
        "volumesFrom",
        "systemControls",
    ] {
        c[empty] = json!([]);
    }
    c["linuxParameters"]["capabilities"]["add"] = json!([]);
    d["placementConstraints"] = json!([]);
    d["compatibilities"] = json!(["EC2", "FARGATE", "MANAGED_INSTANCES"]);
    d
}
impl Cloud {
    pub fn count(&self) -> (usize, usize, usize) {
        let s = self.0.lock().unwrap();
        (s.roles.len(), s.secrets.len(), s.definitions.len())
    }
    pub fn called(&self, name: &str) -> usize {
        let s = self.0.lock().unwrap();
        s.calls.iter().filter(|c| *c == name).count()
    }
    pub(super) fn connector(self: Arc<Self>) -> SharedHttpConnector {
        SharedHttpConnector::new(Connector(self))
    }
    pub(super) fn http(self: Arc<Self>) -> SharedHttpClient {
        let connector = self.connector();
        http_client_fn(move |_, _| connector.clone())
    }
    pub(super) fn definition(&self, b: &Value) -> (u16, Value) {
        let s = self.0.lock().unwrap();
        match s.definitions.get(b["taskDefinition"].as_str().unwrap()) {
            Some(d) => {
                let mut d = d.clone();
                let tags = d.as_object_mut().unwrap().remove("tags").unwrap();
                (200, json!({"taskDefinition":described(d),"tags":tags}))
            }
            None => (400, json!({"__type":"ClientException","message":"none"})),
        }
    }
    fn json(&self, op: &str, b: &Value) -> (u16, Value) {
        if op == "DescribeTaskDefinition" {
            return self.definition(b);
        }
        let mut s = self.0.lock().unwrap();
        let missing = || {
            let kind = "ResourceNotFoundException";
            (400, json!({"__type":kind,"message":"none"}))
        };
        match op {
            "DescribeSecret" => match s.secrets.get(b["SecretId"].as_str().unwrap()) {
                Some(v) => (200, v.clone()),
                None => missing(),
            },
            "CreateSecret" => {
                assert!(b.get("SecretString").is_none() && b.get("SecretBinary").is_none());
                let name = b["Name"].as_str().unwrap().to_owned();
                let arn = format!(
                    "arn:aws:secretsmanager:eu-central-1:123456789012:secret:{name}-AbCdEf"
                );
                let secret = json!({"ARN":arn,"Name":name,"Tags":b["Tags"]});
                assert!(s.secrets.insert(name, secret.clone()).is_none());
                (200, secret)
            }
            "DeleteSecret" => {
                assert_eq!(b["ForceDeleteWithoutRecovery"], true);
                match s.secrets.remove(b["SecretId"].as_str().unwrap()) {
                    Some(v) => (200, json!({"ARN":v["ARN"]})),
                    None => missing(),
                }
            }
            "ListTaskDefinitions" => {
                let family = format!("/{}:", b["familyPrefix"].as_str().unwrap());
                let found: Vec<_> = s
                    .definitions
                    .iter()
                    .filter(|(arn, d)| arn.contains(&family) && d["status"] == b["status"])
                    .map(|(arn, _)| arn.clone())
                    .collect();
                (200, json!({"taskDefinitionArns":found}))
            }
            "RegisterTaskDefinition" => {
                let mut d = b.clone();
                let revision = s.definitions.len() + 1;
                let arn = format!(
                    "arn:aws:ecs:eu-central-1:123456789012:task-definition/{}:{revision}",
                    b["family"].as_str().unwrap()
                );
                d["taskDefinitionArn"] = json!(arn);
                d["status"] = json!("ACTIVE");
                s.definitions.insert(arn, d.clone());
                (200, json!({"taskDefinition":described(d)}))
            }
            "DeregisterTaskDefinition" => {
                let arn = b["taskDefinition"].as_str().unwrap();
                s.definitions.get_mut(arn).unwrap()["status"] = json!("INACTIVE");
                (200, json!({}))
            }
            "DeleteTaskDefinitions" => {
                for arn in b["taskDefinitions"].as_array().unwrap() {
                    let old = s.definitions.remove(arn.as_str().unwrap()).unwrap();
                    assert_eq!(old["status"], "INACTIVE", "deregister first");
                }
                (200, json!({}))
            }
            _ => panic!("unregistered AWS operation {op}"),
        }
    }
    fn iam(&self, op: &str, f: &Form) -> (u16, String) {
        let mut s = self.0.lock().unwrap();
        let name = f["RoleName"].clone();
        let encoded = |text: &str| {
            url::form_urlencoded::byte_serialize(text.as_bytes())
                .collect::<String>()
                .replace('+', "%20")
        };
        let role = |f: &Form| {
            let name = &f["RoleName"];
            format!(
                "<Role><Path>{0}</Path><RoleName>{name}</RoleName><RoleId>AROAFIXTUREATTEMPT0</RoleId><Arn>arn:aws:iam::123456789012:role{0}{name}</Arn><CreateDate>2026-12-30T00:00:00Z</CreateDate><AssumeRolePolicyDocument>{1}</AssumeRolePolicyDocument><MaxSessionDuration>{2}</MaxSessionDuration><PermissionsBoundary><PermissionsBoundaryType>Policy</PermissionsBoundaryType><PermissionsBoundaryArn>{3}</PermissionsBoundaryArn></PermissionsBoundary><Tags><member><Key>{4}</Key><Value>{5}</Value></member></Tags></Role>",
                f["Path"],
                encoded(&f["AssumeRolePolicyDocument"]),
                f["MaxSessionDuration"],
                f["PermissionsBoundary"],
                f["Tags.member.1.Key"],
                f["Tags.member.1.Value"],
            )
        };
        let body = if op == "CreateRole" {
            assert!(s.roles.insert(name, (f.clone(), BTreeMap::new())).is_none());
            role(f)
        } else {
            let Some((made, policies)) = s.roles.get_mut(&name) else {
                return (404, "NoSuchEntity".into());
            };
            match op {
                "GetRole" => role(made),
                "ListAttachedRolePolicies" => {
                    "<AttachedPolicies/><IsTruncated>false</IsTruncated>".into()
                }
                "ListRolePolicies" => {
                    let names: String = policies
                        .keys()
                        .map(|n| format!("<member>{n}</member>"))
                        .collect();
                    format!("<PolicyNames>{names}</PolicyNames><IsTruncated>false</IsTruncated>")
                }
                "PutRolePolicy" => {
                    policies.insert(f["PolicyName"].clone(), f["PolicyDocument"].clone());
                    String::new()
                }
                "GetRolePolicy" => match policies.get(&f["PolicyName"]) {
                    Some(text) => format!(
                        "<RoleName>{name}</RoleName><PolicyName>{}</PolicyName><PolicyDocument>{}</PolicyDocument>",
                        f["PolicyName"],
                        encoded(text)
                    ),
                    None => return (404, "NoSuchEntity".into()),
                },
                "DeleteRolePolicy" => match policies.remove(&f["PolicyName"]) {
                    Some(_) => String::new(),
                    None => return (404, "NoSuchEntity".into()),
                },
                "DeleteRole" => {
                    assert!(policies.is_empty(), "AWS keeps a role with policies");
                    s.roles.remove(&name);
                    String::new()
                }
                _ => panic!("unregistered IAM operation {op}"),
            }
        };
        (200, body)
    }
}
#[derive(Clone)]
struct Connector(Arc<Cloud>);
impl std::fmt::Debug for Connector {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PrivateAttemptResourceFixture([redacted])")
    }
}
impl HttpConnector for Connector {
    fn call(&self, request: HttpRequest) -> HttpConnectorFuture {
        let cloud = self.0.clone();
        HttpConnectorFuture::new(async move {
            let request = request.try_into_http1x().unwrap();
            let signed = request.headers()["authorization"].to_str().unwrap();
            assert!(signed.starts_with("AWS4-HMAC-SHA256 "));
            let bytes = request.body().bytes().unwrap();
            let target = request.headers().get("x-amz-target");
            let (op, status, kind, body) = if let Some(target) = target {
                let op = target.to_str().unwrap().rsplit('.').next().unwrap();
                let (status, body) = cloud.json(op, &serde_json::from_slice(bytes).unwrap());
                let kind = "application/x-amz-json-1.1";
                (op.to_owned(), status, kind, body.to_string())
            } else {
                assert_eq!(request.uri().host(), Some("iam.amazonaws.com"));
                let form: Form = url::form_urlencoded::parse(bytes).into_owned().collect();
                let op = form["Action"].clone();
                let (status, body) = cloud.iam(&op, &form);
                let body = if status == 200 {
                    format!(
                        "<{op}Response xmlns=\"https://iam.amazonaws.com/doc/2010-05-08/\"><{op}Result>{body}</{op}Result></{op}Response>"
                    )
                } else {
                    format!(
                        "<ErrorResponse xmlns=\"https://iam.amazonaws.com/doc/2010-05-08/\"><Error><Type>Sender</Type><Code>{body}</Code><Message>none</Message></Error></ErrorResponse>"
                    )
                };
                (op, status, "text/xml", body)
            };
            let mut s = cloud.0.lock().unwrap();
            s.calls.push(op.clone());
            if s.lose_answer.as_ref() == Some(&op) {
                s.lose_answer = None;
                return Err(ConnectorError::io(Box::new(E::Transient)));
            }
            drop(s);
            let response = http::Response::builder()
                .status(status)
                .header("content-type", kind)
                .body(SdkBody::from(body))
                .unwrap();
            Ok(HttpResponse::try_from(response).unwrap())
        })
    }
}
