//! The coding worker of one launched task, from its start to its result. It opens no
//! database, key file or repository, and accepts no option that selects another
//! controller, secret or work.
use super::{
    aws_fargate::{AwsIdentityError, ExpectedExecution, execution::TaskBootstrapLoader},
    https::{
        agent::{AgentError, RemoteCoding},
        client::{ClientError, ControllerEndpoint, WorkerHttpClient},
        coding_worker::{self, CodingWorker},
    },
};
use crate::{
    RequestId,
    admission::{Clock, SystemClock},
};
use rolvya_domain::worker::FailureClass;
use std::{path::Path, time::Duration};

/// The task definition mounts its only writable volume here.
pub const WORKSPACE: &str = "/workspace";

/// How a task ended. Neither variant is an accepted result: that needs the
/// controller's independent verification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskEnd {
    Submitted,
    /// No result; the controller was told so.
    Reported(AgentError),
}
/// Why a task stopped without telling the controller. Names only, never a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskError {
    Bootstrap(AwsIdentityError),
    Controller(ClientError),
    Clock,
    RuntimeLimit,
}
impl std::fmt::Display for TaskError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "coding task: {self:?}")
    }
}
impl std::error::Error for TaskError {}
impl From<AwsIdentityError> for TaskError {
    fn from(e: AwsIdentityError) -> Self {
        Self::Bootstrap(e)
    }
}
impl From<ClientError> for TaskError {
    fn from(e: ClientError) -> Self {
        Self::Controller(e)
    }
}

/// Runs the attempt that this container was launched for, once.
pub async fn run() -> Result<TaskEnd, TaskError> {
    let loader = TaskBootstrapLoader::for_current_task().await?;
    let endpoint = ControllerEndpoint::parse(loader.controller())?;
    let material = loader.wait(&SystemClock).await?;
    let mut client = WorkerHttpClient::pinned(endpoint, material.controller())?;
    let challenge = material.challenge();
    let execution = challenge.execution.clone();
    let claim = RequestId::new(format!("task-claim-{}", challenge.id.as_str()))
        .map_err(|_| ClientError::Protocol)?;
    material.authenticate(&mut client, claim).await?;
    // AWS has no limit on the run time of a task, so the task limits itself too.
    let limit = Duration::from_secs(execution.workload.runtime_seconds.into());
    let work = async {
        let worker = begin(client, &execution, &SystemClock).await?;
        let now = SystemClock.now().map_err(|_| TaskError::Clock)?;
        finish(worker, Path::new(WORKSPACE), now).await
    };
    tokio::time::timeout(limit, work)
        .await
        .map_err(|_| TaskError::RuntimeLimit)?
}
/// Takes the lease of the sealed work with an authenticated client.
pub(super) async fn begin(
    client: WorkerHttpClient,
    execution: &ExpectedExecution,
    clock: &impl Clock,
) -> Result<CodingWorker, ClientError> {
    let now = || clock.now().map_err(|_| ClientError::Protocol);
    // Same request identity as `CodingWorker::begin`: an idempotent replay.
    let id = RequestId::new("coding-work-v1").map_err(|_| ClientError::Protocol)?;
    let work = client.coding_work(id, now()?).await?;
    let capabilities = coding_worker::capabilities(&work, execution)?;
    CodingWorker::begin(client, capabilities, now()?).await
}
/// The model steps and the result of a worker that holds its lease.
pub(in crate::controller_keys) async fn finish(
    mut worker: CodingWorker,
    workspace: &Path,
    now: i64,
) -> Result<TaskEnd, TaskError> {
    let directory = workspace.join(&worker.work().identity.as_str()[..24]);
    let verification = format!("independent-{}", worker.work().binding.attempt_id.as_str());
    let result = match RemoteCoding::through_controller(worker.work(), directory) {
        Ok(host) => worker.execute_provider(host, verification, now).await,
        Err(e) => Err(e),
    };
    match result {
        Ok(_) => Ok(TaskEnd::Submitted),
        Err(e) => {
            worker.fail(class(e)).await?;
            Ok(TaskEnd::Reported(e))
        }
    }
}
fn class(e: AgentError) -> FailureClass {
    match e {
        AgentError::Timeout
        | AgentError::RateLimited
        | AgentError::ProviderUnavailable
        | AgentError::Unavailable => FailureClass::Transient,
        AgentError::Cancelled => FailureClass::Cancelled,
        _ => FailureClass::Permanent,
    }
}
