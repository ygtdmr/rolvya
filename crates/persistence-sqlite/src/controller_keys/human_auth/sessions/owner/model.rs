//! ADR 0059: what an Owner sees and decides about the model account that this host names.
//! Reading confers no authority; the permit is the exact-action proof and executor.
use super::activity::ArchiveRead;
use super::*;
use crate::controller_keys::provider_accounts::{
    ConnectionId, ModelAccess, ProviderRegistry, ProviderVerificationRequest, RegistryError,
    access::{self, Step},
    permit,
};
use crate::orchestration::coding::price;

/// Changed facts are stale, so that the panel reads them again instead of ending the login.
pub(super) fn refused(e: RegistryError) -> AuthError {
    match e {
        RegistryError::InvalidInput => AuthError::InvalidInput,
        RegistryError::Busy | RegistryError::Storage => AuthError::Storage,
        RegistryError::Integrity | RegistryError::KeyUnavailable => AuthError::Unavailable,
        _ => AuthError::StaleVersion,
    }
}
impl HumanAuth {
    /// The configured account, what is still missing, the prices and the newest permit.
    /// `setup` is null while the host configuration names no account.
    pub(in crate::controller_keys::human_auth) async fn model_setup(
        &self,
        h: &SessionHandle,
        p: &ProjectId,
        access: Option<&ModelAccess>,
        c: &BrowserContext,
    ) -> Result<ArchiveRead, AuthError> {
        let (mut tx, f, now) = self.browser_transaction(c, Operation::Read).await?;
        self.session_row(&mut tx, h, &f, now, false).await?;
        let s = match self
            .project_scope(&mut tx, h, &f, p, ProjectPermission::Read, now)
            .await
        {
            Ok(s) if s.membership.role == ProjectRole::Owner => s,
            Ok(_) | Err(AuthError::Denied) => return Ok(ArchiveRead::Denied),
            Err(e) => return Err(e),
        };
        let setup = match access {
            None => serde_json::Value::Null,
            Some(access) => {
                let state = access::setup(&mut tx, &self.key, p, access, now)
                    .await
                    .map_err(|_| AuthError::Unavailable)?;
                let newest = permit::latest(&mut tx, &self.key, p, now)
                    .await
                    .map_err(|_| AuthError::Unavailable)?;
                let connection = state.connection.as_ref().map(
                    |(id, _, checked)| serde_json::json!({"id":id.as_str(),"checkedUntil":checked}),
                );
                serde_json::json!({
                    "provider":access.provider,
                    "account":access.account,
                    "models":access.models,
                    "step":state.step,
                    "credentialVersion":state.key_version,
                    "connection":connection,
                    "prices":{
                        "checked":price::LIST_CHECKED,
                        "digest":price::list_digest().map_err(|_| AuthError::Storage)?,
                        "lines":price::LIST.iter()
                            .filter(|l| access.models.iter().any(|m| m == l.model))
                            .collect::<Vec<_>>(),
                    },
                    "limits":{"amount":permit::MAX_AMOUNT,"days":permit::MAX_DAYS},
                    "permit":newest,
                    "now":now,
                })
            }
        };
        self.session_checkpoint(
            c,
            Operation::Read,
            s.deadline,
            Checkpoint::BeforeSessionCommit,
            (&f, now),
        )?;
        tx.commit().await?;
        Ok(ArchiveRead::Found(serde_json::json!({
            "schema":1,"project":p.as_str(),"setup":setup,
        })))
    }
    /// Stages the one change that connects the configured account. The controller builds
    /// it, so a browser cannot name another account, key or model.
    pub(in crate::controller_keys::human_auth) async fn prepare_model_connection(
        &self,
        h: &SessionHandle,
        p: &ProjectId,
        access: &ModelAccess,
        c: &BrowserContext,
    ) -> Result<OwnerAction, AuthError> {
        let (mut tx, f, now) = self.browser_transaction(c, Operation::Write).await?;
        self.project_scope(&mut tx, h, &f, p, ProjectPermission::Govern, now)
            .await?;
        let change = access::setup(&mut tx, &self.key, p, access, now)
            .await
            .map_err(refused)?
            .change
            .ok_or(AuthError::StaleVersion)?;
        drop(tx);
        self.prepare_provider_connection(h, p, &change, c).await
    }
    /// The free check of the stored key. Its evidence name is new for each check.
    pub(in crate::controller_keys::human_auth) async fn check_model_account(
        &self,
        h: &SessionHandle,
        p: &ProjectId,
        access: &ModelAccess,
        registry: &ProviderRegistry,
        c: &BrowserContext,
    ) -> Result<(), AuthError> {
        let (mut tx, f, now) = self.browser_transaction(c, Operation::Write).await?;
        self.project_scope(&mut tx, h, &f, p, ProjectPermission::Govern, now)
            .await?;
        let state = access::setup(&mut tx, &self.key, p, access, now)
            .await
            .map_err(refused)?;
        drop(tx);
        let (connection, expected_version): (ConnectionId, i64) = match state.connection {
            Some((id, version, _)) if matches!(state.step, Step::Check | Step::Permit) => {
                (id, version)
            }
            _ => return Err(AuthError::StaleVersion),
        };
        let request = ProviderVerificationRequest {
            connection,
            expected_version,
            evidence: crate::finance::EvidenceRef::new(format!("model-check-{}", new_id()?))
                .map_err(|_| AuthError::InvalidInput)?,
        };
        self.verify_provider_account(h, p, &request, registry, c)
            .await
    }
    /// Ends the open permit. It only takes authority away, so the current login is enough.
    pub(in crate::controller_keys::human_auth) async fn cancel_model_permit(
        &self,
        h: &SessionHandle,
        p: &ProjectId,
        id: &str,
        c: &BrowserContext,
    ) -> Result<(), AuthError> {
        let (mut tx, f, now) = self.browser_transaction(c, Operation::Write).await?;
        let s = self
            .project_scope(&mut tx, h, &f, p, ProjectPermission::Govern, now)
            .await?;
        permit::cancel(&mut tx, &self.key, p, id, s.user()?, now)
            .await
            .map_err(refused)?;
        self.governance_event(
            &mut tx,
            p,
            s.user()?,
            &c.request_id,
            GovernanceAudit {
                kind: "model_permit_cancelled",
                reference: id,
                at: now,
            },
        )
        .await?;
        self.session_checkpoint(
            c,
            Operation::Write,
            s.deadline,
            Checkpoint::BeforeOwnerCommit,
            (&f, now),
        )?;
        tx.commit().await?;
        Ok(())
    }
}
