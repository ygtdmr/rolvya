//! ADR 0056: the Owner's view of a restore hold and the exact reconciliation to confirm.
//! Reading confers no authority; the release is the exact-action proof and executor.
use super::activity::ArchiveRead;
use super::*;
use crate::controller_keys::operations::release::{self, Reconciliation};

impl HumanAuth {
    /// The current reconciliation, only if it is exactly the reviewed one and nothing in it
    /// is open. A changed state is stale; open work, money or publications are a conflict.
    pub(super) async fn reconciled(
        &self,
        tx: &mut Transaction<'_, Sqlite>,
        p: &ProjectId,
        restore: &str,
        evidence: &str,
    ) -> Result<Reconciliation, AuthError> {
        let r = release::reconcile(tx, &self.key, p)
            .await
            .map_err(|_| AuthError::Unavailable)?
            .ok_or(AuthError::StaleVersion)?;
        if r.open() {
            return Err(AuthError::Conflict);
        }
        if r.restore() != restore || r.digest().map_err(|_| AuthError::Storage)? != evidence {
            return Err(AuthError::StaleVersion);
        }
        Ok(r)
    }
    /// Whether the project is held, what still blocks its release, and past releases.
    pub(in crate::controller_keys::human_auth) async fn restore_release(
        &self,
        h: &SessionHandle,
        p: &ProjectId,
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
        let current = release::reconcile(&mut tx, &self.key, p)
            .await
            .map_err(|_| AuthError::Unavailable)?;
        let releases: Vec<_> = sqlx::query("SELECT restore_id,actor,released_at,evidence_sha256 FROM controller_restore_releases WHERE project_id=? ORDER BY released_at DESC,rowid DESC LIMIT 20")
            .bind(p.as_str())
            .fetch_all(&mut *tx)
            .await?
            .iter()
            .map(|r| {
                Ok(serde_json::json!({
                    "restore":r.try_get::<&str, _>("restore_id")?,
                    "actor":r.try_get::<&str, _>("actor")?,
                    "at":r.try_get::<i64, _>("released_at")?,
                    "evidence":r.try_get::<&str, _>("evidence_sha256")?,
                }))
            })
            .collect::<Result<_, AuthError>>()?;
        let hold = match current {
            None => serde_json::Value::Null,
            Some(r) => serde_json::json!({
                "restore":r.restore(),
                "evidence":r.digest().map_err(|_| AuthError::Storage)?,
                "restores":r.restores.iter().map(|h| serde_json::json!({
                    "restore":h.restore,"backup":h.backup,"backupAt":h.backup_at,"restoredAt":h.restored_at,
                })).collect::<Vec<_>>(),
                "checks":r.checks,
                "blocked":r.open(),
            }),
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
            "schema":1,"project":p.as_str(),"hold":hold,"releases":releases,
        })))
    }
}
