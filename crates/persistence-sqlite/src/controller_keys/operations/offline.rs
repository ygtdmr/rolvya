//! RC-04 offline-validation host intake. Compiled only with the
//! `offline-validation` feature. The operator supplies the offline credential
//! on the controller host (stdin); it never transits a browser. The Owner then
//! consents to the exact connection through the panel exact-action ceremony.
use super::*;
use crate::controller_keys::github_app::{RepositoryBinding, offline as github};
use crate::controller_keys::provider_accounts::{
    ConnectionDraft, ConnectionId, CredentialReference,
};
use crate::controller_keys::secret_broker::{
    self as broker, AdminRequest, ConnectionScope, PutSecret, RecordScope, SecretBroker,
    SecretValue, offline::OFFLINE_OPERATOR,
};
use crate::controller_keys::worker_auth::aws_fargate::{AccountEnrollment, offline as aws};
use crate::{PrincipalId, RequestId};
use rolvya_domain::{ids::ProjectId, plan::AccessMode};

pub const PROVIDER: &str = "offline-model-provider";
pub const ACCOUNT: &str = "offline-model-account";
const RECORD: &str = "offline-credential";
const PURPOSE: &str = "offline-model";
const INTEGRATION: &str = "offline-integration";
const DEPLOYMENT: &str = "offline-deployment";
/// Simulated credential and enrollment lifetime (seconds).
const AWS_LIFETIME: i64 = 86_400;
/// Simulated repository binding lifetime (seconds).
const BINDING_LIFETIME: i64 = 86_400;

impl HostOperator {
    /// Store the offline credential for `project` and return the exact
    /// connection draft the Owner may then approve. Idempotent per request id.
    pub async fn offline_provider_intake(
        &self,
        project: &ProjectId,
        request: &RequestId,
        secret: SecretValue,
    ) -> Result<ConnectionDraft, OperationError> {
        if !self.config.is_offline_validation() {
            return Err(OperationError::InvalidConfiguration);
        }
        fn bad<E>(_: E) -> OperationError {
            OperationError::InvalidConfiguration
        }
        let b = SecretBroker::open_offline(&self.bootstrap)
            .await
            .map_err(|_| OperationError::RecoveryRequired)?;
        let scope = ConnectionScope {
            project: project.clone(),
            connection: broker::ConnectionId::new(crate::offline::CONNECTION).map_err(bad)?,
            account: broker::AccountId::new(ACCOUNT).map_err(bad)?,
            provider: broker::ProviderId::new(PROVIDER).map_err(bad)?,
            mode: broker::ProviderMode::ApiKey,
        };
        let admin = |suffix: &str| -> Result<AdminRequest, OperationError> {
            Ok(AdminRequest {
                actor: PrincipalId::new(OFFLINE_OPERATOR).map_err(bad)?,
                request_id: RequestId::new(format!("{}-{suffix}", request.as_str()))
                    .map_err(bad)?,
            })
        };
        b.create_connection(&scope, &admin("connection")?)
            .await
            .map_err(|_| OperationError::Unauthorized)?;
        let receipt = b
            .put_secret(
                &PutSecret {
                    scope: RecordScope {
                        connection: scope,
                        record: broker::RecordId::new(RECORD).map_err(bad)?,
                        purpose: broker::SecretPurpose::new(PURPOSE).map_err(bad)?,
                    },
                    expected: None,
                    administration: admin("secret")?,
                },
                secret,
            )
            .await
            .map_err(|_| OperationError::Unauthorized)?;
        Ok(ConnectionDraft {
            id: ConnectionId::parse(crate::offline::CONNECTION.to_owned()).map_err(bad)?,
            provider: PROVIDER.into(),
            account: ACCOUNT.into(),
            mode: AccessMode::ApiKey,
            integration: INTEGRATION.into(),
            deployment: DEPLOYMENT.into(),
            credential: CredentialReference {
                connection: crate::offline::CONNECTION.into(),
                account: ACCOUNT.into(),
                provider: PROVIDER.into(),
                record: RECORD.into(),
                purpose: PURPOSE.into(),
                version: i64::try_from(receipt.version.get())
                    .map_err(|_| OperationError::Integrity)?,
            },
            models: vec![crate::offline::MODEL.into()],
        })
    }
    /// Generate and store the simulator's AWS controller record for `project`
    /// and return the exact account enrollments the Owner may then approve, one
    /// per offline task and one per coding task's independent verifier. The
    /// credential is generated here, so no real AWS key
    /// can be supplied. A repeated intake is refused.
    pub async fn offline_aws_intake(
        &self,
        project: &ProjectId,
        request: &RequestId,
    ) -> Result<Vec<AccountEnrollment>, OperationError> {
        if !self.config.is_offline_validation() {
            return Err(OperationError::InvalidConfiguration);
        }
        fn bad<E>(_: E) -> OperationError {
            OperationError::InvalidConfiguration
        }
        let b = SecretBroker::open_offline(&self.bootstrap)
            .await
            .map_err(|_| OperationError::RecoveryRequired)?;
        let scope = ConnectionScope {
            project: project.clone(),
            connection: broker::ConnectionId::new(aws::CONNECTION).map_err(bad)?,
            account: broker::AccountId::new(aws::ACCOUNT).map_err(bad)?,
            provider: broker::ProviderId::new("aws").map_err(bad)?,
            mode: broker::ProviderMode::ApiKey,
        };
        let admin = |suffix: &str| -> Result<AdminRequest, OperationError> {
            Ok(AdminRequest {
                actor: PrincipalId::new(OFFLINE_OPERATOR).map_err(bad)?,
                request_id: RequestId::new(format!("{}-{suffix}", request.as_str()))
                    .map_err(bad)?,
            })
        };
        let mut random = zeroize::Zeroizing::new([0u8; 32]);
        getrandom::fill(&mut *random).map_err(|_| OperationError::Unavailable)?;
        let valid_until = now()?
            .checked_add(AWS_LIFETIME)
            .ok_or(OperationError::Integrity)?;
        let credential = zeroize::Zeroizing::new(
            serde_json::json!({
                "format":1,
                "account_id":aws::ACCOUNT,
                "access_key_id":format!("{}simulated-controller", aws::ACCESS_KEY_PREFIX),
                "secret_access_key":hex(&random[..]),
                "session_token":null,
                "expires_at":valid_until,
            })
            .to_string(),
        );
        b.create_connection(&scope, &admin("connection")?)
            .await
            .map_err(|_| OperationError::Unauthorized)?;
        let receipt = b
            .put_secret(
                &PutSecret {
                    scope: RecordScope {
                        connection: scope,
                        record: broker::RecordId::new(aws::RECORD).map_err(bad)?,
                        purpose: broker::SecretPurpose::new(aws::PURPOSE).map_err(bad)?,
                    },
                    expected: None,
                    administration: admin("secret")?,
                },
                SecretValue::new(credential.as_bytes().to_vec()).map_err(bad)?,
            )
            .await
            .map_err(|_| OperationError::Unauthorized)?;
        let version =
            i64::try_from(receipt.version.get()).map_err(|_| OperationError::Integrity)?;
        crate::offline::TASKS
            .iter()
            .map(|task| {
                aws::enrollment(
                    project,
                    &rolvya_domain::ids::TaskId::new(*task).map_err(bad)?,
                    version,
                    valid_until,
                )
                .map_err(bad)
            })
            .chain(crate::offline::coding_tasks().map(|task| {
                aws::verifier_enrollment(
                    project,
                    &rolvya_domain::ids::TaskId::new(task).map_err(bad)?,
                    version,
                    valid_until,
                )
                .map_err(bad)
            }))
            .collect()
    }
    /// Store the GitHub simulator's App signing key (base64 PKCS#8 RSA, supplied by the
    /// operator and never sent anywhere) with a generated webhook secret, and
    /// return the exact repository binding the Owner may then approve. A
    /// repeated intake is refused.
    pub async fn offline_git_intake(
        &self,
        project: &ProjectId,
        request: &RequestId,
        pkcs8: zeroize::Zeroizing<String>,
    ) -> Result<RepositoryBinding, OperationError> {
        if !self.config.is_offline_validation() {
            return Err(OperationError::InvalidConfiguration);
        }
        fn bad<E>(_: E) -> OperationError {
            OperationError::InvalidConfiguration
        }
        let signing = github::signing_record(&pkcs8).map_err(bad)?;
        let b = SecretBroker::open_offline(&self.bootstrap)
            .await
            .map_err(|_| OperationError::RecoveryRequired)?;
        let scope = ConnectionScope {
            project: project.clone(),
            connection: broker::ConnectionId::new(github::CONNECTION).map_err(bad)?,
            account: broker::AccountId::new(github::ACCOUNT).map_err(bad)?,
            provider: broker::ProviderId::new("github").map_err(bad)?,
            mode: broker::ProviderMode::ApiKey,
        };
        let admin = |suffix: &str| -> Result<AdminRequest, OperationError> {
            Ok(AdminRequest {
                actor: PrincipalId::new(OFFLINE_OPERATOR).map_err(bad)?,
                request_id: RequestId::new(format!("{}-{suffix}", request.as_str()))
                    .map_err(bad)?,
            })
        };
        let mut random = zeroize::Zeroizing::new([0u8; 32]);
        getrandom::fill(&mut *random).map_err(|_| OperationError::Unavailable)?;
        let webhook = zeroize::Zeroizing::new(hex(&random[..]));
        b.create_connection(&scope, &admin("connection")?)
            .await
            .map_err(|_| OperationError::Unauthorized)?;
        let mut versions = [0; 2];
        for (version, (record, purpose, value)) in versions.iter_mut().zip([
            (github::SIGNING_RECORD, "github-app-signing", &signing),
            (github::WEBHOOK_RECORD, "github-webhook", &webhook),
        ]) {
            let receipt = b
                .put_secret(
                    &PutSecret {
                        scope: RecordScope {
                            connection: scope.clone(),
                            record: broker::RecordId::new(record).map_err(bad)?,
                            purpose: broker::SecretPurpose::new(purpose).map_err(bad)?,
                        },
                        expected: None,
                        administration: admin(record)?,
                    },
                    SecretValue::new(value.as_bytes().to_vec()).map_err(bad)?,
                )
                .await
                .map_err(|_| OperationError::Unauthorized)?;
            *version = receipt.version.get();
        }
        let valid_until = now()?
            .checked_add(BINDING_LIFETIME)
            .ok_or(OperationError::Integrity)?;
        github::binding(project, versions[0], versions[1], valid_until).map_err(bad)
    }
}
