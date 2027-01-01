//! The coding worker or separate verifier of one launched task, from its start to its
//! result. It opens no database, key file or repository, and accepts no option that
//! selects another controller, secret or work.
use super::{
    aws_fargate::{
        AwsIdentityError, DeliveredPossession, ExpectedExecution, SecretArn, TaskArn,
        execution::{TaskBootstrapLoader, verifier::VerifierCredential},
    },
    https::{
        agent::{AgentError, RemoteCoding},
        client::{ClientError, ControllerEndpoint, WorkerHttpClient},
        coding_worker::{self, CodingWorker},
        confine::Confinement,
        verifier::{RemoteExecution, VerifierHttpClient},
    },
};
use crate::{
    RequestId,
    admission::{Clock, SystemClock},
};
use rolvya_domain::worker::{Digest, FailureClass};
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
    /// Commands could not be kept away from the verifier's authority.
    Unconfined,
}
/// Exit codes of the two programs. A stopped task shows its code at AWS, also without a
/// container log, so the code names the reason: the first code of a group plus the place of
/// the error in its list. 2 stays a wrong command.
const CLOCK: u8 = 3;
const RUNTIME_LIMIT: u8 = 4;
const UNCONFINED: u8 = 5;
const REPORTED: u8 = 20;
const BOOTSTRAP: u8 = 40;
const CONTROLLER: u8 = 70;
const REJECTED: u8 = 80;
impl TaskEnd {
    pub fn exit_code(self) -> u8 {
        match self {
            Self::Submitted => 0,
            Self::Reported(e) => REPORTED + e as u8,
        }
    }
}
impl TaskError {
    pub fn exit_code(self) -> u8 {
        match self {
            Self::Clock => CLOCK,
            Self::RuntimeLimit => RUNTIME_LIMIT,
            Self::Unconfined => UNCONFINED,
            Self::Bootstrap(e) => BOOTSTRAP + e as u8,
            Self::Controller(ClientError::Rejected(e)) => REJECTED + e as u8,
            Self::Controller(ClientError::Endpoint) => CONTROLLER,
            Self::Controller(ClientError::TlsOrNetwork) => CONTROLLER + 1,
            Self::Controller(ClientError::Protocol) => CONTROLLER + 2,
            Self::Controller(ClientError::ResponseTooLarge) => CONTROLLER + 3,
            Self::Controller(ClientError::CredentialDeliveryUnknown) => CONTROLLER + 4,
            Self::Controller(ClientError::NotAuthenticated) => CONTROLLER + 5,
            Self::Controller(ClientError::Randomness) => CONTROLLER + 6,
        }
    }
}
impl std::fmt::Display for TaskError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "task: {self:?}")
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
    perform(endpoint, material, Path::new(WORKSPACE)).await
}
/// The same with a secret that the caller has already read: the test scenarios run the worker
/// as it is released, not as their own test build. The values grant nothing by themselves;
/// the controller checks the proof, the task and its own launch record.
#[doc(hidden)]
pub async fn run_delivered(
    controller: &str,
    (secret, version, task): (&str, &str, &str),
    value: &[u8],
    workspace: &Path,
) -> Result<TaskEnd, TaskError> {
    let endpoint = ControllerEndpoint::parse(controller)?;
    let (secret, task) = (SecretArn::parse(secret)?, TaskArn::parse(task)?);
    let now = SystemClock.now().map_err(|_| TaskError::Clock)?;
    let material = DeliveredPossession::parse_first(&secret, version, &task, value, now)?;
    perform(endpoint, material, workspace).await
}
/// The controller records a delivery only after the secret has its value, so a fast task
/// can know it earlier. A request in between is refused, and a worker never repeats its
/// first request. So every task waits once before it asks.
const DELIVERY_SETTLES: Duration = Duration::from_secs(2);
/// The attempt itself, once its one-use secret is known.
async fn perform(
    endpoint: ControllerEndpoint,
    material: DeliveredPossession,
    workspace: &Path,
) -> Result<TaskEnd, TaskError> {
    tokio::time::sleep(DELIVERY_SETTLES).await;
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
        finish(worker, workspace, now).await
    };
    tokio::time::timeout(limit, work)
        .await
        .map_err(|_| TaskError::RuntimeLimit)?
}
/// Verifies the result that this container was launched for, once, and submits a signed
/// report. The report says whether the commands passed; only the controller accepts a
/// result. `policy` and `executables` come from the container's command.
pub async fn verify(policy: Digest, executables: Digest) -> Result<(), TaskError> {
    // Before anything secret exists in this process.
    let confinement = Confinement::establish().map_err(|_| TaskError::Unconfined)?;
    let loader = TaskBootstrapLoader::for_current_task().await?;
    let endpoint = ControllerEndpoint::parse(loader.controller())?;
    let credential = loader.wait_verifier(&SystemClock).await?;
    let pinned = (policy, executables);
    report(
        endpoint,
        credential,
        Path::new(WORKSPACE),
        pinned,
        confinement,
    )
    .await
}
/// The verification itself, once the verifier has its key.
pub(super) async fn report(
    endpoint: ControllerEndpoint,
    credential: VerifierCredential,
    workspace: &Path,
    pinned: (Digest, Digest),
    confinement: Confinement,
) -> Result<(), TaskError> {
    tokio::time::sleep(DELIVERY_SETTLES).await;
    let now = SystemClock.now().map_err(|_| TaskError::Clock)?;
    let limit = u64::try_from(credential.expires_at() - now).map_err(|_| TaskError::Clock)?;
    let client = credential.into_client(endpoint)?;
    let work = check(client, workspace, pinned, confinement);
    // AWS has no limit on the run time of a task, so the task limits itself too.
    tokio::time::timeout(Duration::from_secs(limit), work)
        .await
        .map_err(|_| TaskError::RuntimeLimit)?
}
/// Fetches and re-derives everything, runs the pinned commands in a new directory
/// below `workspace`, and submits one signed report.
pub(super) async fn check(
    client: VerifierHttpClient,
    workspace: &Path,
    (policy, executables): (Digest, Digest),
    confinement: Confinement,
) -> Result<(), TaskError> {
    let now = || SystemClock.now().map_err(|_| TaskError::Clock);
    let inputs = client.inputs(now()?).await?;
    let host = RemoteExecution::launched(
        workspace.join("tree"),
        &inputs,
        policy,
        executables,
        confinement,
        now()?,
    )?;
    let report = client.execute(&inputs, host).await?;
    client.submit(report).await?;
    Ok(())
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controller_keys::worker_auth::https::wire::ErrorCode;
    #[test]
    fn every_exit_code_names_one_reason() {
        let rejected = |e| TaskError::Controller(ClientError::Rejected(e)).exit_code();
        // First and last error of each list: no group reaches the next one.
        assert_eq!(TaskEnd::Submitted.exit_code(), 0);
        for (code, expected) in [
            (TaskEnd::Reported(AgentError::Unavailable).exit_code(), 20),
            (TaskEnd::Reported(AgentError::Scope).exit_code(), 21),
            (
                TaskEnd::Reported(AgentError::HostedCliNotPermitted).exit_code(),
                38,
            ),
            (
                TaskError::Bootstrap(AwsIdentityError::InvalidInput).exit_code(),
                40,
            ),
            (
                TaskError::Bootstrap(AwsIdentityError::ResourceLimit).exit_code(),
                69,
            ),
            (TaskError::Controller(ClientError::Endpoint).exit_code(), 70),
            (
                TaskError::Controller(ClientError::Randomness).exit_code(),
                76,
            ),
            (rejected(ErrorCode::Unauthenticated), 80),
            (rejected(ErrorCode::InvalidArtifact), 94),
        ] {
            assert_eq!(code, expected);
        }
    }
}
