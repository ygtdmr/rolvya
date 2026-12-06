//! RC-03 human Owner planning: request a frozen draft from the installed main
//! planner and review it before the separate exact-action activation.
//!
//! Drafting is Owner-only and creates no spending, admission or activation
//! authority. Planner output is untrusted: it must keep the controller-assigned
//! key and pass full Rust validation under the planning authority's assignment
//! policy, or nothing is stored. The planner runs between two short SQLite
//! transactions, never inside one; the second transaction re-establishes Owner
//! authority and rejects a head that changed meanwhile.
use super::*;
use crate::orchestration::planning::{Assignments, PlanningError, PlanningMode, PlanningRequest};
use rolvya_domain::{
    ids::{PlanId, PlanVersion},
    money::{CostBreakdown, Money},
    plan::{PlanContent, PlanKey, TaskKind},
};
use rolvya_plan_validator::Limits;

/// Fixed plan identifier for human-requested main plans.
pub(super) const MAIN_PLAN: &str = "main";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanDraftReceipt {
    pub plan_id: String,
    pub version: u64,
    pub fingerprint: String,
    pub tasks: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewCosts {
    pub currency: String,
    pub ai_api: String,
    pub compute: String,
    pub storage: String,
    pub transfer: String,
    pub total: String,
}
impl ReviewCosts {
    fn from(b: &CostBreakdown) -> Result<Self, AuthError> {
        let s = |m: Money| m.minor_units().to_string();
        Ok(Self {
            currency: b.ai_api.currency().to_string(),
            ai_api: s(b.ai_api),
            compute: s(b.compute),
            storage: s(b.storage),
            transfer: s(b.transfer),
            total: s(b.total().map_err(|_| AuthError::Storage)?),
        })
    }
}

/// Like the panel snapshot, never the task instructions, context reference or
/// provider connection reference: those stay controller-private.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewTask {
    pub id: String,
    pub parent: Option<String>,
    pub kind: &'static str,
    pub required: bool,
    pub dependencies: Vec<String>,
    pub goal: String,
    pub acceptance_criteria: Vec<String>,
    pub model: Option<String>,
    pub effort: Option<rolvya_domain::plan::Effort>,
    pub access_mode: Option<rolvya_domain::plan::AccessMode>,
    pub expected_total: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewBudget {
    pub version: u64,
    pub currency: String,
    pub ceiling: String,
    pub headroom: String,
}

/// Everything the Owner must see before deliberately activating a frozen draft.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanReview {
    pub planning: PlanningMode,
    pub plan_id: String,
    pub version: u64,
    pub fingerprint: String,
    pub state: &'static str,
    /// Whether this version is the project's current head; only the head draft
    /// can be activated.
    pub head: bool,
    /// The Owner's goal for this version, when it was recorded (RC-10 plan
    /// conversations). Never instructions to the controller.
    pub goal: Option<String>,
    pub tasks: Vec<ReviewTask>,
    pub optimistic: ReviewCosts,
    pub expected: ReviewCosts,
    pub pessimistic: ReviewCosts,
    /// `None` until an Owner has approved any ceiling.
    pub budget: Option<ReviewBudget>,
}

/// Outcome of an Owner plan review read. `NoPlan` is the only state in which a
/// browser may offer a draft request; an unreadable head is an error instead.
#[derive(Debug)]
pub enum PlanReviewRead {
    /// Not a current Owner of this project; nothing is disclosed.
    Denied,
    /// The project has no draft or active plan.
    NoPlan,
    Review(Box<PlanReview>),
}

impl HumanAuth {
    /// Owner-only: ask the installed planner for the project's next frozen draft.
    pub async fn request_plan_draft(
        &self,
        h: &SessionHandle,
        p: &ProjectId,
        goal: &str,
        c: &BrowserContext,
    ) -> Result<PlanDraftReceipt, AuthError> {
        // Phase 1: current Owner authority and the controller-assigned key.
        let (mut tx, f, now) = self.browser_transaction(c, Operation::Write).await?;
        let s = self
            .project_scope(&mut tx, h, &f, p, ProjectPermission::Govern, now)
            .await?;
        let (expected, key) = next_key(&mut tx, p).await?;
        let request = PlanningRequest::new(key, goal).map_err(|_| AuthError::InvalidInput)?;
        self.session_checkpoint(
            c,
            Operation::Write,
            s.deadline,
            Checkpoint::BeforeSessionCommit,
            (&f, now),
        )?;
        tx.commit().await?;
        // The planner runs outside every transaction; its output is untrusted.
        let content = self.planning.produce(&request).await.map_err(|e| match e {
            PlanningError::InvalidGoal => AuthError::InvalidInput,
            PlanningError::Unavailable => AuthError::Unavailable,
        })?;
        if content.key != request.key {
            return Err(AuthError::Denied);
        }
        let assignments = Assignments(self.planning.as_ref());
        let valid = rolvya_plan_validator::validate(&content, &assignments, Limits::default())
            .map_err(|_| AuthError::Denied)?;
        // Phase 2: authority again, then the stale-checked atomic draft save.
        let (mut tx, f, now) = self.browser_transaction(c, Operation::Write).await?;
        let s = self
            .project_scope(&mut tx, h, &f, p, ProjectPermission::Govern, now)
            .await?;
        let revision = crate::save_draft_in(&mut tx, &valid, expected.as_ref())
            .await
            .map_err(|e| match e {
                crate::StoreError::StaleRevision
                | crate::StoreError::AlreadyActive
                | crate::StoreError::Conflict => AuthError::StaleVersion,
                _ => AuthError::Denied,
            })?;
        // The goal behind this version; a retried identical draft keeps its row.
        sqlx::query("INSERT INTO plan_conversations(project_id,plan_id,version,goal,created_at) VALUES(?,?,?,?,?) ON CONFLICT(project_id,plan_id,version) DO NOTHING")
            .bind(p.as_str())
            .bind(revision.key().plan_id.as_str())
            .bind(i64::try_from(revision.key().version.get()).map_err(|_| AuthError::Storage)?)
            .bind(&request.goal)
            .bind(now)
            .execute(&mut *tx)
            .await?;
        self.governance_event(
            &mut tx,
            p,
            s.user()?,
            &c.request_id,
            GovernanceAudit {
                kind: "plan_drafted",
                reference: revision.fingerprint(),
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
        Ok(PlanDraftReceipt {
            plan_id: revision.key().plan_id.as_str().to_owned(),
            version: revision.key().version.get(),
            fingerprint: revision.fingerprint().to_owned(),
            tasks: content.tasks.len(),
        })
    }

    /// Owner-only review of the current head (draft or active), re-validated
    /// under the planning authority's assignment policy. A head that cannot be
    /// read or re-validated is `Unavailable`, never `NoPlan`.
    pub async fn plan_review(
        &self,
        h: &SessionHandle,
        p: &ProjectId,
        c: &BrowserContext,
    ) -> Result<PlanReviewRead, AuthError> {
        self.plan_review_at(h, p, None, c).await
    }

    /// Owner-only review of one stored version, the head when `at` is `None`.
    /// A version that does not exist (or was deleted) reads as `NoPlan`.
    pub async fn plan_review_at(
        &self,
        h: &SessionHandle,
        p: &ProjectId,
        at: Option<(&str, u64)>,
        c: &BrowserContext,
    ) -> Result<PlanReviewRead, AuthError> {
        let (mut tx, f, now) = self.browser_transaction(c, Operation::Read).await?;
        self.session_row(&mut tx, h, &f, now, false).await?;
        let s = match self
            .project_scope(&mut tx, h, &f, p, ProjectPermission::Read, now)
            .await
        {
            Ok(s) if s.membership.role == ProjectRole::Owner => s,
            Ok(_) | Err(AuthError::Denied) => return Ok(PlanReviewRead::Denied),
            Err(e) => return Err(e),
        };
        let head = head_key(&mut tx, p).await?;
        let key = match at {
            None => head.clone(),
            Some((plan, version)) => {
                let key = PlanKey {
                    project_id: p.clone(),
                    plan_id: PlanId::new(plan).map_err(|_| AuthError::InvalidInput)?,
                    version: PlanVersion::new(version).map_err(|_| AuthError::InvalidInput)?,
                };
                let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM plan_versions WHERE project_id=? AND plan_id=? AND version=?)")
                    .bind(p.as_str())
                    .bind(key.plan_id.as_str())
                    .bind(i64::try_from(version).map_err(|_| AuthError::InvalidInput)?)
                    .fetch_one(&mut *tx)
                    .await?;
                exists.then_some(key)
            }
        };
        let Some(key) = key else {
            self.session_checkpoint(
                c,
                Operation::Read,
                s.deadline,
                Checkpoint::BeforeSessionCommit,
                (&f, now),
            )?;
            tx.commit().await?;
            return Ok(PlanReviewRead::NoPlan);
        };
        let assignments = Assignments(self.planning.as_ref());
        let stored = crate::read_plan(&mut tx, &key, &assignments, Limits::default())
            .await
            .map_err(|_| AuthError::Unavailable)?;
        let budget = match crate::finance::snapshot(&mut tx, p).await {
            Ok(b) if b.version > 0 => Some(ReviewBudget {
                version: b.version,
                currency: b.ceiling.currency().to_string(),
                ceiling: b.ceiling.minor_units().to_string(),
                headroom: b.headroom.minor_units().to_string(),
            }),
            _ => None,
        };
        let goal: Option<String> = sqlx::query_scalar(
            "SELECT goal FROM plan_conversations WHERE project_id=? AND plan_id=? AND version=?",
        )
        .bind(p.as_str())
        .bind(key.plan_id.as_str())
        .bind(i64::try_from(key.version.get()).map_err(|_| AuthError::Storage)?)
        .fetch_optional(&mut *tx)
        .await?
        .flatten();
        let mut review = review(
            self.planning.mode(),
            &stored.content,
            stored.revision.fingerprint(),
            stored.active,
            budget,
        )?;
        review.head = head.as_ref() == Some(&key);
        review.goal = goal;
        self.session_checkpoint(
            c,
            Operation::Read,
            s.deadline,
            Checkpoint::BeforeSessionCommit,
            (&f, now),
        )?;
        tx.commit().await?;
        Ok(PlanReviewRead::Review(Box::new(review)))
    }
}

/// Current head key, if any.
async fn head_key(
    tx: &mut Transaction<'_, Sqlite>,
    p: &ProjectId,
) -> Result<Option<PlanKey>, AuthError> {
    let row = sqlx::query("SELECT draft_plan_id,draft_version FROM projects WHERE project_id=?")
        .bind(p.as_str())
        .fetch_optional(&mut **tx)
        .await?
        .ok_or(AuthError::Denied)?;
    let (Some(id), Some(v)) = (
        row.try_get::<Option<String>, _>("draft_plan_id")?,
        row.try_get::<Option<i64>, _>("draft_version")?,
    ) else {
        return Ok(None);
    };
    Ok(Some(PlanKey {
        project_id: p.clone(),
        plan_id: PlanId::new(id).map_err(|_| AuthError::Storage)?,
        version: PlanVersion::new(u64::try_from(v).map_err(|_| AuthError::Storage)?)
            .map_err(|_| AuthError::Storage)?,
    }))
}

/// The expected head and the next key. One active plan per project: once a plan
/// is active, no further draft is accepted (supersession is not implemented).
async fn next_key(
    tx: &mut Transaction<'_, Sqlite>,
    p: &ProjectId,
) -> Result<(Option<crate::Revision>, PlanKey), AuthError> {
    let active: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM plan_versions WHERE project_id=? AND state='active')",
    )
    .bind(p.as_str())
    .fetch_one(&mut **tx)
    .await?;
    if active {
        return Err(AuthError::Conflict);
    }
    let head = crate::head(tx, p).await.map_err(|_| AuthError::Denied)?;
    // A different existing draft identity is never silently replaced.
    if head
        .as_ref()
        .is_some_and(|h| h.key().plan_id.as_str() != MAIN_PLAN)
    {
        return Err(AuthError::Conflict);
    }
    // Past the highest stored or deleted version: a number is never reused.
    let highest: i64 = sqlx::query_scalar(
        "SELECT max(coalesce((SELECT max(version) FROM plan_versions WHERE project_id=?1 AND plan_id=?2),0),coalesce((SELECT max(version) FROM plan_conversations WHERE project_id=?1 AND plan_id=?2),0))",
    )
    .bind(p.as_str())
    .bind(MAIN_PLAN)
    .fetch_one(&mut **tx)
    .await?;
    let next = u64::try_from(highest)
        .map_err(|_| AuthError::Storage)?
        .checked_add(1)
        .ok_or(AuthError::Unavailable)?;
    let key = PlanKey {
        project_id: p.clone(),
        plan_id: PlanId::new(MAIN_PLAN).map_err(|_| AuthError::Storage)?,
        version: PlanVersion::new(next).map_err(|_| AuthError::Unavailable)?,
    };
    Ok((head, key))
}

fn review(
    planning: PlanningMode,
    plan: &PlanContent,
    fingerprint: &str,
    active: bool,
    budget: Option<ReviewBudget>,
) -> Result<PlanReview, AuthError> {
    let mut scenarios: [Option<CostBreakdown>; 3] = [None, None, None];
    let add = |a: Option<CostBreakdown>, b: &CostBreakdown| -> Result<CostBreakdown, AuthError> {
        let Some(a) = a else { return Ok(*b) };
        let sum = |x: Money, y: Money| x.checked_add(y).map_err(|_| AuthError::Storage);
        Ok(CostBreakdown {
            ai_api: sum(a.ai_api, b.ai_api)?,
            compute: sum(a.compute, b.compute)?,
            storage: sum(a.storage, b.storage)?,
            transfer: sum(a.transfer, b.transfer)?,
        })
    };
    let mut tasks = Vec::with_capacity(plan.tasks.len());
    for t in &plan.tasks {
        if let Some(e) = &t.execution {
            for (slot, b) in scenarios.iter_mut().zip([
                &e.costs.optimistic,
                &e.costs.expected,
                &e.costs.pessimistic,
            ]) {
                *slot = Some(add(*slot, b)?);
            }
        }
        tasks.push(ReviewTask {
            id: t.id.as_str().to_owned(),
            parent: t.parent.as_ref().map(|r| r.task_id.as_str().to_owned()),
            kind: match t.kind {
                TaskKind::Group => "group",
                TaskKind::ExecutableLeaf => "executable_leaf",
            },
            required: t.required,
            dependencies: t
                .dependencies
                .iter()
                .map(|d| d.task_id.as_str().to_owned())
                .collect(),
            goal: t.goal.clone(),
            acceptance_criteria: t.acceptance_criteria.clone(),
            model: t.execution.as_ref().map(|e| e.model.clone()),
            effort: t.execution.as_ref().map(|e| e.effort),
            access_mode: t.execution.as_ref().map(|e| e.access_mode),
            expected_total: t
                .execution
                .as_ref()
                .map(|e| {
                    e.costs
                        .expected
                        .total()
                        .map(|m| m.minor_units().to_string())
                })
                .transpose()
                .map_err(|_| AuthError::Storage)?,
        });
    }
    // A plan without executable leaves cannot pass validation.
    let [Some(optimistic), Some(expected), Some(pessimistic)] = scenarios else {
        return Err(AuthError::Storage);
    };
    Ok(PlanReview {
        planning,
        plan_id: plan.key.plan_id.as_str().to_owned(),
        version: plan.key.version.get(),
        fingerprint: fingerprint.to_owned(),
        state: if active { "active" } else { "draft" },
        head: false,
        goal: None,
        tasks,
        optimistic: ReviewCosts::from(&optimistic)?,
        expected: ReviewCosts::from(&expected)?,
        pessimistic: ReviewCosts::from(&pessimistic)?,
        budget,
    })
}
