//! Bounded coding artifacts. Production runner attestation is deliberately unavailable.
//! Private synthetic execution roots cannot be installed by library callers.
//! ```compile_fail
//! use rolvya_persistence_sqlite::orchestration::{SyntheticCoordinator,coding::VerificationReport};
//! fn forge(co:&SyntheticCoordinator,report:VerificationReport){ co.fixture_coding_run(report); }
//! ```
//! ```compile_fail
//! use rolvya_persistence_sqlite::orchestration::coding::AcceptedCoding;
//! ```
pub mod execution;
mod model;
pub mod price;
pub(crate) mod provider_execution;
mod store;
pub mod work;
use super::*;
use crate::controller_keys::{
    ControllerKey,
    github_app::{PinnedSource, SourceFile},
};
pub use model::*;
pub(crate) use store::{AcceptedCoding, stage_untrusted};
use subtle::ConstantTimeEq;
pub(crate) struct Authority {
    key: std::sync::Arc<ControllerKey>,
    /// Set only from a runtime authority's explicit [`runtime::CodingExecution`].
    admission: bool,
    /// Prices of a simulated call. Otherwise they come from the Owner's permit.
    #[cfg(test)]
    model_price: Option<price::ModelPrice>,
    #[cfg(test)]
    agent_maximum: Option<i64>,
    #[cfg(test)]
    runs: std::sync::Mutex<BTreeMap<String, VerificationReport>>,
    #[cfg(test)]
    hook: Box<dyn Fn(&str) + Send + Sync>,
}
impl Authority {
    fn verify_runner(&self, report: &VerificationReport) -> Result<(), OrchestrationError> {
        #[cfg(test)]
        if self
            .runs
            .lock()
            .map_err(|_| OrchestrationError::RecoveryRequired)?
            .get(&report.execution)
            == Some(report)
        {
            return Ok(());
        }
        let _ = report;
        Err(OrchestrationError::VerificationUnavailable)
    }
    fn seal(&self, domain: &[u8], body: &impl Serialize) -> Result<Vec<u8>, OrchestrationError> {
        Ok(self
            .key
            .coding_record_seal(domain, &encode(body, 2 * 1024 * 1024)?)
            .to_vec())
    }
    fn verify(
        &self,
        domain: &[u8],
        body: &impl Serialize,
        seal: &[u8],
    ) -> Result<(), OrchestrationError> {
        let expected = self.seal(domain, body)?;
        if seal.len() != 32 || !bool::from(expected.ct_eq(seal)) {
            return Err(OrchestrationError::InvalidArtifact);
        }
        Ok(())
    }
    fn installation(&self) -> String {
        self.key.coding_installation()
    }
    fn checkpoint(&self, _p: &str) {
        #[cfg(test)]
        (self.hook)(_p);
    }
}
impl SyntheticCoordinator {
    /// Attaching the key verifies evidence; it admits nothing.
    pub(crate) fn attach_coding_key(&mut self, key: impl Into<std::sync::Arc<ControllerKey>>) {
        self.coding = Some(Authority {
            key: key.into(),
            admission: false,
            #[cfg(test)]
            model_price: None,
            #[cfg(test)]
            agent_maximum: None,
            #[cfg(test)]
            runs: Default::default(),
            #[cfg(test)]
            hook: Box::new(|_| {}),
        });
    }
    /// The runtime authority's explicit grant for this pass.
    pub(crate) fn grant_coding(&mut self, grant: &runtime::CodingExecution) {
        self.attach_coding_key(grant.key.clone());
        if let Some(authority) = &mut self.coding {
            authority.admission = true;
        }
    }
    /// A typed coding leaf that this pass may admit. Without the grant every
    /// coding leaf stays blocked, exactly as before.
    pub(super) fn admits_coding(&self, task: &PlannedTask) -> bool {
        self.coding.as_ref().is_some_and(|a| a.admission)
            && task.kind == TaskKind::ExecutableLeaf
            && task.acceptance_criteria == [CODING_CRITERION]
            && matches!(
                task.execution.as_ref().map(|e| &e.write_scope),
                Some(WriteScope::Remote { .. })
            )
    }
    fn coding_authority(&self) -> Result<&Authority, OrchestrationError> {
        self.coding
            .as_ref()
            .ok_or(OrchestrationError::VerificationUnavailable)
    }
}
#[cfg(test)]
impl SyntheticCoordinator {
    pub(crate) fn fixture_coding_run(&self, report: VerificationReport) {
        assert!(report.verifier.starts_with("private-synthetic-"));
        assert!(report.environment.starts_with("private-synthetic-"));
        self.coding
            .as_ref()
            .unwrap()
            .runs
            .lock()
            .unwrap()
            .insert(report.execution.clone(), report);
    }
    pub(crate) fn fixture_coding_hook(&mut self, hook: Box<dyn Fn(&str) + Send + Sync>) {
        self.coding.as_mut().unwrap().hook = hook;
    }
}

impl SyntheticCoordinator {
    pub(crate) fn coding_installation(
        &self,
    ) -> Result<String, crate::controller_keys::worker_auth::WorkerAuthError> {
        self.coding_authority()
            .map(|a| a.installation())
            .map_err(|_| crate::controller_keys::worker_auth::WorkerAuthError::KeyUnavailable)
    }
    pub(crate) fn coding_checkpoint(
        &self,
        p: &str,
    ) -> Result<(), crate::controller_keys::worker_auth::https::wire::ErrorCode> {
        self.coding_authority()
            .map_err(|_| crate::controller_keys::worker_auth::https::wire::ErrorCode::Unavailable)?
            .checkpoint(p);
        Ok(())
    }
}
