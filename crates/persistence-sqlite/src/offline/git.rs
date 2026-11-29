//! RC-04 offline repository side of planning and source pinning. The simulated
//! remote replaces GitHub only; consent, Broker key use, the publisher's reads,
//! source sealing and every later check are production code.
use super::*;
use crate::{
    PlanStore,
    controller_keys::{
        ControllerBootstrap, ControllerKey,
        github_app::{GitError, GitHubRemote, offline::OfflineGitHub},
        worker_auth::https::CodingPlans,
    },
    orchestration::{
        SyntheticCoordinator,
        coding::{CODING_CRITERION, CodingContext, CodingFormat, VerificationPolicy},
        coding::{commitment, tree_commitment},
        planning::PlanningError,
    },
};
use rolvya_domain::ids::{PlanId, PlanVersion};
use rolvya_plan_validator::Limits;
use sqlx::Row;
use std::{collections::BTreeMap, future::Future, pin::Pin};

/// Coding leaves and the one file each may change.
const CODING: [(&str, &str); 2] = [("task-a", "src/alpha.txt"), ("task-b", "src/beta.txt")];
const CODING_SECONDS: u32 = 300;

pub struct OfflineGit {
    remote: GitHubRemote,
    world: Arc<OfflineGitHub>,
    store: PlanStore,
    pub(super) key: Arc<ControllerKey>,
    policy: OfflineWorkerPolicy,
}
impl OfflineGit {
    pub async fn open(
        b: &ControllerBootstrap,
        registry: Arc<ProviderRegistry>,
        store: PlanStore,
    ) -> Result<Self, GitError> {
        let world = Arc::new(OfflineGitHub::default());
        Ok(Self {
            remote: GitHubRemote::open_offline(b, world.clone()).await?,
            world,
            store,
            key: Arc::new(
                b.load_existing()
                    .await
                    .map_err(|_| GitError::KeyUnavailable)?,
            ),
            policy: OfflineWorkerPolicy::new(registry),
        })
    }
    /// Contexts for a new plan. No current consent plans no coding work; any
    /// other failure plans nothing.
    pub(super) async fn planned(
        &self,
        p: &ProjectId,
    ) -> Result<BTreeMap<TaskId, CodingContext>, PlanningError> {
        match self.remote.offline_register(p).await {
            Ok(()) => self.contexts(p).ok_or(PlanningError::Unavailable),
            Err(GitError::Denied | GitError::Revoked) => Ok(BTreeMap::new()),
            Err(_) => Err(PlanningError::Unavailable),
        }
    }
    /// Deterministic for one simulated repository, so the context committed in
    /// the frozen plan can be recomputed. A mismatch fails the pin.
    fn contexts(&self, p: &ProjectId) -> Option<BTreeMap<TaskId, CodingContext>> {
        let (source, location) = self.world.source(p)?;
        let mut out = BTreeMap::new();
        for (task, path) in CODING {
            let test = format!("{task}-test");
            let name = path.strip_prefix("src/")?.strip_suffix(".txt")?;
            let expected = format!("{name}={}", expected_value(name));
            out.insert(
                TaskId::new(task).ok()?,
                CodingContext {
                    format: CodingFormat::V1,
                    installation: self.key.coding_installation(),
                    repository: source.repository,
                    repository_location: location.clone(),
                    base_commit: source.commit.clone(),
                    base_tree: source.tree.clone(),
                    source_sha256: tree_commitment(&source.files).ok()?,
                    paths: vec![path.into()],
                    verification: VerificationPolicy {
                        identity: "offline-verification-v1".into(),
                        // Data only: never executed by the controller.
                        commands: vec![vec![
                            "/usr/bin/dash".into(),
                            "-c".into(),
                            format!(
                                "read v < {path} && [ \"$v\" = {expected} ] && echo ROLVYA_COMPLETED_TEST {test}"
                            ),
                        ]],
                        required_tests: vec![test],
                        timeout_seconds: 30,
                        cpu_millis: 1000,
                        memory_mib: 512,
                        max_output_bytes: 1024,
                    },
                },
            );
        }
        Some(out)
    }
    /// Pins the source of active coding leaves that have none, through the real
    /// consented read. Returns the number of leaves that could not be pinned.
    pub(crate) async fn pin_pending(&self) -> Result<usize, OrchestrationError> {
        let rows = sqlx::query("SELECT t.project_id,t.plan_id,t.version,t.task_id FROM tasks t JOIN plan_versions v USING(project_id,plan_id,version) WHERE v.state='active' AND t.kind='executable_leaf' AND json_extract(t.definition,'$.acceptance_criteria[0]')=? AND NOT EXISTS(SELECT 1 FROM coding_sources s WHERE s.project_id=t.project_id AND s.plan_id=t.plan_id AND s.version=t.version AND s.task_id=t.task_id) ORDER BY t.project_id,t.task_id LIMIT 16")
            .bind(CODING_CRITERION)
            .fetch_all(&self.store.pool)
            .await?;
        let mut failed = 0;
        for row in rows {
            let task = TaskRef {
                plan: PlanKey {
                    project_id: ProjectId::new(row.get::<String, _>(0)).map_err(integrity)?,
                    plan_id: PlanId::new(row.get::<String, _>(1)).map_err(integrity)?,
                    version: PlanVersion::new(row.get::<i64, _>(2) as u64).map_err(integrity)?,
                },
                task_id: TaskId::new(row.get::<String, _>(3)).map_err(integrity)?,
            };
            if self.pin(&task).await.is_err() {
                failed += 1;
            }
        }
        Ok(failed)
    }
    async fn pin(&self, t: &TaskRef) -> Result<(), GitError> {
        let p = &t.plan.project_id;
        self.remote.offline_register(p).await?;
        let contexts = self.contexts(p).ok_or(GitError::Unavailable)?;
        let context = contexts.get(&t.task_id).ok_or(GitError::Unsupported)?;
        let co = self.coordinator(p).await.map_err(|_| GitError::Denied)?;
        self.remote.pin_coding_source(&co, t, context).await
    }
    async fn coordinator(&self, p: &ProjectId) -> Result<SyntheticCoordinator, OrchestrationError> {
        let mut co =
            SyntheticCoordinator::open(self.store.clone(), p, &self.policy, Limits::default())
                .await?;
        co.attach_coding_key(self.key.clone());
        Ok(co)
    }
}
impl CodingPlans for OfflineGit {
    fn open<'a>(
        &'a self,
        project: &'a ProjectId,
    ) -> Pin<
        Box<dyn Future<Output = Result<Arc<SyntheticCoordinator>, OrchestrationError>> + Send + 'a>,
    > {
        Box::pin(async move { Ok(Arc::new(self.coordinator(project).await?)) })
    }
}
fn integrity<E>(_: E) -> OrchestrationError {
    crate::StoreError::Integrity.into()
}
/// The value the plan's verification requires and the simulated worker writes.
pub(crate) fn expected_value(name: &str) -> &'static str {
    match name {
        "alpha" => "11",
        _ => "22",
    }
}
/// Turns a planned leaf into a typed coding leaf over `context`.
pub(super) fn coding_leaf(
    t: &mut PlannedTask,
    context: &CodingContext,
) -> Result<(), PlanningError> {
    let commitment = commitment(context).map_err(|_| PlanningError::Unavailable)?;
    t.scope = context.paths.clone();
    t.acceptance_criteria = vec![CODING_CRITERION.into()];
    t.context.sha256 = commitment.as_str().into();
    let execution = t.execution.as_mut().ok_or(PlanningError::Unavailable)?;
    execution.resources.timeout_seconds = CODING_SECONDS;
    execution.write_scope = WriteScope::Remote {
        repository: context.repository_location.clone(),
        git_ref: format!("refs/heads/rolvya/planned/{}", t.id.as_str()),
        paths: context.paths.clone(),
    };
    Ok(())
}
