//! RC-06 Owner-only reads of the activity archive. They confer no command authority.
use super::*;
use crate::controller_keys::activity::{ActivityError, Class};

pub(in crate::controller_keys::human_auth) enum ArchiveRead {
    Found(serde_json::Value),
    Missing,
    Denied,
    /// Evidence that does not verify is never shown.
    Unverified,
}
impl HumanAuth {
    async fn archive_owner(
        &self,
        h: &SessionHandle,
        p: &ProjectId,
        c: &BrowserContext,
    ) -> Result<bool, AuthError> {
        let (mut tx, f, now) = self.browser_transaction(c, Operation::Read).await?;
        self.session_row(&mut tx, h, &f, now, false).await?;
        let s = match self
            .project_scope(&mut tx, h, &f, p, ProjectPermission::Read, now)
            .await
        {
            Ok(s) if s.membership.role == ProjectRole::Owner => s,
            Ok(_) | Err(AuthError::Denied) => return Ok(false),
            Err(e) => return Err(e),
        };
        self.session_checkpoint(
            c,
            Operation::Read,
            s.deadline,
            Checkpoint::BeforeSessionCommit,
            (&f, now),
        )?;
        tx.commit().await?;
        Ok(true)
    }
    /// `None` lists checkpoints; otherwise one class of one checkpoint. Storage is
    /// read between two authorizations, never inside a transaction.
    pub(in crate::controller_keys::human_auth) async fn activity_archive(
        &self,
        h: &SessionHandle,
        p: &ProjectId,
        segment: Option<(u64, Class)>,
        c: &BrowserContext,
    ) -> Result<ArchiveRead, AuthError> {
        if !self.archive_owner(h, p, c).await? {
            return Ok(ArchiveRead::Denied);
        }
        let Some(archive) = &self.activity else {
            return Ok(ArchiveRead::Missing);
        };
        let found = match segment {
            None => archive.list(&self.store, p).await.map(|chain| {
                let checkpoints: Vec<_> = chain
                    .iter()
                    .rev()
                    .take(100)
                    .map(|v| {
                        serde_json::json!({
                            "number":v.checkpoint.number,
                            "createdAt":v.checkpoint.created_at,
                            "restored":v.checkpoint.epoch != "initial",
                            "segments":v.checkpoint.objects,
                        })
                    })
                    .collect();
                Some(serde_json::json!({
                    "schema":1,
                    "project":p.as_str(),
                    "total":chain.len(),
                    "independentlyProtected":archive.independently_protected(),
                    "checkpoints":checkpoints,
                }))
            }),
            Some((number, class)) => {
                archive
                    .read(&self.store, p, number, class)
                    .await
                    .map(|entries| {
                        entries.map(|entries| {
                            let entries: Vec<_> = entries
                                .iter()
                                .map(|e| {
                                    serde_json::json!({
                                        "source":e.source,
                                        "sequence":e.sequence,
                                        "event":e.event,
                                        "at":e.at,
                                    })
                                })
                                .collect();
                            serde_json::json!({
                                "schema":1,
                                "project":p.as_str(),
                                "checkpoint":number,
                                "entries":entries,
                            })
                        })
                    })
            }
        };
        // Authority may have been withdrawn while storage was read.
        if !self.archive_owner(h, p, c).await? {
            return Ok(ArchiveRead::Denied);
        }
        match found {
            Ok(Some(v)) => Ok(ArchiveRead::Found(v)),
            Ok(None) => Ok(ArchiveRead::Missing),
            Err(ActivityError::Unverified(_)) => Ok(ArchiveRead::Unverified),
            Err(_) => Err(AuthError::Unavailable),
        }
    }
}
