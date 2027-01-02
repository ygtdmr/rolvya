//! ADR 0059 `…/model-access`: the configured model account and the permit for its paid
//! calls. The key is supplied on the controller host, never here.
use super::super::owner::activity::ArchiveRead;
use super::super::owner::{OwnerAction, PanelActionKind};
use super::budget::ActionProposal;
use super::*;
use crate::controller_keys::provider_accounts::permit::Terms;
use rolvya_domain::ids::ProjectId;
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct PermitProposal {
    terms: Terms,
    confirm: bool,
}
impl ActionProposal for PermitProposal {
    const KIND: PanelActionKind = PanelActionKind::ModelPermit;
    fn action(&self) -> Result<OwnerAction, AuthError> {
        if !self.confirm {
            return Err(AuthError::InvalidInput);
        }
        OwnerAction::model_permit(self.terms.clone())
    }
}
/// The three commands without a password: staging a consent, the free check and the end
/// of a permit.
pub(super) enum ModelCommand {
    Prepare(Confirmed),
    Check(Confirmed),
    Cancel(CancelInput),
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Confirmed {
    confirm: bool,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CancelInput {
    permit: String,
    confirm: bool,
}
impl HumanBrowserServer {
    pub(super) async fn model_setup(
        &self,
        h: &SessionHandle,
        p: &ProjectId,
        c: &BrowserContext,
    ) -> Result<Response<Body>, AuthError> {
        match self.auth.model_setup(h, p, self.model.as_ref(), c).await? {
            ArchiveRead::Found(v) => Ok(json(StatusCode::OK, &v)),
            _ => self.project_denied(h, c).await,
        }
    }
    pub(super) async fn model_command(
        &self,
        h: &SessionHandle,
        p: &ProjectId,
        command: ModelCommand,
        c: &BrowserContext,
    ) -> Result<Response<Body>, AuthError> {
        let access = self.model.as_ref().ok_or(AuthError::Unavailable)?;
        let registry = self.provider.as_ref().ok_or(AuthError::Unavailable)?;
        let done = |state: &str| {
            json(
                StatusCode::OK,
                &serde_json::json!({"schema":1,"state":state}),
            )
        };
        let result = match command {
            ModelCommand::Prepare(Confirmed { confirm: true }) => self
                .auth
                .prepare_model_connection(h, p, access, c)
                .await
                .and_then(|action| {
                    let (proposal, digest) =
                        action.provider_proposal().ok_or(AuthError::Storage)?;
                    Ok(json(
                        StatusCode::OK,
                        &serde_json::json!({"schema":1,"state":"prepared","proposal":proposal,"digest":digest}),
                    ))
                }),
            ModelCommand::Check(Confirmed { confirm: true }) => self
                .auth
                .check_model_account(h, p, access, registry, c)
                .await
                .map(|()| done("checked")),
            ModelCommand::Cancel(CancelInput {
                permit,
                confirm: true,
            }) => self
                .auth
                .cancel_model_permit(h, p, &permit, c)
                .await
                .map(|()| done("cancelled")),
            _ => return Err(AuthError::InvalidInput),
        };
        match result {
            // A refused role, key or account is not a lost login.
            Err(AuthError::Denied) => Ok(json(
                StatusCode::FORBIDDEN,
                &serde_json::json!({"schema":1,"error":"project_access_denied"}),
            )),
            other => other,
        }
    }
}
