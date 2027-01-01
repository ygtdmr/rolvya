//! The AWS calls behind `resources`. Every resource is read back and compared before it
//! counts as created, and its tags are compared before anything is deleted.
use super::{
    resources::{Created, Plan},
    *,
};
use aws_config::{BehaviorVersion, Region, SdkConfig, retry::RetryConfig, timeout::TimeoutConfig};
use aws_credential_types::provider::SharedCredentialsProvider;
use aws_sdk_ecs::{error::ProvideErrorMetadata, types as ecs};
use aws_smithy_runtime_api::client::{http::SharedHttpClient, result::SdkError};
use serde_json::{Value, json};
use std::{collections::HashMap, time::Duration};

const PATH: &str = "/rolvya/attempt/";
const POLICY: &str = "read-own-secret";
const TAG: &str = "rolvya-attempt";
/// More revisions than this mean that something else registers under the name.
const REVISIONS: usize = 10;

pub(super) struct AttemptSdk {
    iam: aws_sdk_iam::Client,
    secrets: aws_sdk_secretsmanager::Client,
    ecs: aws_sdk_ecs::Client,
    names: Names,
}
struct Names {
    tag: String,
    role: String,
    secret: String,
    family: String,
}
/// `None` when AWS says that the resource does not exist.
fn existing<T, F: ProvideErrorMetadata, R>(
    result: Result<T, SdkError<F, R>>,
    missing: &str,
) -> Result<Option<T>, E> {
    match result {
        Ok(v) => Ok(Some(v)),
        Err(e) => match e.as_service_error().and_then(|e| e.code()) {
            Some(code) if code == missing => Ok(None),
            code => Err(super::super::sdk::service_error(code)),
        },
    }
}
fn done<T, F: ProvideErrorMetadata, R>(result: Result<T, SdkError<F, R>>) -> Result<T, E> {
    existing(result, "")?.ok_or(E::Transient)
}
/// IAM returns policy documents percent-encoded.
fn document(text: &str) -> Result<Value, E> {
    let text = percent_encoding::percent_decode_str(text)
        .decode_utf8()
        .map_err(|_| E::Integrity)?;
    serde_json::from_str(&text).map_err(|_| E::Integrity)
}
fn trust(w: &FargateWorkload) -> Value {
    let account = w.cluster.account();
    json!({"Version":"2012-10-17","Statement":[{"Effect":"Allow",
        "Principal":{"Service":"ecs-tasks.amazonaws.com"},"Action":"sts:AssumeRole",
        "Condition":{"StringEquals":{"aws:SourceAccount":account},
            "ArnLike":{"aws:SourceArn":format!("arn:{}:ecs:{}:{}:*", w.cluster.partition().id(), w.cluster.region(), account.as_str())}}}]})
}
fn own_secret(secret: &SecretArn) -> Value {
    json!({"Version":"2012-10-17","Statement":[{"Effect":"Allow","Action":"secretsmanager:GetSecretValue","Resource":secret}]})
}
impl AttemptSdk {
    pub fn new(
        p: &Plan,
        credentials: aws_credential_types::Credentials,
        http: SharedHttpClient,
    ) -> Result<Self, E> {
        let config = SdkConfig::builder()
            .behavior_version(BehaviorVersion::latest())
            .region(Region::new(p.workload.cluster.region().to_owned()))
            .credentials_provider(SharedCredentialsProvider::new(credentials))
            .http_client(http)
            .retry_config(RetryConfig::disabled())
            .timeout_config(
                TimeoutConfig::builder()
                    .connect_timeout(Duration::from_secs(2))
                    .operation_attempt_timeout(Duration::from_secs(4))
                    .operation_timeout(Duration::from_secs(4))
                    .build(),
            )
            .build();
        let name = p.name()?;
        Ok(Self {
            iam: aws_sdk_iam::Client::new(&config),
            secrets: aws_sdk_secretsmanager::Client::new(&config),
            ecs: aws_sdk_ecs::Client::new(&config),
            names: Names {
                tag: p.identity()?,
                role: format!("{ATTEMPT_PREFIX}{name}"),
                secret: format!("rolvya/attempt/{name}"),
                family: format!("{ATTEMPT_PREFIX}{name}"),
            },
        })
    }
    pub async fn create(&self, p: &Plan) -> Result<Created, E> {
        let role = self.role(&p.workload).await?;
        let secret = self.secret(&p.workload).await?;
        self.role_policy(&secret).await?;
        let task_definition = self.definition(p, &role, &secret).await?;
        Ok(Created {
            role,
            secret,
            task_definition,
        })
    }
    async fn find_role(&self) -> Result<Option<aws_sdk_iam::types::Role>, E> {
        let found = existing(
            self.iam.get_role().role_name(&self.names.role).send().await,
            "NoSuchEntity",
        )?;
        let Some(found) = found else { return Ok(None) };
        let role = found.role().ok_or(E::Integrity)?.clone();
        if role.role_name() != self.names.role
            || role.path() != PATH
            || !role
                .tags()
                .iter()
                .any(|t| t.key() == TAG && t.value() == self.names.tag)
        {
            return Err(E::Conflict);
        }
        Ok(Some(role))
    }
    async fn role(&self, w: &FargateWorkload) -> Result<RoleArn, E> {
        let limit = w.attempt_resources.as_ref().ok_or(E::IsolationMismatch)?;
        let role = match self.find_role().await? {
            Some(role) => role,
            None => {
                let tag = aws_sdk_iam::types::Tag::builder()
                    .key(TAG)
                    .value(&self.names.tag)
                    .build()
                    .map_err(|_| E::InvalidInput)?;
                done(
                    self.iam
                        .create_role()
                        .path(PATH)
                        .role_name(&self.names.role)
                        .assume_role_policy_document(trust(w).to_string())
                        .permissions_boundary(limit.boundary.as_str())
                        .max_session_duration(3600)
                        .tags(tag)
                        .send()
                        .await,
                )?;
                // A new role can be invisible for a moment; the caller asks again.
                self.find_role().await?.ok_or(E::Transient)?
            }
        };
        self.checked_role(&role, w).await
    }
    /// Only ECS tasks of this account may take the role, and it has its limit.
    async fn checked_role(
        &self,
        role: &aws_sdk_iam::types::Role,
        w: &FargateWorkload,
    ) -> Result<RoleArn, E> {
        let limit = w.attempt_resources.as_ref().ok_or(E::IsolationMismatch)?;
        let arn = RoleArn::parse(role.arn())?;
        if arn.account() != w.cluster.account()
            || arn.partition() != w.cluster.partition()
            || role.max_session_duration() != Some(3600)
            || role
                .permissions_boundary()
                .and_then(|b| b.permissions_boundary_arn())
                != Some(limit.boundary.as_str())
            || document(role.assume_role_policy_document().ok_or(E::Integrity)?)? != trust(w)
        {
            return Err(E::RoleMismatch);
        }
        let attached = done(
            self.iam
                .list_attached_role_policies()
                .role_name(&self.names.role)
                .send()
                .await,
        )?;
        if !attached.attached_policies().is_empty() || attached.is_truncated() {
            return Err(E::RoleMismatch);
        }
        Ok(arn)
    }
    async fn role_policy(&self, secret: &SecretArn) -> Result<(), E> {
        done(
            self.iam
                .put_role_policy()
                .role_name(&self.names.role)
                .policy_name(POLICY)
                .policy_document(own_secret(secret).to_string())
                .send()
                .await,
        )?;
        self.checked_role_policy(secret).await
    }
    /// The role may read exactly this secret and do nothing else.
    async fn checked_role_policy(&self, secret: &SecretArn) -> Result<(), E> {
        let named = done(
            self.iam
                .list_role_policies()
                .role_name(&self.names.role)
                .send()
                .await,
        )?;
        if named.is_truncated() || named.policy_names().iter().any(|n| n != POLICY) {
            return Err(E::RoleMismatch);
        }
        let actual = existing(
            self.iam
                .get_role_policy()
                .role_name(&self.names.role)
                .policy_name(POLICY)
                .send()
                .await,
            "NoSuchEntity",
        )?
        .ok_or(E::Transient)?;
        if document(actual.policy_document())? != own_secret(secret) {
            return Err(E::RoleMismatch);
        }
        Ok(())
    }
    /// Reads role, limit, policies and secret again and creates nothing. Only the trial at
    /// AWS relies on it, see `trial`.
    #[cfg(test)]
    pub async fn confirm(&self, p: &Plan, made: &Created) -> Result<(), E> {
        let role = self.find_role().await?.ok_or(E::Revoked)?;
        if self.checked_role(&role, &p.workload).await? != made.role {
            return Err(E::RoleMismatch);
        }
        self.checked_role_policy(&made.secret).await?;
        let secret = self.find_secret().await?.ok_or(E::Revoked)?;
        if secret.arn() != Some(made.secret.as_str()) || secret.deleted_date().is_some() {
            return Err(E::SecureDeliveryUnverified);
        }
        Ok(())
    }
    async fn find_secret(
        &self,
    ) -> Result<Option<aws_sdk_secretsmanager::operation::describe_secret::DescribeSecretOutput>, E>
    {
        let found = existing(
            self.secrets
                .describe_secret()
                .secret_id(&self.names.secret)
                .send()
                .await,
            "ResourceNotFoundException",
        )?;
        if let Some(s) = &found
            && (s.name() != Some(self.names.secret.as_str())
                || !s
                    .tags()
                    .iter()
                    .any(|t| t.key() == Some(TAG) && t.value() == Some(self.names.tag.as_str())))
        {
            return Err(E::Conflict);
        }
        Ok(found)
    }
    async fn secret(&self, w: &FargateWorkload) -> Result<SecretArn, E> {
        let secret = match self.find_secret().await? {
            Some(secret) => secret,
            None => {
                done(
                    self.secrets
                        .create_secret()
                        .name(&self.names.secret)
                        .tags(
                            aws_sdk_secretsmanager::types::Tag::builder()
                                .key(TAG)
                                .value(&self.names.tag)
                                .build(),
                        )
                        .send()
                        .await,
                )?;
                self.find_secret().await?.ok_or(E::Transient)?
            }
        };
        let arn = SecretArn::parse(secret.arn().ok_or(E::Integrity)?)?;
        // It starts empty: only the protected delivery ever writes a value.
        if arn.account() != w.cluster.account()
            || arn.partition() != w.cluster.partition()
            || arn.region() != w.cluster.region()
            || secret.deleted_date().is_some()
            || secret.rotation_enabled() == Some(true)
            || secret
                .version_ids_to_stages()
                .is_some_and(|v| !v.is_empty())
        {
            return Err(E::SecureDeliveryUnverified);
        }
        Ok(arn)
    }
    async fn revisions(
        &self,
        status: ecs::TaskDefinitionStatus,
    ) -> Result<Vec<TaskDefinitionArn>, E> {
        let found = done(
            self.ecs
                .list_task_definitions()
                .family_prefix(&self.names.family)
                .status(status)
                .send()
                .await,
        )?;
        if found.next_token().is_some() || found.task_definition_arns().len() > REVISIONS {
            return Err(E::ResourceLimit);
        }
        found
            .task_definition_arns()
            .iter()
            .map(|a| {
                let a = TaskDefinitionArn::parse(a)?;
                if a.family() != self.names.family {
                    return Err(E::ScopeMismatch);
                }
                Ok(a)
            })
            .collect()
    }
    async fn own_definition(&self, a: &TaskDefinitionArn) -> Result<ecs::TaskDefinition, E> {
        let found = done(
            self.ecs
                .describe_task_definition()
                .task_definition(a.as_str())
                .include(ecs::TaskDefinitionField::Tags)
                .send()
                .await,
        )?;
        if !found
            .tags()
            .iter()
            .any(|t| t.key() == Some(TAG) && t.value() == Some(self.names.tag.as_str()))
        {
            return Err(E::Conflict);
        }
        found.task_definition.ok_or(E::TaskDefinitionMismatch)
    }
    async fn definition(
        &self,
        p: &Plan,
        role: &RoleArn,
        secret: &SecretArn,
    ) -> Result<TaskDefinitionArn, E> {
        let found = self.revisions(ecs::TaskDefinitionStatus::Active).await?;
        let arn = match found.as_slice() {
            [] => self.register(p, role, secret).await?,
            [one] => one.clone(),
            _ => return Err(E::Conflict),
        };
        let used = p.workload.for_attempt(role, &arn)?;
        let d = self.own_definition(&arn).await?;
        super::sdk::check_definition(&d, &used, p.purpose == "verifier")?;
        super::sdk::check_labels(&d, &used, secret)?;
        Ok(arn)
    }
    async fn register(
        &self,
        p: &Plan,
        role: &RoleArn,
        secret: &SecretArn,
    ) -> Result<TaskDefinitionArn, E> {
        let w = &p.workload;
        let work = match (p.purpose.as_str(), w.coding_isolation.is_some()) {
            ("verifier", _) => Some("verifier-work"),
            (_, true) => Some("coding-work"),
            _ => None,
        };
        let mut container = ecs::ContainerDefinition::builder()
            .name(&w.container)
            .image(&w.image)
            .essential(true)
            .user(&w.user)
            .privileged(false)
            .readonly_root_filesystem(true)
            .set_command(Some(w.command.clone()))
            .set_docker_labels(Some(labels(w, secret)?))
            .linux_parameters(
                ecs::LinuxParameters::builder()
                    .init_process_enabled(true)
                    .capabilities(ecs::KernelCapabilities::builder().drop("ALL").build())
                    .build(),
            );
        if let Some(work) = work {
            container = container.mount_points(
                ecs::MountPoint::builder()
                    .source_volume(work)
                    .container_path("/workspace")
                    .read_only(false)
                    .build(),
            );
        }
        let mut request = self
            .ecs
            .register_task_definition()
            .family(&self.names.family)
            .task_role_arn(role.as_str())
            .execution_role_arn(w.execution_role.as_str())
            .network_mode(ecs::NetworkMode::Awsvpc)
            .requires_compatibilities(ecs::Compatibility::Fargate)
            .cpu(w.cpu_units.to_string())
            .memory(w.memory_mib.to_string())
            .runtime_platform(
                ecs::RuntimePlatform::builder()
                    .operating_system_family(ecs::OsFamily::Linux)
                    .cpu_architecture(ecs::CpuArchitecture::from(w.architecture.as_str()))
                    .build(),
            )
            .container_definitions(container.build())
            .tags(ecs::Tag::builder().key(TAG).value(&self.names.tag).build());
        if let Some(work) = work {
            request = request.volumes(ecs::Volume::builder().name(work).build());
        }
        // 20 GiB is the default and cannot be asked for.
        if w.ephemeral_gib > 20 {
            request = request.ephemeral_storage(
                ecs::EphemeralStorage::builder()
                    .size_in_gib(w.ephemeral_gib as i32)
                    .build(),
            );
        }
        let made = done(request.send().await)?;
        let arn = TaskDefinitionArn::parse(
            made.task_definition()
                .and_then(|d| d.task_definition_arn())
                .ok_or(E::TaskDefinitionMismatch)?,
        )?;
        if arn.family() != self.names.family {
            return Err(E::ScopeMismatch);
        }
        Ok(arn)
    }
    /// The definition goes first, so nothing can start with a half-removed set.
    pub async fn remove(&self, _: &Plan) -> Result<(), E> {
        for a in self.revisions(ecs::TaskDefinitionStatus::Active).await? {
            self.own_definition(&a).await?;
            done(
                self.ecs
                    .deregister_task_definition()
                    .task_definition(a.as_str())
                    .send()
                    .await,
            )?;
        }
        let old = self.revisions(ecs::TaskDefinitionStatus::Inactive).await?;
        for a in &old {
            self.own_definition(a).await?;
        }
        if !old.is_empty() {
            let gone = done(
                self.ecs
                    .delete_task_definitions()
                    .set_task_definitions(Some(old.into_iter().map(String::from).collect()))
                    .send()
                    .await,
            )?;
            if !gone.failures().is_empty() {
                return Err(E::Transient);
            }
        }
        if self.find_secret().await?.is_some() {
            existing(
                self.secrets
                    .delete_secret()
                    .secret_id(&self.names.secret)
                    .force_delete_without_recovery(true)
                    .send()
                    .await,
                "ResourceNotFoundException",
            )?;
        }
        if self.find_role().await?.is_some() {
            existing(
                self.iam
                    .delete_role_policy()
                    .role_name(&self.names.role)
                    .policy_name(POLICY)
                    .send()
                    .await,
                "NoSuchEntity",
            )?;
            existing(
                self.iam
                    .delete_role()
                    .role_name(&self.names.role)
                    .send()
                    .await,
                "NoSuchEntity",
            )?;
        }
        Ok(())
    }
}
/// Where the task finds its controller and its secret.
pub(super) fn labels(
    w: &FargateWorkload,
    secret: &SecretArn,
) -> Result<HashMap<String, String>, E> {
    let controller = &w
        .attempt_resources
        .as_ref()
        .ok_or(E::IsolationMismatch)?
        .controller;
    Ok([
        (task_loader::CONTROLLER_LABEL, controller.as_str()),
        (task_loader::SECRET_LABEL, secret.as_str()),
    ]
    .map(|(k, v)| (k.to_owned(), v.to_owned()))
    .into())
}
