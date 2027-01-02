//! ADR 0059 host command that stores the API key of the configured model account in
//! the Secret Broker. It contacts nobody and activates nothing.
use super::*;
use crate::controller_keys::secret_broker::{
    AdminRequest, PutSecret, SecretBroker, SecretValue, SecretVersion,
    github_intake::HOST_OPERATOR, model_intake as intake,
};
use crate::{PrincipalId, RequestId};
use rolvya_domain::ids::ProjectId;

/// Names a file, never its contents, so the key does not pass through argv or stdin.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelKeyIntake {
    pub project: String,
    pub request: String,
    /// The key on one line, in a private file.
    pub key_file: PathBuf,
    /// Current version to replace. Absent for the first intake.
    #[serde(default)]
    pub replace: Option<u64>,
}
/// It carries no secret.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct ModelKeyReference {
    pub provider: String,
    pub account: String,
    pub version: u64,
}
/// The form of an ordinary API key. An admin key can manage the whole organization,
/// so it is refused.
pub(in crate::controller_keys) fn api_key(raw: &[u8]) -> Option<&[u8]> {
    let key = raw.strip_suffix(b"\n").unwrap_or(raw);
    let key = key.strip_suffix(b"\r").unwrap_or(key);
    ((40..=256).contains(&key.len())
        && key.starts_with(b"sk-ant-")
        && !key.starts_with(b"sk-ant-admin")
        && key
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(b)))
    .then_some(key)
}
impl HostOperator {
    /// Everything is validated before the first write; an interrupted intake is
    /// completed by repeating the request.
    pub async fn model_key_intake(
        &self,
        r: &ModelKeyIntake,
    ) -> Result<ModelKeyReference, OperationError> {
        fn bad<E>(_: E) -> OperationError {
            OperationError::InvalidConfiguration
        }
        let access = self
            .config
            .model
            .as_ref()
            .ok_or(OperationError::InvalidConfiguration)?;
        let project = ProjectId::new(&r.project).map_err(bad)?;
        let scope = intake::scope(&project, &access.provider, &access.account).map_err(bad)?;
        let admin = |suffix: &str| -> Result<AdminRequest, OperationError> {
            Ok(AdminRequest {
                actor: PrincipalId::new(HOST_OPERATOR).map_err(bad)?,
                request_id: RequestId::new(format!("{}-{suffix}", r.request)).map_err(bad)?,
            })
        };
        let (connection, administration) = (admin("connection")?, admin("key")?);
        let expected = r.replace.map(SecretVersion::new).transpose().map_err(bad)?;
        let raw = self.intake_file(&r.key_file, 512)?;
        let key = api_key(&raw).ok_or(OperationError::InvalidConfiguration)?;
        let value = SecretValue::new(key.to_vec()).map_err(bad)?;
        drop(raw);
        let mut c = self.store.pool.acquire().await?;
        if !external_authority_available(&mut c, &project).await? {
            return Err(OperationError::RecoveryRequired);
        }
        drop(c);
        let b = SecretBroker::open_model_intake(&self.bootstrap, scope.connection.clone())
            .await
            .map_err(|_| OperationError::RecoveryRequired)?;
        if expected.is_none() {
            b.create_connection(&scope.connection, &connection)
                .await
                .map_err(|_| OperationError::Unauthorized)?;
        }
        let receipt = b
            .put_secret(
                &PutSecret {
                    scope,
                    expected,
                    administration,
                },
                value,
            )
            .await
            .map_err(|_| OperationError::Unauthorized)?;
        Ok(ModelKeyReference {
            provider: access.provider.clone(),
            account: access.account.clone(),
            version: receipt.version.get(),
        })
    }
}
