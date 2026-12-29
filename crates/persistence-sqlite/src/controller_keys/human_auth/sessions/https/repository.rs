//! RC-04 browser consent to a Git repository binding. Consent alone contacts no
//! remote: live GitHub transport stays disabled, and pinning or publication are
//! separate gates that re-read this consent.
use super::super::owner::activity::ArchiveRead;
use super::super::owner::{OwnerAction, PanelActionKind};
use super::budget::ActionProposal;
use super::*;
use crate::controller_keys::github_app::RepositoryBinding;
use rolvya_domain::ids::ProjectId;
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RepositoryProposal {
    proposal: String,
    digest: String,
    confirm: bool,
}
impl ActionProposal for RepositoryProposal {
    const KIND: PanelActionKind = PanelActionKind::GitRepository;
    fn action(&self) -> Result<OwnerAction, AuthError> {
        if !self.confirm {
            return Err(AuthError::InvalidInput);
        }
        OwnerAction::git_repository(&self.proposal, &self.digest)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PrepareInput {
    binding: RepositoryBinding,
    confirm: bool,
}

impl HumanBrowserServer {
    /// What the Owner needs to decide about the one repository this host may use.
    pub(super) async fn repository_setup(
        &self,
        h: &SessionHandle,
        p: &ProjectId,
        c: &BrowserContext,
    ) -> Result<Response<Body>, AuthError> {
        let access = self.github.as_ref().and_then(|g| g.configured());
        match self.auth.repository_setup(h, p, access, c).await? {
            ArchiveRead::Found(v) => Ok(json(StatusCode::OK, &v)),
            _ => Ok(json(
                StatusCode::FORBIDDEN,
                &serde_json::json!({"schema":1,"error":"project_access_denied"}),
            )),
        }
    }
    pub(super) async fn repository_prepare(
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
            .prepare_git_repository(h, p, &input.binding, c)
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
        let (proposal, digest) = action.git_proposal().ok_or(AuthError::Storage)?;
        Ok(json(
            StatusCode::OK,
            &serde_json::json!({"schema":1,"state":"prepared","proposal":proposal,"digest":digest}),
        ))
    }
}
