//! PROD-04 host command that stores a GitHub App's private key and webhook secret in
//! the Secret Broker. It contacts no remote and activates nothing: GitHub access also
//! needs the Owner's consent to the returned versions and a live client.
use super::*;
use crate::controller_keys::github_app::{
    AppId, CredentialReference, GitError, GitHubInspection, GitHubRemote,
};
use crate::controller_keys::secret_broker::{
    self as broker, AdminRequest, PutSecret, RecordScope, SecretBroker, SecretValue, SecretVersion,
    github_consumer, github_intake as intake,
};
use crate::{PrincipalId, RequestId};
use rolvya_domain::ids::ProjectId;

const MAX_KEY_FILE: usize = 16384;

/// Names files, never their contents, so no secret passes through argv or stdin.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitHubAppIntake {
    pub project: String,
    pub request: String,
    pub app_id: i64,
    /// PKCS#1 PEM exactly as GitHub issues it, in a private file.
    pub private_key_file: PathBuf,
    /// 32 to 128 printable characters without a line break, in a private file.
    pub webhook_secret_file: PathBuf,
    /// Current versions to replace. Absent for the first intake.
    #[serde(default)]
    pub replace: Option<StoredVersions>,
}
#[derive(Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoredVersions {
    pub signing_key: u64,
    pub webhook_secret: u64,
}
/// Record references for the repository binding. They carry no secret.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct GitHubAppReferences {
    pub app_id: i64,
    pub signing_key: CredentialReference,
    pub webhook_secret: CredentialReference,
}
impl HostOperator {
    /// Everything is validated before the first write. The two records are stored one
    /// after the other; an interrupted intake is completed by repeating the request.
    pub async fn github_app_intake(
        &self,
        r: &GitHubAppIntake,
    ) -> Result<GitHubAppReferences, OperationError> {
        fn bad<E>(_: E) -> OperationError {
            OperationError::InvalidConfiguration
        }
        if self.config.is_offline_validation() {
            return Err(OperationError::InvalidConfiguration);
        }
        let project = ProjectId::new(&r.project).map_err(bad)?;
        let app = AppId::new(r.app_id).map_err(bad)?.get();
        let admin = |suffix: &str| -> Result<AdminRequest, OperationError> {
            Ok(AdminRequest {
                actor: PrincipalId::new(intake::HOST_OPERATOR).map_err(bad)?,
                request_id: RequestId::new(format!("{}-{suffix}", r.request)).map_err(bad)?,
            })
        };
        let requests = [admin("connection")?, admin("signing")?, admin("webhook")?];
        let expected = r
            .replace
            .map(|v| {
                Ok::<_, OperationError>([
                    SecretVersion::new(v.signing_key).map_err(bad)?,
                    SecretVersion::new(v.webhook_secret).map_err(bad)?,
                ])
            })
            .transpose()?;
        let pem = self.intake_file(&r.private_key_file, MAX_KEY_FILE)?;
        let signing = github_consumer::pkcs8_from_pem(&pem)
            .and_then(|der| github_consumer::signing_record(app, &der))
            .map_err(bad)?;
        drop(pem);
        let webhook = self.intake_file(&r.webhook_secret_file, 128)?;
        if webhook.len() < 32 || !webhook.iter().all(u8::is_ascii_graphic) {
            return Err(OperationError::InvalidConfiguration);
        }
        let mut c = self.store.pool.acquire().await?;
        if !external_authority_available(&mut c, &project).await? {
            return Err(OperationError::RecoveryRequired);
        }
        drop(c);
        let scope = intake::scope(&project, app).map_err(bad)?;
        let b = SecretBroker::open_github_intake(&self.bootstrap, scope.clone())
            .await
            .map_err(|_| OperationError::RecoveryRequired)?;
        let [connection, for_signing, for_webhook] = requests;
        if expected.is_none() {
            b.create_connection(&scope, &connection)
                .await
                .map_err(|_| OperationError::Unauthorized)?;
        }
        let mut references = Vec::with_capacity(2);
        for (index, ((record, purpose), administration, value)) in [
            (intake::SIGNING, for_signing, signing.as_bytes()),
            (intake::WEBHOOK, for_webhook, webhook.as_slice()),
        ]
        .into_iter()
        .enumerate()
        {
            let receipt = b
                .put_secret(
                    &PutSecret {
                        scope: RecordScope {
                            connection: scope.clone(),
                            record: broker::RecordId::new(record).map_err(bad)?,
                            purpose: broker::SecretPurpose::new(purpose).map_err(bad)?,
                        },
                        expected: expected.map(|v| v[index]),
                        administration,
                    },
                    SecretValue::new(value.to_vec()).map_err(bad)?,
                )
                .await
                .map_err(|_| OperationError::Unauthorized)?;
            references.push(CredentialReference {
                connection: scope.connection.as_str().into(),
                account: scope.account.as_str().into(),
                record: record.into(),
                version: receipt.version.get(),
            });
        }
        let webhook_secret = references.pop().ok_or(OperationError::Integrity)?;
        let signing_key = references.pop().ok_or(OperationError::Integrity)?;
        Ok(GitHubAppReferences {
            app_id: app,
            signing_key,
            webhook_secret,
        })
    }
    /// One read-only GitHub check of a project's consented repository binding, with the
    /// App, installation and repository this host's configuration names.
    pub async fn github_inspect(
        &self,
        project: &ProjectId,
    ) -> Result<GitHubInspection, OperationError> {
        let access = self
            .config
            .github
            .as_ref()
            .ok_or(OperationError::InvalidConfiguration)?;
        let refused = |e: GitError| match e {
            GitError::KeyUnavailable => OperationError::RecoveryRequired,
            GitError::Denied | GitError::Revoked | GitError::Expired => {
                OperationError::Unauthorized
            }
            GitError::Integrity => OperationError::Integrity,
            GitError::Storage | GitError::Busy => OperationError::Storage,
            _ => OperationError::Unavailable,
        };
        GitHubRemote::open_live(&self.bootstrap, access)
            .await
            .map_err(refused)?
            .inspect(project)
            .await
            .map_err(refused)
    }
    /// A private file outside every controller directory, so that no backup, asset
    /// or custody directory ends up holding the plaintext key.
    pub(super) fn intake_file(
        &self,
        path: &Path,
        limit: usize,
    ) -> Result<Zeroizing<Vec<u8>>, OperationError> {
        if !config::normalized(path)
            || self
                .config
                .protected_directories()?
                .iter()
                .any(|d| path.starts_with(d))
        {
            return Err(OperationError::InvalidConfiguration);
        }
        files::private_file(path, limit)
    }
}
