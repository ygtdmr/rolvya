//! RC-04 simulated billing of the offline profile. The simulators state their own
//! final usage; the production ledger and capacity kernels decide what it closes.
//! Missing, running, unknown or uncertain evidence leaves every hold in place.
use super::*;
use crate::BeginImmediate as _;
use crate::{
    PlanStore, RequestId,
    finance::{
        FinanceError, FinancialAuthorization, FinancialCommand, FinancialRequest, LiabilityId,
        ReconciliationState,
    },
};
use sha2::{Digest as _, Sha256};
use std::{collections::BTreeMap, sync::Mutex};

/// Final simulated charges of one attempt. Every amount is invented.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Invoice {
    pub(crate) lease: LeaseRef,
    /// The stopped simulated tasks it covers, in a fixed order.
    pub(crate) tasks: Vec<String>,
    pub(crate) amount: CostBreakdown,
}
impl Invoice {
    /// The model account bills one unit per attempt, each stopped task one.
    pub(crate) fn new(lease: &LeaseRef, tasks: Vec<String>) -> Option<Self> {
        let compute = i64::try_from(tasks.len()).ok().filter(|n| *n > 0)?;
        Some(Self {
            lease: lease.clone(),
            tasks,
            amount: CostBreakdown {
                ai_api: money(1),
                compute: money(compute),
                storage: money(0),
                transfer: money(0),
            },
        })
    }
    pub(crate) fn evidence(&self) -> Option<EvidenceRef> {
        let bytes = serde_json::to_vec(&(&self.lease, &self.tasks, &self.amount)).ok()?;
        EvidenceRef::new(format!(
            "offline-invoice-{}",
            &crate::hex(Sha256::digest(bytes))[..40]
        ))
        .ok()
    }
    fn request(&self, revision: u64) -> Option<FinancialRequest> {
        Some(FinancialRequest {
            project: self.lease.task.plan.project_id.clone(),
            request_id: RequestId::new(format!(
                "offline-settle-{}",
                &self.evidence()?.as_str()[16..]
            ))
            .ok()?,
            actor: PrincipalId::new("offline-billing").ok()?,
            reason: "Simulated final invoice; no real charge".into(),
            command: FinancialCommand::Reconcile {
                liability: LiabilityId::new(self.lease.attempt_id.as_str()).ok()?,
                expected_revision: revision,
                settled: self.amount,
                remaining_hold: CostBreakdown {
                    ai_api: money(0),
                    compute: money(0),
                    storage: money(0),
                    transfer: money(0),
                },
                remaining_provisional: CostBreakdown {
                    ai_api: money(0),
                    compute: money(0),
                    storage: money(0),
                    transfer: money(0),
                },
                state: ReconciliationState::Final,
                evidence: self.evidence()?,
            },
        })
    }
}
/// Permits exactly one prepared reconciliation and nothing else.
struct Only<'a>(&'a FinancialRequest);
impl FinancialAuthorization for Only<'_> {
    fn permits(&self, _: &PrincipalId, r: &FinancialRequest, _: i64) -> bool {
        r == self.0 && matches!(r.command, FinancialCommand::Reconcile { .. })
    }
}

/// Final statements of the simulated model account, per attempt.
#[derive(Default)]
pub(crate) struct OfflineBilling(Mutex<BTreeMap<(ProjectId, String), EvidenceRef>>);
impl OfflineBilling {
    fn key(l: &LeaseRef) -> (ProjectId, String) {
        (
            l.task.plan.project_id.clone(),
            l.attempt_id.as_str().to_owned(),
        )
    }
    pub(crate) fn close(&self, invoice: &Invoice) -> Option<EvidenceRef> {
        let evidence = invoice.evidence()?;
        self.0
            .lock()
            .ok()?
            .insert(Self::key(&invoice.lease), evidence.clone());
        Some(evidence)
    }
    pub(crate) fn is_closed(&self, l: &LeaseRef, evidence: &EvidenceRef) -> bool {
        self.0
            .lock()
            .is_ok_and(|m| m.get(&Self::key(l)) == Some(evidence))
    }
}

/// Settles one ended attempt through the ledger. Only an attempt that has left
/// `admitted`, whose launch was observed finished, with a certain liability and no
/// restore hold, can be settled. Returns whether the liability is final.
pub(crate) async fn settle(store: &PlanStore, invoice: &Invoice) -> Result<bool, FinanceError> {
    let l = &invoice.lease;
    let (project, attempt) = (&l.task.plan.project_id, &l.attempt_id);
    let mut tx = store.pool.begin_immediate().await?;
    if !crate::controller_keys::operations::external_authority_available(&mut tx, project).await? {
        return Ok(false);
    }
    let ended: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM attempt_states s JOIN dispatch_operations d USING(project_id,attempt_id) WHERE s.project_id=? AND s.attempt_id=? AND s.state IN ('succeeded','fenced') AND d.state='finished')")
        .bind(project.as_str())
        .bind(attempt.as_str())
        .fetch_one(&mut *tx)
        .await?;
    let liability = crate::finance::liability(
        &mut tx,
        project,
        &LiabilityId::new(attempt.as_str())?,
        invoice.amount.compute.currency(),
    )
    .await?;
    let Some(liability) = liability.filter(|b| ended && !b.uncertain) else {
        return Ok(false);
    };
    if !liability.finalized {
        let request = invoice
            .request(liability.revision)
            .ok_or(FinanceError::InvalidInput)?;
        crate::finance::apply_in(&mut tx, &request, &Only(&request)).await?;
    }
    tx.commit().await?;
    Ok(true)
}
