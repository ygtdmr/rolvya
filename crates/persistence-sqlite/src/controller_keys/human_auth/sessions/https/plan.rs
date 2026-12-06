//! RC-03 browser planning: Owner draft request, review read and the exact-action
//! first activation, which reuses the shared fresh-proof ceremony.
use super::super::owner::{OwnerAction, PanelActionKind, PlanConversationsRead, PlanReviewRead};
use super::budget::ActionProposal;
use super::*;
use rolvya_domain::ids::{PlanId, ProjectId};
use serde::Deserialize;

/// The exact frozen revision the Owner reviewed. `confirm` must be explicit.
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct PlanProposal {
    plan_id: String,
    version: u64,
    fingerprint: String,
    confirm: bool,
}
impl ActionProposal for PlanProposal {
    const KIND: PanelActionKind = PanelActionKind::PlanActivation;
    fn action(&self) -> Result<OwnerAction, AuthError> {
        if !self.confirm || self.version == 0 || self.version > 9_007_199_254_740_991 {
            return Err(AuthError::InvalidInput);
        }
        let id = PlanId::new(self.plan_id.clone()).map_err(|_| AuthError::InvalidInput)?;
        OwnerAction::plan_activation(&id, self.version, &self.fingerprint)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DraftInput {
    goal: String,
    confirm: bool,
}

/// RC-10: archive or restore one conversation. `confirm` must be explicit.
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct ArchiveInput {
    plan_id: String,
    version: u64,
    archived: bool,
    confirm: bool,
}

/// RC-10: delete the exact never-activated draft the Owner saw.
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct DeleteInput {
    plan_id: String,
    version: u64,
    fingerprint: String,
    confirm: bool,
}

/// `plan/review/{planId}/{version}`; `None` for anything else.
pub(super) fn review_target(kind: &str) -> Option<Result<(&str, u64), AuthError>> {
    let rest = kind.strip_prefix("plan/review/")?;
    Some(
        rest.split_once('/')
            .and_then(|(plan, v)| {
                // Canonical decimal only: no sign, no leading zero.
                if v.is_empty() || v.starts_with('0') || !v.bytes().all(|b| b.is_ascii_digit()) {
                    return None;
                }
                let v: u64 = v.parse().ok()?;
                (!plan.is_empty() && v > 0 && v <= 9_007_199_254_740_991).then_some((plan, v))
            })
            .ok_or(AuthError::InvalidInput),
    )
}

fn plan_changed() -> Response<Body> {
    json(
        StatusCode::CONFLICT,
        &serde_json::json!({"schema":1,"error":"plan_head_changed"}),
    )
}

fn denied() -> Response<Body> {
    json(
        StatusCode::FORBIDDEN,
        &serde_json::json!({"schema":1,"error":"project_access_denied"}),
    )
}

impl HumanBrowserServer {
    pub(super) async fn plan_draft(
        &self,
        h: &SessionHandle,
        p: &ProjectId,
        input: DraftInput,
        c: &BrowserContext,
    ) -> Result<Response<Body>, AuthError> {
        if !input.confirm {
            return Err(AuthError::InvalidInput);
        }
        match self.auth.request_plan_draft(h, p, &input.goal, c).await {
            Ok(receipt) => {
                let mut value = serde_json::to_value(receipt).map_err(|_| AuthError::Storage)?;
                value["schema"] = serde_json::json!(1);
                value["state"] = serde_json::json!("draft");
                Ok(json(StatusCode::OK, &value))
            }
            Err(AuthError::Denied) => Ok(denied()),
            Err(AuthError::Conflict | AuthError::StaleVersion) => Ok(plan_changed()),
            Err(e) => Err(e),
        }
    }
    pub(super) async fn plan_conversations(
        &self,
        h: &SessionHandle,
        p: &ProjectId,
        c: &BrowserContext,
    ) -> Result<Response<Body>, AuthError> {
        match self.auth.plan_conversations(h, p, c).await? {
            PlanConversationsRead::List(list) => {
                let mut value = serde_json::to_value(list).map_err(|_| AuthError::Storage)?;
                value["schema"] = serde_json::json!(1);
                Ok(json(StatusCode::OK, &value))
            }
            PlanConversationsRead::Denied => Ok(denied()),
        }
    }
    pub(super) async fn plan_conversation_archive(
        &self,
        h: &SessionHandle,
        p: &ProjectId,
        input: ArchiveInput,
        c: &BrowserContext,
    ) -> Result<Response<Body>, AuthError> {
        if !input.confirm {
            return Err(AuthError::InvalidInput);
        }
        match self
            .auth
            .archive_plan_conversation(h, p, &input.plan_id, input.version, input.archived, c)
            .await
        {
            Ok(()) => Ok(json(
                StatusCode::OK,
                &serde_json::json!({"schema":1,"archived":input.archived}),
            )),
            Err(AuthError::Denied) => Ok(denied()),
            Err(AuthError::StaleVersion) => Ok(plan_changed()),
            Err(e) => Err(e),
        }
    }
    pub(super) async fn plan_conversation_delete(
        &self,
        h: &SessionHandle,
        p: &ProjectId,
        input: DeleteInput,
        c: &BrowserContext,
    ) -> Result<Response<Body>, AuthError> {
        if !input.confirm {
            return Err(AuthError::InvalidInput);
        }
        match self
            .auth
            .delete_plan_draft(h, p, &input.plan_id, input.version, &input.fingerprint, c)
            .await
        {
            Ok(()) => Ok(json(
                StatusCode::OK,
                &serde_json::json!({"schema":1,"deleted":true}),
            )),
            Err(AuthError::Denied) => Ok(denied()),
            Err(AuthError::StaleVersion) => Ok(plan_changed()),
            // An activated plan is frozen; it can only be archived.
            Err(AuthError::Conflict) => Ok(json(
                StatusCode::CONFLICT,
                &serde_json::json!({"schema":1,"error":"plan_active"}),
            )),
            Err(e) => Err(e),
        }
    }
    pub(super) async fn plan_review(
        &self,
        h: &SessionHandle,
        p: &ProjectId,
        at: Option<(&str, u64)>,
        c: &BrowserContext,
    ) -> Result<Response<Body>, AuthError> {
        match self.auth.plan_review_at(h, p, at, c).await? {
            PlanReviewRead::Review(review) => {
                let mut value = serde_json::to_value(review).map_err(|_| AuthError::Storage)?;
                value["schema"] = serde_json::json!(1);
                Ok(json(StatusCode::OK, &value))
            }
            // Distinct from an unreadable head (503): only this state may
            // lead a browser to offer a draft request.
            PlanReviewRead::NoPlan => Ok(json(
                StatusCode::NOT_FOUND,
                &serde_json::json!({"schema":1,"error":"no_plan"}),
            )),
            PlanReviewRead::Denied => Ok(denied()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn plan_proposal_requires_exact_confirmed_revision() {
        let fp = "a".repeat(64);
        let base = serde_json::json!({"planId":"main","version":1,"fingerprint":fp,"confirm":true});
        assert!(
            serde_json::from_value::<PlanProposal>(base.clone())
                .unwrap()
                .action()
                .is_ok()
        );
        for patch in [
            serde_json::json!({"confirm":false}),
            serde_json::json!({"version":0}),
            serde_json::json!({"version":9007199254740992u64}),
            serde_json::json!({"fingerprint":"A".repeat(64)}),
            serde_json::json!({"fingerprint":"a".repeat(63)}),
            serde_json::json!({"planId":""}),
        ] {
            let mut value = base.clone();
            for (k, v) in patch.as_object().unwrap() {
                value[k] = v.clone();
            }
            assert!(
                serde_json::from_value::<PlanProposal>(value)
                    .map_err(|_| AuthError::InvalidInput)
                    .and_then(|p| p.action())
                    .is_err()
            );
        }
        let mut unknown = base;
        unknown["owner"] = serde_json::json!(true);
        assert!(serde_json::from_value::<PlanProposal>(unknown).is_err());
    }
}
