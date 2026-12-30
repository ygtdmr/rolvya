//! RC-04 offline-validation execution authorities.
//!
//! Compiled only with the `offline-validation` feature, which the packaged
//! production controller never enables. These types replace only what is
//! external to the controller: the main planner, the worker infrastructure and
//! the provider attestation. Every human, plan, budget, admission, fencing,
//! provider-registry and acceptance decision still runs through production code.
//!
//! All identities carry the `offline-` prefix (`synthetic/` for the existing R09
//! acceptance predicates). The production assignment and provider paths have no
//! policy accepting them.
use crate::{
    PrincipalId,
    admission::*,
    controller_keys::provider_accounts::{ProviderRegistry, offline::POOL},
    controller_keys::worker_auth::{
        aws_fargate::{
            AWS_PROVIDER,
            offline::{account_ref, retry_account_ref},
        },
        offline::OfflineFargate,
    },
    finance::EvidenceRef,
    orchestration::{
        ARTIFACT_CRITERION, GROUP_CRITERION, INPUTS_CRITERION, OrchestrationError,
        SyntheticAssignment, SyntheticExecutionAuthority,
        planning::{PlanFuture, PlanningAuthority, PlanningMode, PlanningRequest},
        runtime::{CodingExecution, ProjectExecution, RuntimeAuthority, RuntimeMode},
    },
    worker_simulation::{FakeBehavior, PeerEvidence, WorkerAuthority, WorkerOperation},
};
use rolvya_domain::{
    ids::{CapabilityRef, ProjectId, TaskId},
    money::{CostBreakdown, CostScenarios, Currency, Money},
    plan::*,
    worker::*,
};
use rolvya_plan_validator::{AssignmentDenial, AssignmentPolicy};
use std::sync::Arc;

pub const MODEL: &str = "offline/model";
pub const CONNECTION: &str = "offline-connection";
pub const WORKER: &str = "offline-worker";
/// The R09 acceptance kernel's fixed validator principal.
const VALIDATOR: &str = "synthetic-validator";
/// The coding acceptance kernel's fixed validator principal.
const CODING_VALIDATOR: &str = "coding-validator";
const CURRENCY: &str = "USD";

fn money(n: i64) -> Money {
    Money::new(n, Currency::new(CURRENCY).expect("static currency")).expect("static amount")
}
/// Per-attempt bound reserved by admission (minor units). Not a real charge.
pub fn attempt_maximum() -> CostBreakdown {
    CostBreakdown {
        ai_api: money(1),
        compute: money(2),
        storage: money(3),
        transfer: money(1),
    }
}
fn capabilities() -> DeclaredCapabilities {
    DeclaredCapabilities {
        models: vec![ModelName::new(MODEL).expect("static model")],
        efforts: vec![Effort::Medium],
        access_modes: vec![AccessMode::ApiKey],
        cpu_millis: 1000,
        memory_mib: 512,
        evidence: Some(CapabilityRef::new("offline-capability").expect("static ref")),
    }
}
fn assignment() -> ExecutionAssignment {
    let b = attempt_maximum();
    ExecutionAssignment {
        model: MODEL.into(),
        effort: Effort::Medium,
        access_mode: AccessMode::ApiKey,
        connection_ref: CONNECTION.into(),
        resources: ResourceRequirements {
            cpu_millis: 1000,
            memory_mib: 512,
            timeout_seconds: 60,
        },
        costs: CostScenarios {
            optimistic: b,
            expected: b,
            pessimistic: b,
        },
        write_scope: WriteScope::ReadOnly {},
        policy_refs: vec!["offline/no-spend".into()],
    }
}
fn evidence(s: String) -> Result<EvidenceRef, OrchestrationError> {
    EvidenceRef::new(s).map_err(|_| OrchestrationError::LimitExceeded)
}

pub use crate::controller_keys::worker_auth::https::confine::dispatch as verifier_command;
pub use crate::controller_keys::worker_auth::offline::run_verifier_process as verifier_process;
pub(crate) mod billing;
mod git;
mod planner;
pub use git::OfflineGit;
use git::coding_leaf;
pub(crate) use git::{coding_tasks, expected_value, lease, verification};
pub(crate) use planner::ModelTransport;
pub use planner::OfflinePlanner;

/// Executable leaves of the offline plan; each needs one AWS account enrollment.
pub const TASKS: [&str; 3] = ["task-a", "task-b", "task-c"];

/// The read-only leaf whose first simulated worker fails transiently. The kernel
/// classifies only synthetic leaves, so a coding leaf is never retried.
const RETRIED: &str = "task-c";
pub(crate) fn retried(task: &TaskId) -> bool {
    task.as_str() == RETRIED
}
/// Leaves that need a second, separately consented enrollment.
pub(crate) fn retried_tasks() -> impl Iterator<Item = &'static str> {
    TASKS.into_iter().filter(|t| *t == RETRIED)
}
/// Fixed by task and attempt ordinal: the kernel derives an assignment again after
/// admission and requires the identical value.
pub(crate) fn behavior(task: &TaskId, ordinal: u8) -> FakeBehavior {
    if retried(task) && ordinal == 1 {
        FakeBehavior::TransientFailure
    } else {
        FakeBehavior::Success
    }
}

/// The enrollment of one attempt: the task's own, then its single retry's.
fn attempt_account(task: &TaskId, ordinal: u8) -> Option<EvidenceRef> {
    match ordinal {
        1 => account_ref(task).ok(),
        2 => retry_account_ref(task).ok(),
        _ => None,
    }
}

fn offline_assignment(a: &ExecutionAssignment) -> Result<(), AssignmentDenial> {
    if a.model != MODEL {
        return Err(AssignmentDenial::UnknownModel);
    }
    if a.effort != Effort::Medium {
        return Err(AssignmentDenial::UnsupportedEffort);
    }
    if a.access_mode != AccessMode::ApiKey || a.connection_ref != CONNECTION {
        return Err(AssignmentDenial::UnauthorizedAccessMode);
    }
    Ok(())
}

/// Per-project offline execution authority. `scheduler` is the project's
/// recorded scheduling principal; the provider registry is the production
/// registry with the offline entitlement verifier.
pub struct OfflineAuthority {
    scheduler: PrincipalId,
    registry: Arc<ProviderRegistry>,
    fargate: Arc<OfflineFargate>,
}
impl AssignmentPolicy for OfflineAuthority {
    fn check(&self, a: &ExecutionAssignment) -> Result<(), AssignmentDenial> {
        offline_assignment(a)
    }
}
impl SchedulerPolicy for OfflineAuthority {
    fn permits(&self, owner: &PrincipalId, a: SchedulerAction<'_>, _: i64) -> bool {
        match a {
            SchedulerAction::Admit { request, .. } => {
                request.actor == *owner
                    && *owner == self.scheduler
                    && request.permit.provider.as_str() == AWS_PROVIDER
            }
            SchedulerAction::Dispatch { request, .. } => request.actor == *owner,
            SchedulerAction::Validate { request, .. } => request.actor.as_str() == VALIDATOR,
            SchedulerAction::Fence(r) => r.actor == *owner,
            SchedulerAction::Recover(r) => r.actor == *owner,
        }
    }
    fn provider_registry(&self) -> Option<&ProviderRegistry> {
        Some(&self.registry)
    }
}
/// Policy of the shared worker boundary (journal and HTTPS listener). It can
/// recheck an already admitted dispatch; it can never admit, validate or fence.
pub struct OfflineWorkerPolicy {
    registry: Arc<ProviderRegistry>,
}
impl OfflineWorkerPolicy {
    pub fn new(registry: Arc<ProviderRegistry>) -> Self {
        Self { registry }
    }
}
impl AssignmentPolicy for OfflineWorkerPolicy {
    fn check(&self, a: &ExecutionAssignment) -> Result<(), AssignmentDenial> {
        offline_assignment(a)
    }
}
impl SchedulerPolicy for OfflineWorkerPolicy {
    fn permits(&self, owner: &PrincipalId, a: SchedulerAction<'_>, _: i64) -> bool {
        matches!(a, SchedulerAction::Dispatch { request, .. } if request.actor == *owner)
    }
    fn provider_registry(&self) -> Option<&ProviderRegistry> {
        Some(&self.registry)
    }
}
/// Policy of the coding acceptance decision. It rechecks the held dispatch and
/// validates as the kernel's coding validator only; it cannot admit or fence, and
/// the kernel re-reads the independent verifier's grant and sealed report.
pub(crate) struct OfflineCodingValidator {
    registry: Arc<ProviderRegistry>,
}
impl AssignmentPolicy for OfflineCodingValidator {
    fn check(&self, a: &ExecutionAssignment) -> Result<(), AssignmentDenial> {
        offline_assignment(a)
    }
}
impl SchedulerPolicy for OfflineCodingValidator {
    fn permits(&self, owner: &PrincipalId, a: SchedulerAction<'_>, _: i64) -> bool {
        match a {
            SchedulerAction::Dispatch { request, .. } => request.actor == *owner,
            SchedulerAction::Validate { request, .. } => request.actor.as_str() == CODING_VALIDATOR,
            _ => false,
        }
    }
    fn provider_registry(&self) -> Option<&ProviderRegistry> {
        Some(&self.registry)
    }
}
fn peer_reference(b: &WorkerBinding) -> Option<EvidenceRef> {
    EvidenceRef::new(format!("offline-peer-{}", b.attempt_id.as_str())).ok()
}
impl WorkerAuthority for OfflineAuthority {
    fn permits(
        &self,
        p: &PeerEvidence,
        b: &WorkerBinding,
        _: WorkerOperation,
        c: Option<&DeclaredCapabilities>,
        _: i64,
    ) -> bool {
        peer_reference(b).is_some_and(|r| p.reference == r)
            && b.worker_id.as_str() == WORKER
            && c.is_some_and(|c| *c == capabilities())
    }
}
impl SyntheticExecutionAuthority for OfflineAuthority {
    fn actor(&self) -> PrincipalId {
        self.scheduler.clone()
    }
    fn assignment(
        &self,
        t: &PlannedTask,
        ordinal: u8,
        now: i64,
    ) -> Result<SyntheticAssignment, OrchestrationError> {
        // An enrollment's task role serves exactly one attempt, so the single retry
        // has its own. Without current Owner consent to it nothing is admitted.
        let account =
            attempt_account(&t.id, ordinal).ok_or(OrchestrationError::VerificationUnavailable)?;
        let valid_until = self
            .fargate
            .ready(&t.plan.project_id, &account)
            .filter(|until| *until > now)
            .ok_or(OrchestrationError::VerificationUnavailable)?;
        Ok(SyntheticAssignment {
            permit: ExecutionPermit {
                id: evidence(format!("offline-cap-{}-{ordinal}", t.id.as_str()))?,
                provider: evidence(AWS_PROVIDER.into())?,
                account,
                pool: evidence(POOL.into())?,
                executor: PrincipalId::new(WORKER)
                    .map_err(|_| OrchestrationError::LimitExceeded)?,
                maximum: attempt_maximum(),
                // Stable: the kernel derives this permit again after admission and
                // requires the identical value.
                valid_until,
            },
            capabilities: capabilities(),
            seed: u64::from(ordinal),
            behavior: behavior(&t.id, ordinal),
        })
    }
    fn peer(&self, b: &WorkerBinding) -> PeerEvidence {
        PeerEvidence {
            reference: peer_reference(b).expect("bounded attempt identifier"),
        }
    }
}

/// Offline runtime: every activated plan receives the offline authority for its
/// recorded scheduling principal. Admission still requires an Owner budget, a
/// verified offline provider connection and the production gates.
pub struct OfflineRuntime {
    registry: Arc<ProviderRegistry>,
    fargate: Arc<OfflineFargate>,
    coding: CodingExecution,
}
impl OfflineRuntime {
    pub fn new(
        registry: Arc<ProviderRegistry>,
        fargate: Arc<OfflineFargate>,
        git: &OfflineGit,
    ) -> Self {
        Self {
            registry,
            fargate,
            coding: CodingExecution::new(git.key.clone()),
        }
    }
}
impl RuntimeAuthority for OfflineRuntime {
    type Authority = OfflineAuthority;
    type Adapter = OfflineFargate;
    fn mode(&self) -> RuntimeMode {
        RuntimeMode::Synthetic
    }
    fn for_project(
        &self,
        _: &ProjectId,
        scheduler: &PrincipalId,
    ) -> Option<ProjectExecution<OfflineAuthority, OfflineFargate>> {
        Some(ProjectExecution {
            authority: Arc::new(OfflineAuthority {
                scheduler: scheduler.clone(),
                registry: self.registry.clone(),
                fargate: self.fargate.clone(),
            }),
            adapter: self.fargate.clone(),
            coding: Some(self.coding.clone()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_task_has_one_enrollment_per_attempt_and_at_most_one_retry() {
        let account = |task: &str, n| attempt_account(&TaskId::new(task).unwrap(), n);
        let is = |task: &str, n| account(task, n).map(|a| a.as_str().to_owned());
        assert_eq!(is("task-c", 1).as_deref(), Some("offline-aws-task-c"));
        assert_eq!(is("task-c", 2).as_deref(), Some("offline-retry-task-c"));
        assert_eq!(is("task-a", 1).as_deref(), Some("offline-aws-task-a"));
        for (task, n) in [("task-c", 0), ("task-c", 3), ("task-a", 2), ("task-b", 2)] {
            assert_eq!(account(task, n), None, "{task} {n}");
        }
        let fails = |task: &str, n| {
            behavior(&TaskId::new(task).unwrap(), n) == FakeBehavior::TransientFailure
        };
        assert!(fails("task-c", 1));
        assert!(!fails("task-c", 2) && !fails("task-a", 1) && !fails("task-b", 1));
    }
}
