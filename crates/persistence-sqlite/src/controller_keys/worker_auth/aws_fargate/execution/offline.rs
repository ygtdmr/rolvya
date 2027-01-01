//! RC-04 offline-validation seam of the real execution journal. Only the
//! activation decision, the mutating ECS transport and the independent
//! qualification issuer are replaced; every record, MAC, budget, entitlement,
//! consent, controller-check and lease decision is the production one.
use super::{
    super::offline::{OfflineAws, OfflineDistribution, Purpose},
    *,
};
use crate::{
    controller_keys::qualification::{QualificationScope, SimulationAuthority},
    orchestration::SyntheticCoordinator,
};

/// The exact simulated account, workload and secret of this request's purpose.
pub(in crate::controller_keys) fn simulated(r: &LaunchRequest) -> Result<(), E> {
    let task = &r.binding.task;
    let purpose = Purpose::of(&r.account_ref, &task.task_id)?;
    if (purpose == Purpose::Verifier) != r.verifier.is_some()
        || r.workload != super::super::offline::purpose_workload(task, purpose)?
        || r.bootstrap.secret != super::super::offline::purpose_secret(task, purpose)?
    {
        return Err(E::ScopeMismatch);
    }
    Ok(())
}

pub(super) struct OfflineSeam {
    world: Arc<OfflineAws>,
    qualification: SimulationAuthority,
}
impl OfflineSeam {
    /// Replaces `LiveLaunchDisabled` for the exact simulated workload only.
    pub(super) fn current(&self, r: &LaunchRequest) -> Result<(), E> {
        let task = &r.binding.task;
        self.world.known(
            task,
            Purpose::of(&r.account_ref, &task.task_id)?,
            &r.workload,
        )?;
        simulated(r)
    }
    pub(super) fn transport(&self) -> aws_smithy_runtime_api::client::http::SharedHttpClient {
        self.world.http()
    }
    /// Signs simulated evidence for the exact scope, then applies the production
    /// operation check (missing domains, restore hold, financial state).
    pub(super) async fn qualify(
        &self,
        c: &mut SqliteConnection,
        scope: &QualificationScope,
        now: i64,
    ) -> Result<(), E> {
        self.qualification
            .qualify_and_require_in(c, scope, now)
            .await
            .map_err(|_| E::QualificationRequired)
    }
}
impl FargateExecution {
    pub(in crate::controller_keys::worker_auth) async fn open_offline(
        b: &ControllerBootstrap,
        identity: Arc<FargateIdentity>,
        world: Arc<OfflineAws>,
    ) -> Result<Self, E> {
        let qualification = SimulationAuthority::open(b, identity.guard.clock.clone())
            .await
            .map_err(|_| E::KeyUnavailable)?;
        let mut execution = Self::from_identity(identity.clone()).await?;
        execution.distribution = Arc::new(OfflineDistribution::new(identity, world.clone()));
        execution.offline = Some(Arc::new(OfflineSeam {
            world,
            qualification,
        }));
        Ok(execution)
    }
    /// The independent verifier's execution over the same journal, boot record
    /// and simulator, scoped to one project's active plan.
    pub(in crate::controller_keys::worker_auth) fn offline_verifier(
        &self,
        co: SyntheticCoordinator,
        configuration: verifier::VerifierConfiguration,
        controller: crate::controller_keys::worker_auth::https::tls::CertificatePin,
    ) -> Result<Self, E> {
        let mut execution = Self {
            identity: self.identity.clone(),
            distribution: self.distribution.clone(),
            boot: self.boot.clone(),
            purpose: "coding",
            coordinator: None,
            verifier_configuration: None,
            controller: None,
            offline: self.offline.clone(),
            #[cfg(test)]
            fixture: None,
            #[cfg(test)]
            trial: None,
            #[cfg(test)]
            qualification: None,
            #[cfg(test)]
            hook: Box::new(|_| Ok(())),
        };
        execution.configure_verifier(co, configuration, controller)?;
        Ok(execution)
    }
    /// The durable MAC-checked request of this execution's purpose.
    pub(in crate::controller_keys::worker_auth) async fn offline_request(
        &self,
        l: &LeaseRef,
    ) -> Result<LaunchRequest, E> {
        let mut tx = self.identity.guard.store.pool.begin().await?;
        let r = self.load(&mut tx, l).await?;
        tx.commit().await?;
        Ok(r)
    }
}
