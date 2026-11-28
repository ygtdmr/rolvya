//! RC-04 offline-validation host intake. Compiled only with the
//! `offline-validation` feature. The operator supplies the offline credential
//! on the controller host (stdin); it never transits a browser. The Owner then
//! consents to the exact connection through the panel exact-action ceremony.
use super::*;
use crate::controller_keys::provider_accounts::{
    ConnectionDraft, ConnectionId, CredentialReference,
};
use crate::controller_keys::secret_broker::{
    self as broker, AdminRequest, ConnectionScope, PutSecret, RecordScope, SecretBroker,
    SecretValue, offline::OFFLINE_OPERATOR,
};
use crate::{PrincipalId, RequestId};
use rolvya_domain::{ids::ProjectId, plan::AccessMode};

pub const PROVIDER: &str = "offline-model-provider";
pub const ACCOUNT: &str = "offline-model-account";
const RECORD: &str = "offline-credential";
const PURPOSE: &str = "offline-model";
const INTEGRATION: &str = "offline-integration";
const DEPLOYMENT: &str = "offline-deployment";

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
}
