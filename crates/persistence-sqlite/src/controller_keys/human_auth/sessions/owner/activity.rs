//! RC-06 Owner-only reads of the activity archive. They confer no command authority.
//! RC-07 adds staging of exact storage proposals; consent is the exact-action proof.
use super::*;
use crate::controller_keys::activity::{ActivityError, Class, StorageRequest, storage::Manifest};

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

impl HumanAuth {
    /// Staging is not consent. A migration's manifest is read from storage between
    /// two authorizations, never inside a transaction. The returned exact action
    /// must undergo the existing fresh proof and atomic Owner-action execution.
    pub async fn prepare_activity_storage(
        &self,
        h: &SessionHandle,
        p: &ProjectId,
        r: &StorageRequest,
        c: &BrowserContext,
    ) -> Result<(OwnerAction, Option<Manifest>), AuthError> {
        let archive = self.activity.as_ref().ok_or(AuthError::Denied)?;
        let items = if matches!(r, StorageRequest::Migration { .. }) {
            // Authorized before storage is read; nothing is written here.
            let (mut tx, f, now) = self.browser_transaction(c, Operation::Write).await?;
            self.project_scope(&mut tx, h, &f, p, ProjectPermission::Govern, now)
                .await?;
            tx.rollback().await?;
            Some(
                archive
                    .manifest_items(&self.store, p)
                    .await
                    .map_err(|_| AuthError::Denied)?,
            )
        } else {
            None
        };
        let (mut tx, f, now) = self.browser_transaction(c, Operation::Write).await?;
        let s = self
            .project_scope(&mut tx, h, &f, p, ProjectPermission::Govern, now)
            .await?;
        let id = new_id()?;
        let (digest, manifest) = archive
            .stage_storage(
                &mut tx,
                &self.key,
                s.user()?,
                p,
                r,
                items
                    .as_ref()
                    .map(|(placement, items)| (placement, items.as_slice())),
                now,
                &id,
            )
            .await
            .map_err(|_| AuthError::Denied)?;
        self.session_checkpoint(
            c,
            Operation::Write,
            s.deadline,
            Checkpoint::BeforeOwnerCommit,
            (&f, now),
        )?;
        tx.commit().await?;
        Ok((OwnerAction::activity_storage(&id, &digest)?, manifest))
    }
    /// Allowed targets, placement and migrations of one project, for its Owner.
    pub(in crate::controller_keys::human_auth) async fn activity_storage(
        &self,
        h: &SessionHandle,
        p: &ProjectId,
        c: &BrowserContext,
    ) -> Result<ArchiveRead, AuthError> {
        if !self.archive_owner(h, p, c).await? {
            return Ok(ArchiveRead::Denied);
        }
        let Some(archive) = &self.activity else {
            return Ok(ArchiveRead::Missing);
        };
        let mut read = self.store.pool.begin().await?;
        let status = archive.storage_status(&mut read, p).await;
        read.commit().await?;
        match status {
            Ok(v) => Ok(ArchiveRead::Found(v)),
            Err(ActivityError::Unverified(_)) => Ok(ArchiveRead::Unverified),
            Err(_) => Err(AuthError::Unavailable),
        }
    }
}
