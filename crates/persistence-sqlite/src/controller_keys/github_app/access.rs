//! PROD-04 host gate for live GitHub access. The host names one App, installation and
//! repository; the Owner's consent and the accepted-work checks still apply on top.
use super::*;
use rolvya_domain::ids::ProjectId;
use serde::Deserialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GitHubMode {
    /// Tokens carry read permissions only.
    ReadOnly,
    /// Also isolated attempt branches and draft pull requests. Never a merge.
    Publish,
}
/// Absent from the configuration means that no GitHub client exists at all.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitHubAccess {
    pub app_id: i64,
    pub installation_id: i64,
    pub repository_id: i64,
    pub mode: GitHubMode,
}
impl GitHubAccess {
    pub(in crate::controller_keys) fn validate(&self) -> Result<(), GitError> {
        AppId::new(self.app_id)?;
        InstallationId::new(self.installation_id)?;
        RepositoryId::new(self.repository_id)?;
        Ok(())
    }
    /// Checked before the App key is opened, for every token.
    pub(super) fn permits(&self, b: &RepositoryBinding, purpose: &str) -> Result<(), GitError> {
        let purpose = match purpose {
            "read" => true,
            "publication" | "pull_request" => self.mode == GitHubMode::Publish,
            _ => false,
        };
        if !purpose
            || b.app.get() != self.app_id
            || b.installation.get() != self.installation_id
            || b.repository.get() != self.repository_id
        {
            return Err(GitError::Denied);
        }
        Ok(())
    }
}
/// What GitHub confirmed for the consented binding. It carries no secret.
#[derive(Debug, Serialize)]
pub struct GitHubInspection {
    pub access: GitHubAccess,
    pub binding_version: i64,
    /// Current `owner/name` at GitHub.
    pub location: String,
    pub source_branch: String,
    pub head: GitSha,
}
impl GitHubRemote {
    pub(in crate::controller_keys) async fn open_live(
        b: &ControllerBootstrap,
        access: &GitHubAccess,
    ) -> Result<Self, GitError> {
        access.validate()?;
        let mut remote = Self::open(b).await?;
        remote.http = http::Api::live()?;
        remote.access = Some(access.clone());
        Ok(remote)
    }
    /// What the host configuration names; `None` for the disabled and simulated remotes.
    pub(in crate::controller_keys) fn configured(&self) -> Option<&GitHubAccess> {
        self.access.as_ref()
    }
    /// Receives signed deliveries for the configured App. It has no client, so it can
    /// neither request a token nor contact GitHub.
    pub(in crate::controller_keys) async fn open_receiver(
        b: &ControllerBootstrap,
        access: &GitHubAccess,
    ) -> Result<Self, GitError> {
        access.validate()?;
        let mut remote = Self::open(b).await?;
        remote.access = Some(access.clone());
        Ok(remote)
    }
    #[cfg(test)]
    pub(in crate::controller_keys) fn receiver_fixture(
        store: PlanStore,
        key: &ControllerKey,
        access: &GitHubAccess,
    ) -> Self {
        Self {
            store,
            key: ControllerKey {
                metadata: key.metadata.clone(),
                material: key.material.clone(),
                kek: None,
            },
            clock: Arc::new(SystemClock),
            http: http::Api::disabled(),
            access: Some(access.clone()),
            hook: Box::new(|_| {}),
        }
    }
    /// Read-only proof that the stored key, the consent, the installation's exact
    /// permissions and the repository agree with GitHub.
    pub(in crate::controller_keys) async fn inspect(
        &self,
        p: &ProjectId,
    ) -> Result<GitHubInspection, GitError> {
        let access = self
            .access
            .clone()
            .ok_or(GitError::LiveIntegrationDisabled)?;
        let mut tx = self.store.pool.begin().await?;
        let b = consent::current(&mut tx, &self.key, p, self.now()?).await?;
        tx.commit().await?;
        let token = self.token(&b, "read").await?;
        let head = self
            .http
            .reference(&token, &format!("refs/heads/{}", b.binding.source_branch))
            .await?
            .ok_or(GitError::Unavailable)?;
        Ok(GitHubInspection {
            access,
            binding_version: b.version,
            location: token.location.clone(),
            source_branch: b.binding.source_branch,
            head,
        })
    }
}
