//! RC-04 browser consent to a provider connection. The credential is supplied
//! on the controller host (never here). The Owner prepares the exact change,
//! approves it through the shared fresh-proof ceremony, then requests
//! verification by the installed entitlement verifier (`Unavailable` in
//! production).
use super::super::owner::{OwnerAction, PanelActionKind};
use super::budget::ActionProposal;
use super::*;
use crate::controller_keys::provider_accounts::{
    ConnectionChange, ConnectionId, ProviderVerificationRequest,
};
use rolvya_domain::ids::ProjectId;
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct ProviderProposal {
    proposal: String,
    digest: String,
    confirm: bool,
}
impl ActionProposal for ProviderProposal {
    const KIND: PanelActionKind = PanelActionKind::ProviderConnection;
    fn action(&self) -> Result<OwnerAction, AuthError> {
        if !self.confirm {
            return Err(AuthError::InvalidInput);
        }
        OwnerAction::provider_connection(&self.proposal, &self.digest)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PrepareInput {
    change: ConnectionChange,
    confirm: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct VerifyInput {
    connection: String,
    expected_version: i64,
    evidence: String,
}

impl HumanBrowserServer {
    pub(super) async fn provider_prepare(
        &self,
        h: &SessionHandle,
        p: &ProjectId,
        input: PrepareInput,
        c: &BrowserContext,
    ) -> Result<Response<Body>, AuthError> {
        if !input.confirm {
            return Err(AuthError::InvalidInput);
        }
        let action = self
            .auth
            .prepare_provider_connection(h, p, &input.change, c)
            .await?;
        let (proposal, digest) = action.provider_proposal().ok_or(AuthError::Storage)?;
        Ok(json(
            StatusCode::OK,
            &serde_json::json!({"schema":1,"state":"prepared","proposal":proposal,"digest":digest}),
        ))
    }
    pub(super) async fn provider_verify(
        &self,
        h: &SessionHandle,
        p: &ProjectId,
        input: VerifyInput,
        c: &BrowserContext,
    ) -> Result<Response<Body>, AuthError> {
        let registry = self.provider.as_ref().ok_or(AuthError::Unavailable)?;
        let request = ProviderVerificationRequest {
            connection: ConnectionId::parse(input.connection)
                .map_err(|_| AuthError::InvalidInput)?,
            expected_version: input.expected_version,
            evidence: crate::finance::EvidenceRef::new(input.evidence)
                .map_err(|_| AuthError::InvalidInput)?,
        };
        self.auth
            .verify_provider_account(h, p, &request, registry, c)
            .await?;
        Ok(json(
            StatusCode::OK,
            &serde_json::json!({"schema":1,"state":"verified"}),
        ))
    }
}
