//! RC-10 plan conversations: the Owner's list of plan requests in one project,
//! with a reversible archive and the deletion of never-activated drafts.
//!
//! A conversation is one stored plan version and the goal it was requested with.
//! Nothing here drafts, activates, admits or spends. An activated plan is frozen:
//! it can be archived, never deleted. Deleting a draft removes its content and
//! goal, keeps a tombstone so the version number is never reused, and records
//! a governance event; the append-only activity history is untouched.
use super::planning::MAIN_PLAN;
use super::*;
use rolvya_domain::ids::PlanId;

/// Most conversations returned in one list. Older ones are reported as truncated.
const MAX_LISTED: i64 = 200;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanConversation {
    pub plan_id: String,
    pub version: u64,
    pub fingerprint: String,
    pub state: &'static str,
    pub head: bool,
    /// `None` for a version drafted before goals were recorded.
    pub goal: Option<String>,
    pub created_at: Option<String>,
    pub archived: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanConversations {
    /// Whether the planner would accept a new draft request now.
    pub can_draft: bool,
    /// Why not: `active_plan` (supersession is not implemented) or `other_plan`.
    pub blocked: Option<&'static str>,
    pub conversations: Vec<PlanConversation>,
    pub truncated: bool,
}

#[derive(Debug)]
pub enum PlanConversationsRead {
    /// Not a current Owner of this project; nothing is disclosed.
    Denied,
    List(PlanConversations),
}

impl HumanAuth {
    /// Owner-only list, newest first.
    pub async fn plan_conversations(
        &self,
        h: &SessionHandle,
        p: &ProjectId,
        c: &BrowserContext,
    ) -> Result<PlanConversationsRead, AuthError> {
        let (mut tx, f, now) = self.browser_transaction(c, Operation::Read).await?;
        self.session_row(&mut tx, h, &f, now, false).await?;
        let s = match self
            .project_scope(&mut tx, h, &f, p, ProjectPermission::Read, now)
            .await
        {
            Ok(s) if s.membership.role == ProjectRole::Owner => s,
            Ok(_) | Err(AuthError::Denied) => return Ok(PlanConversationsRead::Denied),
            Err(e) => return Err(e),
        };
        let rows = sqlx::query("SELECT v.plan_id,v.version,v.fingerprint,v.state,c.goal,strftime('%Y-%m-%dT%H:%M:%SZ',c.created_at,'unixepoch') AS created_at,c.archived_at IS NOT NULL AS archived,coalesce(p.draft_plan_id=v.plan_id AND p.draft_version=v.version,0) AS head FROM plan_versions v JOIN projects p ON p.project_id=v.project_id LEFT JOIN plan_conversations c ON c.project_id=v.project_id AND c.plan_id=v.plan_id AND c.version=v.version WHERE v.project_id=? ORDER BY v.state='active' DESC,v.version DESC,v.plan_id LIMIT ?")
            .bind(p.as_str())
            .bind(MAX_LISTED + 1)
            .fetch_all(&mut *tx)
            .await?;
        let truncated = rows.len() > MAX_LISTED as usize;
        let mut conversations = Vec::with_capacity(rows.len().min(MAX_LISTED as usize));
        for r in rows.iter().take(MAX_LISTED as usize) {
            conversations.push(PlanConversation {
                plan_id: r.try_get("plan_id")?,
                version: u64::try_from(r.try_get::<i64, _>("version")?)
                    .map_err(|_| AuthError::Storage)?,
                fingerprint: r.try_get("fingerprint")?,
                state: match r.try_get::<String, _>("state")?.as_str() {
                    "active" => "active",
                    "draft" => "draft",
                    _ => return Err(AuthError::Storage),
                },
                head: r.try_get("head")?,
                goal: r.try_get("goal")?,
                created_at: r.try_get("created_at")?,
                archived: r.try_get("archived")?,
            });
        }
        let blocked = draft_blocked(&mut tx, p).await?;
        self.session_checkpoint(
            c,
            Operation::Read,
            s.deadline,
            Checkpoint::BeforeSessionCommit,
            (&f, now),
        )?;
        tx.commit().await?;
        Ok(PlanConversationsRead::List(PlanConversations {
            can_draft: blocked.is_none(),
            blocked,
            conversations,
            truncated,
        }))
    }

    /// Owner-only, reversible: hide a conversation from the default list or show
    /// it again. Archiving changes nothing about the plan or its execution.
    pub async fn archive_plan_conversation(
        &self,
        h: &SessionHandle,
        p: &ProjectId,
        plan: &str,
        version: u64,
        archived: bool,
        c: &BrowserContext,
    ) -> Result<(), AuthError> {
        let plan = PlanId::new(plan).map_err(|_| AuthError::InvalidInput)?;
        let number = i64::try_from(version).map_err(|_| AuthError::InvalidInput)?;
        let (mut tx, f, now) = self.browser_transaction(c, Operation::Write).await?;
        let s = self
            .project_scope(&mut tx, h, &f, p, ProjectPermission::Govern, now)
            .await?;
        let fingerprint: String = sqlx::query_scalar(
            "SELECT fingerprint FROM plan_versions WHERE project_id=? AND plan_id=? AND version=?",
        )
        .bind(p.as_str())
        .bind(plan.as_str())
        .bind(number)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(AuthError::StaleVersion)?;
        let current: Option<bool> = sqlx::query_scalar("SELECT archived_at IS NOT NULL FROM plan_conversations WHERE project_id=? AND plan_id=? AND version=? AND deleted_at IS NULL")
            .bind(p.as_str())
            .bind(plan.as_str())
            .bind(number)
            .fetch_optional(&mut *tx)
            .await?;
        if current.unwrap_or(false) != archived {
            sqlx::query("INSERT INTO plan_conversations(project_id,plan_id,version,goal,created_at,archived_at) VALUES(?1,?2,?3,NULL,?4,?5) ON CONFLICT(project_id,plan_id,version) DO UPDATE SET archived_at=excluded.archived_at WHERE plan_conversations.deleted_at IS NULL")
                .bind(p.as_str())
                .bind(plan.as_str())
                .bind(number)
                .bind(now)
                .bind(archived.then_some(now))
                .execute(&mut *tx)
                .await?;
            self.governance_event(
                &mut tx,
                p,
                s.user()?,
                &c.request_id,
                GovernanceAudit {
                    kind: if archived {
                        "plan_archived"
                    } else {
                        "plan_unarchived"
                    },
                    reference: &fingerprint,
                    at: now,
                },
            )
            .await?;
        }
        self.session_checkpoint(
            c,
            Operation::Write,
            s.deadline,
            Checkpoint::BeforeSessionCommit,
            (&f, now),
        )?;
        tx.commit().await?;
        Ok(())
    }

    /// Owner-only: permanently delete the exact never-activated draft the Owner
    /// saw. An active plan is refused (`Conflict`); a changed or missing version
    /// is `StaleVersion`. If the draft was the head, the newest remaining version
    /// becomes the head, or none.
    pub async fn delete_plan_draft(
        &self,
        h: &SessionHandle,
        p: &ProjectId,
        plan: &str,
        version: u64,
        fingerprint: &str,
        c: &BrowserContext,
    ) -> Result<(), AuthError> {
        let plan = PlanId::new(plan).map_err(|_| AuthError::InvalidInput)?;
        let number = i64::try_from(version).map_err(|_| AuthError::InvalidInput)?;
        if version == 0
            || fingerprint.len() != 64
            || !fingerprint
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(AuthError::InvalidInput);
        }
        let (mut tx, f, now) = self.browser_transaction(c, Operation::Write).await?;
        let s = self
            .project_scope(&mut tx, h, &f, p, ProjectPermission::Govern, now)
            .await?;
        let row = sqlx::query(
            "SELECT fingerprint,state FROM plan_versions WHERE project_id=? AND plan_id=? AND version=?",
        )
        .bind(p.as_str())
        .bind(plan.as_str())
        .bind(number)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(AuthError::StaleVersion)?;
        if row.try_get::<String, _>("state")? != "draft" {
            return Err(AuthError::Conflict);
        }
        if row.try_get::<String, _>("fingerprint")? != fingerprint {
            return Err(AuthError::StaleVersion);
        }
        for table in ["task_dependencies", "tasks", "plan_versions"] {
            // Fixed Rust literals only, never browser input.
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "DELETE FROM {table} WHERE project_id=? AND plan_id=? AND version=?"
            )))
            .bind(p.as_str())
            .bind(plan.as_str())
            .bind(number)
            .execute(&mut *tx)
            .await?;
        }
        sqlx::query("UPDATE projects SET (draft_plan_id,draft_version)=(SELECT plan_id,version FROM plan_versions WHERE project_id=?1 ORDER BY state='active' DESC,version DESC,plan_id LIMIT 1) WHERE project_id=?1 AND draft_plan_id=?2 AND draft_version=?3")
            .bind(p.as_str())
            .bind(plan.as_str())
            .bind(number)
            .execute(&mut *tx)
            .await?;
        sqlx::query("INSERT INTO plan_conversations(project_id,plan_id,version,goal,created_at,archived_at,deleted_at) VALUES(?1,?2,?3,NULL,?4,NULL,?4) ON CONFLICT(project_id,plan_id,version) DO UPDATE SET goal=NULL,archived_at=NULL,deleted_at=excluded.deleted_at")
            .bind(p.as_str())
            .bind(plan.as_str())
            .bind(number)
            .bind(now)
            .execute(&mut *tx)
            .await?;
        self.governance_event(
            &mut tx,
            p,
            s.user()?,
            &c.request_id,
            GovernanceAudit {
                kind: "plan_draft_deleted",
                reference: fingerprint,
                at: now,
            },
        )
        .await?;
        self.session_checkpoint(
            c,
            Operation::Write,
            s.deadline,
            Checkpoint::BeforeSessionCommit,
            (&f, now),
        )?;
        tx.commit().await?;
        Ok(())
    }
}

/// The same refusals `request_plan_draft` applies before calling the planner.
async fn draft_blocked(
    tx: &mut Transaction<'_, Sqlite>,
    p: &ProjectId,
) -> Result<Option<&'static str>, AuthError> {
    let row = sqlx::query("SELECT EXISTS(SELECT 1 FROM plan_versions WHERE project_id=?1 AND state='active') AS active,coalesce((SELECT draft_plan_id FROM projects WHERE project_id=?1),?2) AS head")
        .bind(p.as_str())
        .bind(MAIN_PLAN)
        .fetch_one(&mut **tx)
        .await?;
    Ok(if row.try_get::<bool, _>("active")? {
        Some("active_plan")
    } else if row.try_get::<String, _>("head")? != MAIN_PLAN {
        Some("other_plan")
    } else {
        None
    })
}
