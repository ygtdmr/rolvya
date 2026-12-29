//! ADR 0056 `…/restore-release`: the Owner's reconciliation and the exact-action command.
use super::super::owner::activity::ArchiveRead;
use super::super::owner::{OwnerAction, PanelActionKind};
use super::budget::ActionProposal;
use super::*;
use rolvya_domain::ids::ProjectId;
use serde::Deserialize;

/// `confirm` is the Owner's statement that nothing unknown to this controller was started,
/// spent or written after the backup. It must be explicit.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ReleaseProposal {
    restore: String,
    evidence: String,
    confirm: bool,
}
impl ActionProposal for ReleaseProposal {
    const KIND: PanelActionKind = PanelActionKind::RestoreRelease;
    fn action(&self) -> Result<OwnerAction, AuthError> {
        if !self.confirm {
            return Err(AuthError::InvalidInput);
        }
        OwnerAction::restore_release(&self.restore, &self.evidence)
    }
}
impl HumanBrowserServer {
    pub(super) async fn restore_status(
        &self,
        h: &SessionHandle,
        p: &ProjectId,
        c: &BrowserContext,
    ) -> Result<Response<Body>, AuthError> {
        match self.auth.restore_release(h, p, c).await? {
            ArchiveRead::Found(v) => Ok(json(StatusCode::OK, &v)),
            _ => Ok(json(
                StatusCode::FORBIDDEN,
                &serde_json::json!({"schema":1,"error":"project_access_denied"}),
            )),
        }
    }
}
