//! RC-04 browser consent to an AWS account enrollment. Consent alone enrolls
//! nothing: controller verification, launch and every paid path stay separate
//! gates, and live launch remains hard-disabled.
use super::super::owner::{OwnerAction, PanelActionKind};
use super::budget::ActionProposal;
use super::*;
use crate::controller_keys::worker_auth::aws_fargate::AccountEnrollment;
use rolvya_domain::ids::ProjectId;
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct AccountProposal {
    proposal: String,
    digest: String,
    confirm: bool,
}
impl ActionProposal for AccountProposal {
    const KIND: PanelActionKind = PanelActionKind::AwsInfrastructure;
    fn action(&self) -> Result<OwnerAction, AuthError> {
        if !self.confirm {
            return Err(AuthError::InvalidInput);
        }
        OwnerAction::aws_infrastructure(&self.proposal, &self.digest)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PrepareInput {
    enrollment: AccountEnrollment,
    confirm: bool,
}

impl HumanBrowserServer {
    pub(super) async fn infrastructure_prepare(
        &self,
        h: &SessionHandle,
        p: &ProjectId,
        input: PrepareInput,
        c: &BrowserContext,
    ) -> Result<Response<Body>, AuthError> {
        if !input.confirm {
            return Err(AuthError::InvalidInput);
        }
        let action = match self
            .auth
            .prepare_infrastructure_account(h, p, &input.enrollment, c)
            .await
        {
            Ok(action) => action,
            // Role, scope and staging refusals are not a lost login.
            Err(AuthError::Denied) => {
                return Ok(json(
                    StatusCode::FORBIDDEN,
                    &serde_json::json!({"schema":1,"error":"project_access_denied"}),
                ));
            }
            Err(e) => return Err(e),
        };
        let (proposal, digest) = action.infrastructure_proposal().ok_or(AuthError::Storage)?;
        Ok(json(
            StatusCode::OK,
            &serde_json::json!({"schema":1,"state":"prepared","proposal":proposal,"digest":digest}),
        ))
    }
}
