//! RC-03 main-planner boundary.
//!
//! The approved main agent constructs the entire hierarchical plan and DAG before
//! execution. Whatever produces it, the output is **untrusted** until the Rust
//! validator accepts it under the authority's own assignment policy; an invalid
//! plan is never stored, partially or otherwise. Producing a draft creates no
//! spending, admission or activation authority: activation remains a separate,
//! exact-action human Owner effect.
//!
//! Production composes [`ClosedPlanning`], which produces nothing and accepts no
//! assignment. Model-backed planners are not implemented here; deterministic
//! synthetic planners are supplied only by tests until a separately reviewed
//! offline profile (RC-04) exists.
use rolvya_domain::plan::{ExecutionAssignment, PlanContent, PlanKey};
use rolvya_plan_validator::{AssignmentDenial, AssignmentPolicy};
use serde::Serialize;
use std::{future::Future, pin::Pin};

/// Bounded human planning goal. Not instructions to the controller.
pub const MAX_GOAL_BYTES: usize = 1024;

/// What the installed planner may produce. Reported to the panel and audit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanningMode {
    /// No planner is installed: planning requests are unavailable.
    Closed,
    /// Deterministic synthetic/offline planner; never a paid provider.
    Synthetic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanningError {
    /// No planner is configured or it refused without producing output.
    Unavailable,
    /// The goal is empty, oversized or contains control characters.
    InvalidGoal,
}

/// Exact identity the controller assigns; the planner cannot choose another key.
#[derive(Debug, Clone)]
pub struct PlanningRequest {
    pub key: PlanKey,
    pub goal: String,
}
impl PlanningRequest {
    pub fn new(key: PlanKey, goal: &str) -> Result<Self, PlanningError> {
        if goal.trim().is_empty()
            || goal.len() > MAX_GOAL_BYTES
            || goal.chars().any(|c| c.is_control() && c != '\n')
        {
            return Err(PlanningError::InvalidGoal);
        }
        Ok(Self {
            key,
            goal: goal.to_owned(),
        })
    }
}

pub type PlanFuture<'a> =
    Pin<Box<dyn Future<Output = Result<PlanContent, PlanningError>> + Send + 'a>>;

/// Planner plus the assignment policy that its plans are validated against.
/// `produce` runs outside every SQLite transaction and may be slow; its output
/// is untrusted. `check` must be bounded and side-effect-free.
pub trait PlanningAuthority: Send + Sync + 'static {
    fn mode(&self) -> PlanningMode;
    fn produce<'a>(&'a self, request: &'a PlanningRequest) -> PlanFuture<'a>;
    fn check(&self, assignment: &ExecutionAssignment) -> Result<(), AssignmentDenial>;
}

/// Borrowed adapter so a dynamic planning authority satisfies the validator.
pub(crate) struct Assignments<'a>(pub &'a dyn PlanningAuthority);
impl AssignmentPolicy for Assignments<'_> {
    fn check(&self, assignment: &ExecutionAssignment) -> Result<(), AssignmentDenial> {
        self.0.check(assignment)
    }
}

/// The production default: no planner, no accepted assignment.
pub struct ClosedPlanning;
impl PlanningAuthority for ClosedPlanning {
    fn mode(&self) -> PlanningMode {
        PlanningMode::Closed
    }
    fn produce<'a>(&'a self, _: &'a PlanningRequest) -> PlanFuture<'a> {
        Box::pin(async { Err(PlanningError::Unavailable) })
    }
    fn check(&self, _: &ExecutionAssignment) -> Result<(), AssignmentDenial> {
        Err(AssignmentDenial::UnauthorizedAccessMode)
    }
}

#[cfg(test)]
pub(crate) mod synthetic {
    //! Test-only deterministic planner over the existing R09 synthetic shape.
    use super::*;
    use crate::orchestration::{ARTIFACT_CRITERION, GROUP_CRITERION, INPUTS_CRITERION};
    use crate::resilience::common::{group, task, task_ref};
    use rolvya_domain::{ids::TaskId, plan::RootPolicy};
    use std::sync::Mutex;

    /// Produces `group-g{task-a,task-b} -> task-c`, or a tampered variant.
    #[derive(Default)]
    pub(crate) struct SyntheticPlanner {
        pub tamper: Mutex<Option<fn(&mut PlanContent)>>,
        pub requests: Mutex<Vec<PlanningRequest>>,
    }
    impl PlanningAuthority for SyntheticPlanner {
        fn mode(&self) -> PlanningMode {
            PlanningMode::Synthetic
        }
        fn produce<'a>(&'a self, request: &'a PlanningRequest) -> PlanFuture<'a> {
            Box::pin(async move {
                self.requests.lock().unwrap().push(request.clone());
                let key = &request.key;
                let mut g = group("group-g", key);
                g.goal = request.goal.clone();
                g.acceptance_criteria = vec![GROUP_CRITERION.into()];
                let mut a = task("task-a", key);
                a.parent = Some(task_ref(&g));
                a.acceptance_criteria = vec![ARTIFACT_CRITERION.into()];
                let mut b = a.clone();
                b.id = TaskId::new("task-b").unwrap();
                let mut c = task("task-c", key);
                c.dependencies = vec![task_ref(&g)];
                c.acceptance_criteria = vec![ARTIFACT_CRITERION.into(), INPUTS_CRITERION.into()];
                let mut plan = PlanContent {
                    schema_version: 1,
                    key: key.clone(),
                    root_policy: RootPolicy::Forest,
                    tasks: vec![g, a, b, c],
                };
                if let Some(tamper) = *self.tamper.lock().unwrap() {
                    tamper(&mut plan);
                }
                Ok(plan)
            })
        }
        fn check(&self, assignment: &ExecutionAssignment) -> Result<(), AssignmentDenial> {
            crate::resilience::synthetic::Authority::default().check(assignment)
        }
    }
}
