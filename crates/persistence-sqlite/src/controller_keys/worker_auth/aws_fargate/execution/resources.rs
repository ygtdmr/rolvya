//! One exclusive role, secret and task definition per attempt (ADR 0058). The plan is
//! durable before the first AWS call and gives every resource its name, so a crash or a
//! lost answer never leaves something that the controller cannot find again. Only what
//! carries this attempt's name and tags is ever used or deleted.
use super::*;
use crate::BeginImmediate as _;
use crate::admission::AdmissionError;
use rolvya_domain::worker::WorkerBinding;
use serde::{Deserialize, Serialize};

/// What the Owner approves instead of one fixed role and task definition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AttemptResources {
    /// The upper limit of every role that the controller creates.
    pub boundary: PolicyArn,
    /// Address of the worker listener, written into every task definition.
    pub controller: String,
}
impl AttemptResources {
    pub(in super::super) fn validate(&self, cluster: &ClusterArn) -> Result<(), E> {
        crate::controller_keys::worker_auth::https::client::ControllerEndpoint::parse(
            &self.controller,
        )
        .map_err(|_| E::InvalidInput)?;
        if self.boundary.account() != cluster.account()
            || self.boundary.partition() != cluster.partition()
        {
            return Err(E::ScopeMismatch);
        }
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Plan {
    format: u16,
    installation: String,
    pub binding: WorkerBinding,
    pub purpose: String,
    pub account_ref: EvidenceRef,
    account_version: u64,
    pub workload: FargateWorkload,
}
impl Plan {
    /// Names this attempt and purpose of this installation, and nothing else.
    pub fn identity(&self) -> Result<String, E> {
        model::digest(&(
            "rolvya/aws-attempt-resources/v1",
            &self.installation,
            &self.binding,
            &self.purpose,
        ))
    }
    pub fn name(&self) -> Result<String, E> {
        Ok(self.identity()?[..32].into())
    }
}
/// The exact resources that AWS returned.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Created {
    pub role: RoleArn,
    pub secret: SecretArn,
    pub task_definition: TaskDefinitionArn,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Step {
    revision: u64,
    kind: String,
    created: Option<Created>,
    observed_at: i64,
}
#[derive(Default)]
struct Progress {
    created: Option<Created>,
    removing: bool,
    removed: bool,
    revision: u64,
}
impl Progress {
    fn ready(&self) -> Option<&Created> {
        self.created.as_ref().filter(|_| !self.removing)
    }
}
const PLAN: &[u8] = b"attempt-resources";
const STEP: &[u8] = b"attempt-resource-step";

impl FargateExecution {
    async fn attempt_plan(
        &self,
        c: &mut SqliteConnection,
        l: &LeaseRef,
    ) -> Result<Option<Plan>, E> {
        let row = sqlx::query("SELECT name,record,record_mac FROM aws_attempt_resources WHERE project_id=? AND attempt_id=? AND purpose=?")
            .bind(l.task.plan.project_id.as_str())
            .bind(l.attempt_id.as_str())
            .bind(self.purpose)
            .fetch_optional(c)
            .await?;
        let Some(row) = row else { return Ok(None) };
        let text: &str = row.try_get("record")?;
        let mac = super::super::consent::mac(&self.identity.guard.key, PLAN, &[text.as_bytes()]);
        if !super::super::super::equal(row.try_get::<&[u8], _>("record_mac")?, &mac) {
            return Err(E::Integrity);
        }
        let p: Plan = serde_json::from_str(text).map_err(|_| E::Integrity)?;
        if p.format != 1
            || p.installation != self.identity.guard.controller().installation
            || p.purpose != self.purpose
            || p.binding.task != l.task
            || p.binding.attempt_id != l.attempt_id
            || p.binding.epoch != l.epoch
            || p.name()? != row.try_get::<&str, _>("name")?
        {
            return Err(E::Integrity);
        }
        Ok(Some(p))
    }
    async fn attempt_progress(&self, c: &mut SqliteConnection, p: &Plan) -> Result<Progress, E> {
        let rows = sqlx::query("SELECT revision,kind,recorded_at,record,record_mac FROM aws_attempt_resource_events WHERE project_id=? AND attempt_id=? AND purpose=? ORDER BY revision")
            .bind(p.binding.task.plan.project_id.as_str())
            .bind(p.binding.attempt_id.as_str())
            .bind(self.purpose)
            .fetch_all(c)
            .await?;
        let mut progress = Progress::default();
        for row in rows {
            let text: &str = row.try_get("record")?;
            let mac = super::super::consent::mac(
                &self.identity.guard.key,
                STEP,
                &[p.identity()?.as_bytes(), text.as_bytes()],
            );
            if !super::super::super::equal(row.try_get::<&[u8], _>("record_mac")?, &mac) {
                return Err(E::Integrity);
            }
            let s: Step = serde_json::from_str(text).map_err(|_| E::Integrity)?;
            if s.revision != progress.revision + 1
                || s.revision != row.try_get::<i64, _>("revision")? as u64
                || s.kind != row.try_get::<&str, _>("kind")?
                || s.observed_at != row.try_get::<i64, _>("recorded_at")?
                || s.created.is_some() != (s.kind == "ready")
            {
                return Err(E::Integrity);
            }
            progress.revision = s.revision;
            match s.kind.as_str() {
                "ready" => progress.created = s.created,
                "removal_requested" => progress.removing = true,
                "removed" => progress.removed = true,
                _ => return Err(E::Integrity),
            }
        }
        Ok(progress)
    }
    async fn attempt_step(
        &self,
        c: &mut SqliteConnection,
        p: &Plan,
        before: &Progress,
        kind: &str,
        created: Option<Created>,
        now: i64,
    ) -> Result<(), E> {
        let s = Step {
            revision: before.revision + 1,
            kind: kind.into(),
            created,
            observed_at: now,
        };
        let text = encode(&s)?;
        let mac = super::super::consent::mac(
            &self.identity.guard.key,
            STEP,
            &[p.identity()?.as_bytes(), text.as_bytes()],
        );
        one(
            sqlx::query("INSERT INTO aws_attempt_resource_events VALUES(?,?,?,?,?,?,?,?)")
                .bind(p.binding.task.plan.project_id.as_str())
                .bind(p.binding.attempt_id.as_str())
                .bind(self.purpose)
                .bind(s.revision as i64)
                .bind(kind)
                .bind(now)
                .bind(text)
                .bind(mac.as_slice())
                .execute(c)
                .await?
                .rows_affected(),
        )
    }
    /// The workload that this attempt may launch: the approved one, or with resources per
    /// attempt the approved one with exactly the role and definition created for it.
    pub(super) async fn attempt_workload(
        &self,
        c: &mut SqliteConnection,
        l: &LeaseRef,
        a: &AccountRecord,
        bootstrap: &BootstrapAllocation,
    ) -> Result<FargateWorkload, E> {
        if a.workload.attempt_resources.is_none() {
            return Ok(a.workload.clone());
        }
        let p = self.attempt_plan(c, l).await?.ok_or(E::RoleMismatch)?;
        let progress = self.attempt_progress(c, &p).await?;
        let made = progress.ready().ok_or(E::Revoked)?;
        if p.workload != a.workload || p.account_ref != a.account_ref {
            return Err(E::Revoked);
        }
        if bootstrap.secret != made.secret || bootstrap.task_role != made.role {
            return Err(E::ScopeMismatch);
        }
        a.workload.for_attempt(&made.role, &made.task_definition)
    }
    fn attempt_transport(
        &self,
    ) -> Result<aws_smithy_runtime_api::client::http::SharedHttpClient, E> {
        #[cfg(test)]
        if let Some(f) = &self.fixture {
            return f.resource_http();
        }
        #[cfg(test)]
        if let Some(t) = &self.trial {
            return Ok(t.http());
        }
        // Creating anything at AWS stays closed together with the launch itself.
        Err(E::LiveLaunchDisabled)
    }
    async fn attempt_client(
        &self,
        p: &Plan,
        op: super::super::credential_use::InfrastructureOperation,
    ) -> Result<resources_sdk::AttemptSdk, E> {
        let http = self.attempt_transport()?;
        #[cfg(test)]
        if self
            .fixture
            .as_ref()
            .is_some_and(|f| !f.use_broker.load(std::sync::atomic::Ordering::SeqCst))
        {
            return resources_sdk::AttemptSdk::new(
                p,
                super::super::sdk::tests::credentials(),
                http,
            );
        }
        let credentials = self
            .control_credentials(&p.binding.task.plan.project_id, &p.account_ref, op)
            .await?;
        resources_sdk::AttemptSdk::new(p, credentials, http)
    }
    /// Creates what this attempt needs, before `prepare`. Repeating it after a crash or a
    /// lost answer continues with what exists; anything that differs is refused.
    pub async fn create_attempt_resources(
        &self,
        l: &LeaseRef,
        account: &EvidenceRef,
        expires_at: i64,
    ) -> Result<BootstrapAllocation, E> {
        self.attempt_transport()?;
        let mut tx = self.identity.guard.store.pool.begin_immediate().await?;
        let now = self.identity.now()?;
        let (cmd, a, _) = self.admitted(&mut tx, l, account, now).await?;
        if a.workload.attempt_resources.is_none() {
            return Err(E::IsolationMismatch);
        }
        let plan = Plan {
            format: 1,
            installation: self.identity.guard.controller().installation,
            binding: cmd.binding().clone(),
            purpose: self.purpose.into(),
            account_ref: account.clone(),
            account_version: a.version,
            workload: a.workload.clone(),
        };
        match self.attempt_plan(&mut tx, l).await? {
            Some(old) if old != plan => return Err(E::Conflict),
            Some(_) => {}
            None => {
                let text = encode(&plan)?;
                let mac =
                    super::super::consent::mac(&self.identity.guard.key, PLAN, &[text.as_bytes()]);
                one(
                    sqlx::query("INSERT INTO aws_attempt_resources VALUES(?,?,?,?,?,?,?,?,?)")
                        .bind(l.task.plan.project_id.as_str())
                        .bind(l.attempt_id.as_str())
                        .bind(self.purpose)
                        .bind(account.as_str())
                        .bind(a.version as i64)
                        .bind(plan.name()?)
                        .bind(text)
                        .bind(mac.as_slice())
                        .bind(now)
                        .execute(&mut *tx)
                        .await?
                        .rows_affected(),
                )?;
            }
        }
        let progress = self.attempt_progress(&mut tx, &plan).await?;
        tx.commit().await?;
        let allocation = |made: &Created| BootstrapAllocation {
            secret: made.secret.clone(),
            task_role: made.role.clone(),
            expires_at,
        };
        if progress.removing {
            return Err(E::Revoked);
        }
        if let Some(made) = &progress.created {
            return Ok(allocation(made));
        }
        let made = self
            .attempt_client(
                &plan,
                super::super::credential_use::InfrastructureOperation::CreateAttemptResources,
            )
            .await?
            .create(&plan)
            .await?;
        // The attempt may have ended meanwhile. Then nothing becomes usable, and the plan
        // is enough to remove what exists.
        let mut tx = self.identity.guard.store.pool.begin_immediate().await?;
        let now = self.identity.now()?;
        self.admitted(&mut tx, l, account, now).await?;
        let progress = self.attempt_progress(&mut tx, &plan).await?;
        if progress.removing {
            return Err(E::Revoked);
        }
        match &progress.created {
            Some(old) if *old != made => return Err(E::Conflict),
            Some(_) => {}
            None => {
                self.attempt_step(&mut tx, &plan, &progress, "ready", Some(made.clone()), now)
                    .await?
            }
        }
        tx.commit().await?;
        Ok(allocation(&made))
    }
    /// Deletes this attempt's resources once no task can use them: either the task is known
    /// to have stopped, or nothing was submitted and the attempt has ended.
    pub async fn remove_attempt_resources(&self, l: &LeaseRef) -> Result<(), E> {
        self.attempt_transport()?;
        let mut tx = self.identity.guard.store.pool.begin_immediate().await?;
        let now = self.identity.now()?;
        let plan = self
            .attempt_plan(&mut tx, l)
            .await?
            .ok_or(E::UnknownExecution)?;
        let progress = self.attempt_progress(&mut tx, &plan).await?;
        if progress.removed {
            return Ok(());
        }
        if !progress.removing {
            let submitted = match self.load_optional(&mut tx, l).await? {
                Some(r) => Some(self.latest(&mut tx, &r).await?).filter(|s| s.kind != "prepared"),
                None => None,
            };
            match submitted {
                Some(s) if s.cleanup_requested => {}
                Some(_) => return Err(E::UnknownExecution),
                None => match crate::admission::live(&mut tx, l, now).await {
                    Err(AdmissionError::StaleFence | AdmissionError::Expired) => {}
                    Ok(_) => return Err(E::Conflict),
                    Err(_) => return Err(E::Storage),
                },
            }
            self.attempt_step(&mut tx, &plan, &progress, "removal_requested", None, now)
                .await?;
        }
        tx.commit().await?;
        self.attempt_client(
            &plan,
            super::super::credential_use::InfrastructureOperation::RemoveAttemptResources,
        )
        .await?
        .remove(&plan)
        .await?;
        let mut tx = self.identity.guard.store.pool.begin_immediate().await?;
        let progress = self.attempt_progress(&mut tx, &plan).await?;
        if !progress.removed {
            let now = self.identity.now()?;
            self.attempt_step(&mut tx, &plan, &progress, "removed", None, now)
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }
    /// Reads this attempt's role and secret at AWS again. Only the trial uses it.
    #[cfg(test)]
    pub(super) async fn confirm_attempt_resources(
        &self,
        l: &LeaseRef,
        role: &RoleArn,
        secret: &SecretArn,
    ) -> Result<(), E> {
        let mut tx = self.identity.guard.store.pool.begin().await?;
        let plan = self
            .attempt_plan(&mut tx, l)
            .await?
            .ok_or(E::UnknownExecution)?;
        let progress = self.attempt_progress(&mut tx, &plan).await?;
        tx.commit().await?;
        let made = progress.ready().ok_or(E::Revoked)?;
        if made.role != *role || made.secret != *secret {
            return Err(E::ScopeMismatch);
        }
        self.attempt_client(
            &plan,
            super::super::credential_use::InfrastructureOperation::InspectExecution,
        )
        .await?
        .confirm(&plan, made)
        .await
    }
}
#[cfg(test)]
mod tests {
    use super::{super::resources_fixture::Cloud, *};
    use serde_json::Value;

    fn covers(pattern: &str, value: &str) -> bool {
        let mut parts = pattern.split('*');
        let Some(mut rest) = value.strip_prefix(parts.next().unwrap()) else {
            return false;
        };
        let mut last = None;
        for part in parts {
            let Some(at) = rest.find(part) else {
                return false;
            };
            rest = &rest[at + part.len()..];
            last = Some(part);
        }
        rest.is_empty() || last == Some("")
    }
    fn list(v: &Value) -> Vec<&str> {
        match v {
            Value::Array(v) => v.iter().map(|v| v.as_str().unwrap()).collect(),
            v => vec![v.as_str().unwrap()],
        }
    }
    fn allows(policy: &Value, action: &str, resource: &str) -> bool {
        let matching = |effect: &str| {
            policy["Statement"].as_array().unwrap().iter().any(|s| {
                s["Effect"] == effect
                    && s.get("Action")
                        .is_some_and(|a| list(a).iter().any(|a| covers(a, action)))
                    && list(&s["Resource"]).iter().any(|r| covers(r, resource))
            })
        };
        matching("Allow") && !matching("Deny")
    }
    /// `deploy/aws-qualification` creates the same resources at AWS with other tools. What it
    /// proves there holds for the controller only while both describe the same thing.
    #[tokio::test]
    async fn the_test_at_aws_creates_what_the_controller_creates() {
        use serde_json::json;
        let e = super::super::super::sdk::tests::expected("task-a");
        let mut workload = e.workload.clone();
        (workload.task_role, workload.task_definition) =
            FargateWorkload::pattern(&workload.cluster).unwrap();
        workload.attempt_resources = Some(Box::new(AttemptResources {
            boundary: PolicyArn::parse("arn:aws:iam::123456789012:policy/rolvya-attempt-boundary")
                .unwrap(),
            controller: "https://[2001:db8::1]:8444/".into(),
        }));
        let p = Plan {
            format: 1,
            installation: e.installation.clone(),
            binding: e.binding.clone(),
            purpose: "verifier".into(),
            account_ref: e.account_ref.clone(),
            account_version: 1,
            workload: workload.clone(),
        };
        let cloud = Arc::new(Cloud::default());
        let sdk = resources_sdk::AttemptSdk::new(
            &p,
            super::super::super::sdk::tests::credentials(),
            cloud.clone().http(),
        )
        .unwrap();
        let made = sdk.create(&p).await.unwrap();
        let delivered = super::super::super::fixture::expected("task-a");
        let expires_at = delivered.authorized_at + 90;
        let until = aws_smithy_types::DateTime::from_secs(expires_at)
            .fmt(aws_smithy_types::date_time::Format::DateTime)
            .unwrap();
        let delivery = super::super::super::delivery::ProtectedDelivery {
            format: 1,
            execution: delivered,
            secret: made.secret.clone(),
            version_id: "a".repeat(32),
            expires_at,
        };

        let text = include_str!("../../../../../../../deploy/aws-qualification/attempt.json");
        let family = made.task_definition.family().to_owned();
        let filled = |part: &str, role: &str| {
            let whole: Value = serde_json::from_str(text).unwrap();
            let mut part = whole[part].to_string();
            part = part.replace("\"${command}\"", &json!(workload.command).to_string());
            for (name, value) in [
                ("account", "123456789012"),
                ("role", role),
                ("secret", made.secret.as_str()),
                ("family", &family),
                ("execution_role", workload.execution_role.as_str()),
                ("container", &workload.container),
                ("image", &workload.image),
                ("controller", "https://[2001:db8::1]:8444/"),
                ("work", "verifier-work"),
                ("tag", &p.identity().unwrap()),
                ("until", &until),
            ] {
                part = part.replace(&format!("${{{name}}}"), value);
            }
            serde_json::from_str::<Value>(&part).unwrap()
        };
        let role = made.role.as_str();
        let parsed = |text: &str| serde_json::from_str::<Value>(text).unwrap();
        {
            let state = cloud.0.lock().unwrap();
            let (created, policies) = state.roles.values().next().unwrap();
            let trust = parsed(&created["AssumeRolePolicyDocument"]);
            assert_eq!(filled("trust", role), trust);
            assert_eq!(created["Path"], "/rolvya/attempt/");
            assert_eq!(created["MaxSessionDuration"], "3600");
            assert_eq!(
                policies
                    .iter()
                    .map(|(n, d)| (n.as_str(), parsed(d)))
                    .collect::<Vec<_>>(),
                [("read-own-secret", filled("role_policy", role))]
            );
            let mut definition = state.definitions.values().next().unwrap().clone();
            for added in ["status", "taskDefinitionArn"] {
                definition.as_object_mut().unwrap().remove(added);
            }
            assert_eq!(filled("definition", role), definition);
        }
        assert_eq!(
            filled("secret_policy", delivery.task_role().as_str()),
            delivery.resource_policy().unwrap()
        );
    }
    /// The verifier's set differs from the coding one, and the permissions in
    /// `deploy/aws-worker` cover every call that the controller makes, and no more.
    #[tokio::test]
    async fn verifier_resources_fit_the_permissions_for_the_controller() {
        let e = super::super::super::sdk::tests::expected("task-a");
        let mut workload = e.workload.clone();
        (workload.task_role, workload.task_definition) =
            FargateWorkload::pattern(&workload.cluster).unwrap();
        workload.attempt_resources = Some(Box::new(AttemptResources {
            boundary: PolicyArn::parse("arn:aws:iam::123456789012:policy/rolvya-attempt-boundary")
                .unwrap(),
            controller: "https://controller.example:8444/".into(),
        }));
        workload.ephemeral_gib = 30;
        let plan = |purpose: &str| Plan {
            format: 1,
            installation: e.installation.clone(),
            binding: e.binding.clone(),
            purpose: purpose.into(),
            account_ref: e.account_ref.clone(),
            account_version: 1,
            workload: workload.clone(),
        };
        let p = plan("verifier");
        assert_ne!(p.name().unwrap(), plan("coding").name().unwrap());
        let cloud = Arc::new(Cloud::default());
        let sdk = resources_sdk::AttemptSdk::new(
            &p,
            super::super::super::sdk::tests::credentials(),
            cloud.clone().http(),
        )
        .unwrap();
        let made = sdk.create(&p).await.unwrap();
        let d = cloud
            .definition(&serde_json::json!({"taskDefinition":made.task_definition}))
            .1;
        assert_eq!(d["taskDefinition"]["volumes"][0]["name"], "verifier-work");
        assert_eq!(d["taskDefinition"]["ephemeralStorage"]["sizeInGiB"], 30);
        sdk.remove(&p).await.unwrap();
        assert_eq!(cloud.count(), (0, 0, 0));

        let read = |text: &str| serde_json::from_str::<Value>(text).unwrap();
        let controller = read(include_str!(
            "../../../../../../../deploy/aws-worker/controller-policy.json"
        ));
        let limit = read(include_str!(
            "../../../../../../../deploy/aws-worker/attempt-boundary.json"
        ));
        let mut calls = cloud.0.lock().unwrap().calls.clone();
        calls.extend(
            [
                "TagRole",
                "PassRole",
                "TagResource",
                "PutSecretValue",
                "PutResourcePolicy",
                "GetResourcePolicy",
                "ValidateResourcePolicy",
                "RunTask",
            ]
            .map(String::from),
        );
        for call in calls {
            let (service, resource) = match call.as_str() {
                "DescribeTaskDefinition" | "ListTaskDefinitions" | "DeregisterTaskDefinition" => {
                    ("ecs", "*")
                }
                c if c.contains("Role") => ("iam", made.role.as_str()),
                c if c.contains("Task") => ("ecs", made.task_definition.as_str()),
                _ => ("secretsmanager", made.secret.as_str()),
            };
            let action = format!("{service}:{call}");
            assert!(allows(&controller, &action, resource), "{action}");
            assert!(!allows(&limit, &action, resource), "{action}");
        }
        // AWS does not know the path of a missing role and checks the right for the bare
        // name. Every creation starts with this question.
        let missing = format!(
            "arn:aws:iam::123456789012:role/{}",
            made.role.as_str().rsplit('/').next().unwrap()
        );
        assert!(allows(&controller, "iam:GetRole", &missing));
        assert!(!allows(&controller, "iam:CreateRole", &missing));
        let get = "secretsmanager:GetSecretValue";
        assert!(allows(&limit, get, made.secret.as_str()));
        assert!(!allows(&controller, get, made.secret.as_str()));
        let other = "arn:aws:secretsmanager:eu-central-1:123456789012:secret:mail-AbCdEf";
        assert!(!allows(&limit, get, other));
        for (action, resource) in [
            ("iam:CreateRole", "arn:aws:iam::123456789012:role/admin"),
            ("iam:PassRole", "arn:aws:iam::123456789012:role/admin"),
            ("iam:DeleteRolePermissionsBoundary", made.role.as_str()),
            ("iam:AttachRolePolicy", made.role.as_str()),
            ("secretsmanager:DeleteSecret", other),
            ("lightsail:DeleteInstance", "*"),
        ] {
            assert!(!allows(&controller, action, resource), "{action}");
        }
    }
}
