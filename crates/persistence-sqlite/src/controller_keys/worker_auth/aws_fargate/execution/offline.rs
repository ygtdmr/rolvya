//! RC-04 offline-validation seam of the real execution journal. Only the
//! activation decision, the mutating ECS transport and the independent
//! qualification issuer are replaced; every record, MAC, budget, entitlement,
//! consent, controller-check and lease decision is the production one.
use super::{
    super::offline::{OfflineAws, OfflineDistribution},
    *,
};
use crate::controller_keys::qualification::{QualificationScope, SimulationAuthority};

pub(super) struct OfflineSeam {
    world: Arc<OfflineAws>,
    qualification: SimulationAuthority,
}
impl OfflineSeam {
    /// Replaces `LiveLaunchDisabled` for the exact simulated workload only.
    pub(super) fn current(&self, r: &LaunchRequest) -> Result<(), E> {
        self.world.known(&r.binding.task, &r.workload)?;
        let expected = super::super::offline::bootstrap_secret(&r.binding.task)?;
        if r.verifier.is_some() || r.bootstrap.secret != expected {
            return Err(E::ScopeMismatch);
        }
        Ok(())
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
        execution.offline = Some(OfflineSeam {
            world,
            qualification,
        });
        Ok(execution)
    }
    /// The durable MAC-checked request, for the bootstrap that follows a receipt.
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
