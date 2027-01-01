//! What the trial refuses, decided at the request that would leave the program.
use super::{cloud::*, *};
use crate::worker_simulation::DeterministicClock;

const NOW: i64 = 1_800_000_000;
const DEFINITION: &str = "arn:aws:ecs:eu-central-1:123456789012:task-definition/rolvya-attempt-";
fn image(name: &str, digit: &str) -> String {
    format!(
        "{ACCOUNT}.dkr.ecr.eu-central-1.amazonaws.com/{name}@sha256:{}",
        digit.repeat(64)
    )
}
pub(super) fn approval(until: i64) -> Approval {
    let role = |n: &str| RoleArn::parse(&format!("arn:aws:iam::{ACCOUNT}:role/{n}")).unwrap();
    Approval {
        project: ProjectId::new("project").unwrap(),
        cluster: ClusterArn::parse(CLUSTER).unwrap(),
        controller_role: role("controller"),
        boundary: PolicyArn::parse(&format!("arn:aws:iam::{ACCOUNT}:policy/attempt-limit"))
            .unwrap(),
        coding: Program {
            image: image("worker", "a"),
            execution_role: role("worker-start"),
        },
        verifier: Program {
            image: image("verifier", "b"),
            execution_role: role("verifier-start"),
        },
        subnets: vec!["subnet-0123456789abcdef0".into()],
        security_groups: vec!["sg-0123456789abcdef0".into()],
        until,
    }
}
fn trial() -> (Arc<Trial>, Arc<DeterministicClock>) {
    let clock = Arc::new(DeterministicClock::new(NOW).unwrap());
    let a = approval(NOW + TRIAL_SECONDS);
    let (cloud, _) = Cloud::new(a.controller_role.clone(), "AROATRIAL");
    let t = Trial::new(a, clock.clone(), cloud.connector()).unwrap();
    (t, clock)
}
fn request(host: &str, target: &str, b: &Value) -> http::Request<SdkBody> {
    http::Request::builder()
        .method("POST")
        .uri(format!("https://{host}/"))
        .header("x-amz-target", target)
        .body(SdkBody::from(b.to_string()))
        .unwrap()
}
fn ecs(t: &Trial, operation: &str, b: &Value) -> Result<Operation, E> {
    let target = format!("AmazonEC2ContainerServiceV20141113.{operation}");
    t.admit(&request("ecs.eu-central-1.amazonaws.com", &target, b))
}
fn secrets(t: &Trial, operation: &str, b: &Value) -> Result<Operation, E> {
    let target = format!("secretsmanager.{operation}");
    t.admit(&request(
        "secretsmanager.eu-central-1.amazonaws.com",
        &target,
        b,
    ))
}
fn iam(t: &Trial, pairs: &[(&str, &str)]) -> Result<Operation, E> {
    let body = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(pairs)
        .finish();
    let r = http::Request::builder()
        .method("POST")
        .uri("https://iam.amazonaws.com/")
        .body(SdkBody::from(body))
        .unwrap();
    t.admit(&r)
}
fn attempt(n: u8) -> String {
    format!("{n:032x}")
}
fn definition(n: u8) -> Value {
    json!({"family":format!("rolvya-attempt-{}", attempt(n)),"cpu":"1024","memory":"2048",
        "executionRoleArn":approval(0).coding.execution_role,
        "containerDefinitions":[{"image":image("worker", "a")}]})
}
fn run(n: u8) -> Value {
    json!({"cluster":CLUSTER,"taskDefinition":format!("{DEFINITION}{}:1", attempt(n)),"count":1,
        "launchType":"FARGATE","clientToken":attempt(n),"startedBy":"rv-x","enableExecuteCommand":false,
        "networkConfiguration":{"awsvpcConfiguration":{"subnets":["subnet-0123456789abcdef0"],
            "securityGroups":["sg-0123456789abcdef0"],"assignPublicIp":"DISABLED"}}})
}
fn task(n: u8) -> String {
    format!(
        "arn:aws:ecs:eu-central-1:{ACCOUNT}:task/rolvya/{}",
        attempt(n)
    )
}
/// Registers and launches; the answer names task `n`.
fn launch(t: &Trial, n: u8) -> Result<(), E> {
    let arn = format!("{DEFINITION}{}:1", attempt(n));
    let registered = ecs(t, "RegisterTaskDefinition", &definition(n))?;
    t.learn(
        &registered,
        Some(&json!({"taskDefinition":{"taskDefinitionArn":arn}})),
    );
    let sent = ecs(t, "RunTask", &run(n))?;
    t.learn(
        &sent,
        Some(&json!({"tasks":[{"taskArn":task(n)}],"failures":[]})),
    );
    Ok(())
}
fn stopped(t: &Trial, n: u8) {
    t.learn(
        &Operation::Tasks,
        Some(&json!({"tasks":[{"taskArn":task(n),"lastStatus":"STOPPED"}]})),
    );
}
#[test]
fn a_trial_needs_exact_images_one_account_and_an_end_within_the_hour() {
    let clock = Arc::new(DeterministicClock::new(NOW).unwrap());
    let (cloud, _) = Cloud::new(approval(0).controller_role, "AROATRIAL");
    let open = |a: Approval| Trial::new(a, clock.clone(), cloud.connector()).map(|_| ());
    assert_eq!(open(approval(NOW + TRIAL_SECONDS)), Ok(()));
    for until in [NOW, NOW - 1, NOW + TRIAL_SECONDS + 1] {
        assert_eq!(open(approval(until)), Err(E::ExpiredEvidence));
    }
    let changes: [fn(&mut Approval); 5] = [
        |a| a.coding.image = "worker:latest".into(),
        |a| a.verifier.image = a.coding.image.clone(),
        |a| a.verifier.execution_role = a.coding.execution_role.clone(),
        |a| a.boundary = PolicyArn::parse("arn:aws:iam::210987654321:policy/x").unwrap(),
        |a| a.controller_role = RoleArn::parse("arn:aws:iam::210987654321:role/x").unwrap(),
    ];
    for change in changes {
        let mut a = approval(NOW + 60);
        change(&mut a);
        assert_eq!(open(a), Err(E::ScopeMismatch));
    }
}
#[test]
fn a_launch_needs_this_cluster_network_size_and_a_definition_of_the_trial() {
    let (t, _) = trial();
    for (field, value, error) in [
        ("family", json!("something-else"), E::ScopeMismatch),
        (
            "executionRoleArn",
            json!("arn:aws:iam::123456789012:role/admin"),
            E::ScopeMismatch,
        ),
        (
            "executionRoleArn",
            json!(approval(0).verifier.execution_role),
            E::ScopeMismatch,
        ),
        (
            "containerDefinitions",
            json!([{"image":image("other", "c")}]),
            E::ScopeMismatch,
        ),
        (
            "containerDefinitions",
            json!([{"image":image("worker", "a")},{"image":image("worker", "a")}]),
            E::ScopeMismatch,
        ),
        ("cpu", json!("4096"), E::ResourceLimit),
        ("memory", json!("8192"), E::ResourceLimit),
        (
            "ephemeralStorage",
            json!({"sizeInGiB":100}),
            E::ResourceLimit,
        ),
    ] {
        let mut d = definition(1);
        d[field] = value;
        assert_eq!(
            ecs(&t, "RegisterTaskDefinition", &d).err(),
            Some(error),
            "{field}"
        );
    }
    // Not registered by this trial.
    assert_eq!(ecs(&t, "RunTask", &run(1)).err(), Some(E::ScopeMismatch));
    t.state
        .lock()
        .unwrap()
        .definitions
        .insert(run(1)["taskDefinition"].as_str().unwrap().into());
    for (path, value, error) in [
        (
            "/cluster",
            json!("arn:aws:ecs:eu-central-1:123456789012:cluster/other"),
            E::ScopeMismatch,
        ),
        (
            "/cluster",
            json!("arn:aws:ecs:eu-central-1:210987654321:cluster/rolvya"),
            E::ScopeMismatch,
        ),
        ("/launchType", json!("EC2"), E::ScopeMismatch),
        ("/enableExecuteCommand", json!(true), E::ScopeMismatch),
        (
            "/networkConfiguration/awsvpcConfiguration/subnets/0",
            json!("subnet-1"),
            E::ScopeMismatch,
        ),
        (
            "/networkConfiguration/awsvpcConfiguration/securityGroups/0",
            json!("sg-1"),
            E::ScopeMismatch,
        ),
        (
            "/networkConfiguration/awsvpcConfiguration/assignPublicIp",
            json!("ENABLED"),
            E::ScopeMismatch,
        ),
        ("/count", json!(2), E::ResourceLimit),
    ] {
        let mut r = run(1);
        *r.pointer_mut(path).unwrap() = value;
        assert_eq!(ecs(&t, "RunTask", &r).err(), Some(error), "{path}");
    }
    let mut r = run(1);
    r["overrides"] = json!({});
    assert_eq!(ecs(&t, "RunTask", &r).err(), Some(E::ScopeMismatch));
    assert_eq!(t.launched(), 0);
    assert!(ecs(&t, "RunTask", &run(1)).is_ok());
}
#[test]
fn only_the_named_services_and_operations_are_reached() {
    let (t, _) = trial();
    for (host, target) in [
        (
            "ecs.us-east-1.amazonaws.com",
            "AmazonEC2ContainerServiceV20141113.ListTasks",
        ),
        ("s3.eu-central-1.amazonaws.com", "x"),
        (
            "ecs.eu-central-1.amazonaws.com.example.org",
            "AmazonEC2ContainerServiceV20141113.ListTasks",
        ),
    ] {
        let r = request(host, target, &json!({"cluster":CLUSTER}));
        assert_eq!(t.admit(&r).err(), Some(E::ScopeMismatch), "{host}");
    }
    for operation in [
        "CreateService",
        "UpdateCluster",
        "ExecuteCommand",
        "DeleteCluster",
    ] {
        let b = json!({"cluster":CLUSTER});
        assert_eq!(ecs(&t, operation, &b).err(), Some(E::LiveLaunchDisabled));
    }
    let own = json!({"SecretId":format!("rolvya/attempt/{}", attempt(1))});
    for operation in ["GetSecretValue", "BatchGetSecretValue", "ListSecrets"] {
        assert_eq!(
            secrets(&t, operation, &own).err(),
            Some(E::LiveLaunchDisabled)
        );
    }
    let other = json!({"SecretId":"rolvya/production"});
    for operation in ["DescribeSecret", "DeleteSecret", "PutSecretValue"] {
        assert!(secrets(&t, operation, &own).is_ok());
        assert_eq!(secrets(&t, operation, &other).err(), Some(E::ScopeMismatch));
    }
    let name = format!("rolvya-attempt-{}", attempt(1));
    for operation in ["AttachRolePolicy", "UpdateAssumeRolePolicy", "CreateUser"] {
        let f = [("Action", operation), ("RoleName", name.as_str())];
        assert_eq!(iam(&t, &f).err(), Some(E::LiveLaunchDisabled));
    }
    let admin = [("Action", "DeleteRole"), ("RoleName", "admin")];
    assert_eq!(iam(&t, &admin).err(), Some(E::ScopeMismatch));
    let unlimited = [
        ("Action", "CreateRole"),
        ("RoleName", name.as_str()),
        ("Path", "/rolvya/attempt/"),
    ];
    assert_eq!(iam(&t, &unlimited).err(), Some(E::RoleMismatch));
}
#[test]
fn at_most_two_tasks_run_and_a_fifth_launch_is_refused() {
    let (t, _) = trial();
    launch(&t, 1).unwrap();
    launch(&t, 2).unwrap();
    assert_eq!(launch(&t, 3), Err(E::ResourceLimit));
    stopped(&t, 1);
    launch(&t, 3).unwrap();
    stopped(&t, 2);
    stopped(&t, 3);
    launch(&t, 4).unwrap();
    stopped(&t, 4);
    assert_eq!(launch(&t, 5), Err(E::ResourceLimit));
    assert_eq!((t.launched(), t.halted()), (LAUNCHES, None));
}
#[test]
fn an_unclear_launch_or_a_foreign_task_ends_the_trial_but_not_its_cleanup() {
    for answer in [
        None,
        Some(json!({"tasks":[]})),
        Some(json!({"tasks":[{"taskArn":task(1)}],"failures":[{"reason":"RESOURCE:CPU"}]})),
    ] {
        let (t, _) = trial();
        let registered = ecs(&t, "RegisterTaskDefinition", &definition(1)).unwrap();
        let arn = run(1)["taskDefinition"].clone();
        t.learn(
            &registered,
            Some(&json!({"taskDefinition":{"taskDefinitionArn":arn}})),
        );
        let sent = ecs(&t, "RunTask", &run(1)).unwrap();
        // Before the answer nothing else may start either.
        assert_eq!(ecs(&t, "RunTask", &run(1)).err(), Some(E::UnknownExecution));
        t.learn(&sent, answer.as_ref());
        assert_eq!(t.halted(), Some(E::UnknownExecution));
        assert_eq!(launch(&t, 2), Err(E::Revoked));
        assert_cleanup(&t);
    }
    let (t, _) = trial();
    launch(&t, 1).unwrap();
    t.learn(
        &Operation::Tasks,
        Some(&json!({"taskArns":[task(1), task(9)]})),
    );
    assert_eq!(t.halted(), Some(E::UnknownExecution));
    assert_eq!(launch(&t, 2), Err(E::Revoked));
    assert_cleanup(&t);
}
/// Only AWS's refusal of a new role lets the same launch come again, without counting twice.
#[test]
fn a_launch_with_a_role_that_is_not_ready_is_repeated_and_counted_once() {
    let (t, _) = trial();
    let refusal =
        json!({"__type":"x#ClientException","message":super::resources_fixture::ROLE_NOT_READY});
    for n in [1, 2] {
        let registered = ecs(&t, "RegisterTaskDefinition", &definition(n)).unwrap();
        let arn = run(n)["taskDefinition"].clone();
        t.learn(
            &registered,
            Some(&json!({"taskDefinition":{"taskDefinitionArn":arn}})),
        );
    }
    for _ in 0..5 {
        let sent = ecs(&t, "RunTask", &run(1)).unwrap();
        // Nothing else while its answer is missing, not even the same.
        for n in [1, 2] {
            assert_eq!(ecs(&t, "RunTask", &run(n)).err(), Some(E::UnknownExecution));
        }
        assert!(t.learn_refusal(&sent, &refusal));
    }
    assert_eq!((t.launched(), t.halted()), (1, None));
    let sent = ecs(&t, "RunTask", &run(1)).unwrap();
    t.learn(
        &sent,
        Some(&json!({"tasks":[{"taskArn":task(1)}],"failures":[]})),
    );
    assert_eq!(ecs(&t, "RunTask", &run(1)).err(), Some(E::UnknownExecution));
    launch(&t, 2).unwrap();
    assert_eq!((t.launched(), t.halted()), (2, None));
    for other in [
        json!({"__type":"ClientException","message":"Another refusal."}),
        json!({"__type":"AccessDeniedException","message":super::resources_fixture::ROLE_NOT_READY}),
        json!({}),
    ] {
        assert!(!t.learn_refusal(&sent, &other), "{other}");
    }
}
fn assert_cleanup(t: &Trial) {
    let cluster = json!({"cluster":CLUSTER,"task":task(1)});
    for operation in ["StopTask", "DescribeTasks", "ListTasks"] {
        assert!(ecs(t, operation, &cluster).is_ok(), "{operation}");
    }
    let arn = run(1)["taskDefinition"].clone();
    for (operation, b) in [
        ("DescribeTaskDefinition", json!({"taskDefinition":arn})),
        ("DeregisterTaskDefinition", json!({"taskDefinition":arn})),
        ("DeleteTaskDefinitions", json!({"taskDefinitions":[arn]})),
    ] {
        assert!(ecs(t, operation, &b).is_ok(), "{operation}");
    }
    let secret = json!({"SecretId":format!("rolvya/attempt/{}", attempt(1))});
    assert!(secrets(t, "DeleteSecret", &secret).is_ok());
    let name = format!("rolvya-attempt-{}", attempt(1));
    for operation in ["GetRole", "DeleteRolePolicy", "DeleteRole"] {
        let f = [("Action", operation), ("RoleName", name.as_str())];
        assert!(iam(t, &f).is_ok(), "{operation}");
    }
    // Nothing new, not even a value for an existing secret.
    assert!(secrets(t, "PutSecretValue", &secret).is_err());
    let f = [("Action", "PutRolePolicy"), ("RoleName", name.as_str())];
    assert!(iam(t, &f).is_err());
}
#[test]
fn after_its_end_the_trial_only_stops_and_removes() {
    let (t, clock) = trial();
    launch(&t, 1).unwrap();
    clock.advance_to(NOW + TRIAL_SECONDS - 1).unwrap();
    launch(&t, 2).unwrap();
    stopped(&t, 1);
    clock.advance_to(NOW + TRIAL_SECONDS).unwrap();
    assert_eq!(launch(&t, 3), Err(E::ExpiredEvidence));
    assert_eq!(ecs(&t, "RunTask", &run(2)).err(), Some(E::ExpiredEvidence));
    assert_cleanup(&t);
}
