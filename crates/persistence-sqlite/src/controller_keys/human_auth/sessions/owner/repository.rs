//! PROD-04: what an Owner sees before consenting to the repository this host names.
//! Reading confers no authority; the consent is the exact-action proof and executor.
use super::activity::ArchiveRead;
use super::*;
use crate::controller_keys::github_app::{GitHubAccess, consent};
use crate::controller_keys::secret_broker::github_intake;

impl HumanAuth {
    /// The configured App, installation and repository, the stored key versions and the
    /// recorded consent. `setup` is null while the host configuration names no App.
    pub(in crate::controller_keys::human_auth) async fn repository_setup(
        &self,
        h: &SessionHandle,
        p: &ProjectId,
        access: Option<&GitHubAccess>,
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
                let keys = github_intake::stored(&mut tx, &self.key, p, access.app_id)
                    .await
                    .map_err(|_| AuthError::Unavailable)?;
                let recorded = consent::recorded(&mut tx, &self.key, p, now)
                    .await
                    .map_err(|_| AuthError::Unavailable)?;
                serde_json::json!({
                    "app":access.app_id,
                    "installation":access.installation_id,
                    "repository":access.repository_id,
                    "mode":access.mode,
                    "now":now,
                    "keys":keys.map(|[signing, webhook]| serde_json::json!({
                        "signing_key":signing,"webhook_secret":webhook,
                    })),
                    "version":recorded.as_ref().map_or(0, |(_, version, _)| *version),
                    "consent":recorded.map(|(b, _, status)| serde_json::json!({
                        // A consent for other identities does not cover this configuration.
                        "matches":b.app.get() == access.app_id
                            && b.installation.get() == access.installation_id
                            && b.repository.get() == access.repository_id,
                        "status":status,
                        "location":b.location,
                        "branch":b.source_branch,
                        "prefixes":b.allowed_prefixes,
                        "until":b.valid_until,
                    })),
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
}
