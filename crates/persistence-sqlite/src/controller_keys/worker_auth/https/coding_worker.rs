//! Reusable authenticated coding session. Optional provider execution lives in
//! `agent` and requires an opaque, separately established remote capability.
use super::client::{ClientError, WorkerHttpClient};
use crate::controller_keys::github_app::PinnedSource;
use crate::orchestration::coding::{work::CodingWork, *};
use rolvya_domain::{
    ids::{CapabilityRef, MessageId},
    worker::*,
};

pub struct CodingWorker {
    /// Shared, so that heartbeats can be sent while a model call is running.
    client: std::sync::Arc<WorkerHttpClient>,
    work: CodingWork,
    source: PinnedSource,
    sequence: u64,
    stopped: bool,
    #[cfg(test)]
    pub(in crate::controller_keys) beat: Option<std::time::Duration>,
}
/// What the launched task may use: the model settings of its sealed work and the size
/// of its own container. The controller compares this with its launch record.
pub(in crate::controller_keys::worker_auth) fn capabilities(
    work: &CodingWork,
    e: &super::super::aws_fargate::ExpectedExecution,
) -> Result<DeclaredCapabilities, ClientError> {
    Ok(DeclaredCapabilities {
        models: vec![work.profile.model.clone()],
        efforts: vec![work.profile.effort],
        access_modes: vec![work.profile.access_mode],
        cpu_millis: e.workload.cpu_units * 1000 / 1024,
        memory_mib: e.workload.memory_mib,
        evidence: Some(
            CapabilityRef::new(format!("aws-approved-{}", &e.operation_token[..32]))
                .map_err(|_| ClientError::Protocol)?,
        ),
    })
}
impl CodingWorker {
    pub async fn proxy_request(
        &self,
        r: super::proxy::ProxyRequest,
    ) -> Result<super::proxy::ProxyReply, ClientError> {
        self.proxy_call(r).await
    }
    /// The same request without a borrow of the worker, which must send heartbeats.
    pub(super) fn proxy_call(
        &self,
        r: super::proxy::ProxyRequest,
    ) -> impl Future<Output = Result<super::proxy::ProxyReply, ClientError>> + use<> {
        let client = self.client.clone();
        let expected = r.work == self.work.identity;
        async move {
            if !expected {
                return Err(ClientError::Protocol);
            }
            client.model_proxy(r).await
        }
    }
    pub async fn begin(
        client: WorkerHttpClient,
        capabilities: DeclaredCapabilities,
        now: i64,
    ) -> Result<Self, ClientError> {
        let work = client
            .coding_work(
                crate::RequestId::new("coding-work-v1").map_err(|_| ClientError::Protocol)?,
                now,
            )
            .await?;
        let source = client.coding_source(&work).await?;
        let mut s = Self {
            client: client.into(),
            work,
            source,
            sequence: 1,
            stopped: false,
            #[cfg(test)]
            beat: None,
        };
        s.send(WorkerBody::Register { capabilities }, None).await?;
        let claim = s.send(WorkerBody::Claim {}, None).await?;
        let offer = match claim.body {
            ControllerBody::LeaseAssignment { offer } => offer,
            _ => return Err(ClientError::Protocol),
        };
        if offer.profile != s.work.profile
            || offer.financial_event != s.work.financial_event
            || offer.lease_until < now
        {
            return Err(ClientError::Protocol);
        }
        s.send(
            WorkerBody::AcceptLease {
                offer_id: offer.offer_id,
            },
            None,
        )
        .await?;
        Ok(s)
    }
    pub fn work(&self) -> &CodingWork {
        &self.work
    }
    pub fn source(&self) -> &PinnedSource {
        &self.source
    }
    pub fn heartbeat_schedule(&self) -> Result<tokio::time::Interval, ClientError> {
        self.client.heartbeat_schedule()
    }
    async fn send(
        &mut self,
        body: WorkerBody,
        artifact: Option<&[u8]>,
    ) -> Result<ControllerMessage, ClientError> {
        if self.stopped {
            return Err(ClientError::NotAuthenticated);
        }
        let message = WorkerMessage {
            protocol_version: PROTOCOL_VERSION,
            message_id: MessageId::new(format!(
                "coding-{}-{}",
                &self.work.identity.as_str()[..24],
                self.sequence
            ))
            .map_err(|_| ClientError::Protocol)?,
            binding: self.work.binding.clone(),
            sequence: self.sequence,
            body,
        };
        match self.client.message(message, artifact).await {
            Ok(r) => {
                self.sequence = self.sequence.checked_add(1).ok_or(ClientError::Protocol)?;
                Ok(r)
            }
            Err(e) => {
                self.stopped = true;
                Err(e)
            }
        }
    }
    pub async fn heartbeat(&mut self) -> Result<(), ClientError> {
        let response = self.send(WorkerBody::GetStopInstruction {}, None).await?;
        if let ControllerBody::Stop { instruction } = response.body {
            let _ = self
                .send(
                    WorkerBody::StopAcknowledged {
                        instruction_id: instruction.instruction_id,
                    },
                    None,
                )
                .await;
            self.stopped = true;
            return Err(ClientError::Rejected(
                super::wire::ErrorCode::RevokedCredential,
            ));
        }
        self.send(WorkerBody::Heartbeat {}, None).await?;
        Ok(())
    }
    /// Reports that this attempt has no result. The controller decides what follows.
    pub async fn fail(&mut self, class: FailureClass) -> Result<(), ClientError> {
        self.send(
            WorkerBody::SubmitResult {
                outcome: ExecutionOutcome::Failed { class },
            },
            None,
        )
        .await?;
        self.stopped = true;
        Ok(())
    }
    pub async fn submit(
        &mut self,
        changes: Vec<FileChange>,
        verification_execution: String,
    ) -> Result<CodingResult, ClientError> {
        self.heartbeat().await?;
        let r = self
            .work
            .result(
                &self.source,
                changes,
                format!("remote-worker-{}", self.work.binding.worker_id.as_str()),
                verification_execution,
            )
            .map_err(|_| ClientError::Protocol)?;
        let raw = serde_json::to_vec(&r).map_err(|_| ClientError::Protocol)?;
        let hash = Digest::new(crate::hex(<sha2::Sha256 as sha2::Digest>::digest(&raw)))
            .map_err(|_| ClientError::Protocol)?;
        self.send(
            WorkerBody::SubmitResult {
                outcome: ExecutionOutcome::Succeeded {
                    manifest_sha256: hash,
                },
            },
            Some(&raw),
        )
        .await?;
        self.stopped = true;
        Ok(r)
    }
}

impl CodingWorker {
    pub(super) async fn provider_step(
        &self,
        op: super::agent::AgentOperation,
    ) -> Result<super::agent::StepReceipt, super::agent::AgentError> {
        self.client
            .agent_step(op)
            .await
            .map_err(|_| super::agent::AgentError::Scope)
    }
    pub(super) async fn during_provider<T>(
        &mut self,
        future: impl std::future::Future<Output = Result<T, super::agent::AgentError>>,
        deadline: tokio::time::Instant,
    ) -> Result<T, super::agent::AgentError> {
        use super::agent::AgentError;
        let mut interval = self.heartbeat_schedule().map_err(|_| AgentError::Scope)?;
        #[cfg(test)]
        if let Some(beat) = self.beat {
            interval = tokio::time::interval(beat);
        }
        tokio::pin!(future);
        loop {
            tokio::select! {
                answer=&mut future=>return answer,
                _=tokio::time::sleep_until(deadline)=>return Err(AgentError::Timeout),
                _=interval.tick()=>self.heartbeat().await.map_err(|_|AgentError::Cancelled)?,
            }
        }
    }
}
