//! RC-04 offline-validation entitlement verifier. Compiled only with the
//! `offline-validation` feature, which the packaged production controller never
//! enables. It replaces only the external provider attestation: enrollment,
//! Owner consent, grant, credential custody, registry MACs, capacity and
//! admission all run through the production code.
use super::*;
use crate::controller_keys::worker_auth::aws_fargate::AWS_PROVIDER;

/// Every offline identity carries this prefix; nothing else is accepted.
pub const OFFLINE_PREFIX: &str = "offline-";
/// Recorded verifier identity for offline entitlements.
const VERIFIER: &str = "offline-validation-verifier";
/// Offline entitlement lifetime (seconds).
const LIFETIME: i64 = 86_400;
/// Offline infrastructure pool matched against the execution permit.
pub const POOL: &str = "offline-pool";

fn offline(s: &str) -> bool {
    s.starts_with(OFFLINE_PREFIX)
}
fn identity_is_offline(r: &ConnectionRecord, evidence: &EvidenceRef) -> bool {
    [
        r.provider.as_str(),
        r.account.as_str(),
        r.integration.as_str(),
        r.deployment.as_str(),
        evidence.as_str(),
    ]
    .into_iter()
    .all(offline)
        && r.mode == AccessMode::ApiKey
}

pub(super) struct OfflineVerifier;
impl EntitlementVerifier for OfflineVerifier {
    fn verify<'a>(&'a self, c: &'a VerificationCheck<'a>) -> VerificationFuture<'a> {
        Box::pin(async move {
            c.validate()?;
            if !identity_is_offline(c.record, c.evidence) || c.record.owner.is_none() {
                return Err(RegistryError::Denied);
            }
            let until = c.now.checked_add(LIFETIME).ok_or(RegistryError::Denied)?;
            Ok(Entitlement {
                policy: PolicyClass::ApiGenerallySupported,
                permission: AccountPermission::VerifiedApi,
                cli: None,
                quota_unit: "offline-request".into(),
                source: EvidenceSource::Offline,
                evidence: c.evidence.clone(),
                provider: c.record.provider.clone(),
                account: c.record.account.clone(),
                mode: c.record.mode,
                integration: c.record.integration.clone(),
                deployment: c.record.deployment.clone(),
                // Reserved `.invalid` name: recorded only, never fetched.
                source_url: "https://offline.invalid/policy".into(),
                revision: "offline-v1".into(),
                policy_version: 1,
                scope_digest: scope_digest(c.connection, c.record, c.grant)?,
                verified_against: c.record.version,
                collected_at: c.now,
                expires_at: until,
                credential_expires_at: until,
                verifier: VERIFIER.into(),
                decision: EligibilityReason::Eligible,
                models: c
                    .grant
                    .models
                    .iter()
                    .flat_map(|model| {
                        let workers = crate::offline::TASKS
                            .into_iter()
                            .map(|t| format!("offline-aws-{t}"));
                        let retries =
                            crate::offline::retried_tasks().map(|t| format!("offline-retry-{t}"));
                        workers.chain(retries).map(move |account| (model, account))
                    })
                    .map(|(model, account)| ModelCapability {
                        model: model.clone(),
                        revision: "offline-v1".into(),
                        efforts: vec![Effort::Medium],
                        cpu_millis: 1000,
                        memory_mib: 512,
                        timeout_seconds: 3600,
                        infrastructure_provider: AWS_PROVIDER.into(),
                        infrastructure_account: account,
                        pool: POOL.into(),
                        region: "offline-region".into(),
                        resource_class: "offline-class".into(),
                        quota_units: 1,
                    })
                    .collect(),
                concurrency: 4,
                quota_window: "offline-window".into(),
                quota_ceiling: 1000,
                refresh_serialized: true,
                refresh_operation: None,
            })
        })
    }
    fn current(
        &self,
        c: &VerificationCheck<'_>,
        e: &Entitlement,
        t: i64,
    ) -> Result<(), RegistryError> {
        c.validate()?;
        if e.source != EvidenceSource::Offline
            || e.verifier != VERIFIER
            || !identity_is_offline(c.record, c.evidence)
            || t >= e.expires_at
        {
            return Err(RegistryError::Denied);
        }
        Ok(())
    }
}

/// The simulated model account's final statement. The kernel independently needs
/// an ended attempt, a finished launch and a final, certain, empty liability.
struct OfflineReconciliation(Arc<crate::offline::billing::OfflineBilling>);
impl reconciliation::ReconciliationAuthority for OfflineReconciliation {
    fn verify<'a>(
        &'a self,
        c: &'a reconciliation::ReconciliationCheck<'a>,
        t: i64,
    ) -> reconciliation::ReconciliationFuture<'a> {
        Box::pin(async move {
            let r = c.request;
            if !self.0.is_closed(&r.lease, &r.evidence) {
                return Err(RegistryError::Denied);
            }
            Ok(reconciliation::ReconciliationGrant {
                digest: hex(&Sha256::digest(c.attribution.as_bytes())),
                provider_operation: "offline-model-operation".into(),
                terminated: true,
                billing_final: true,
                expires_at: t.saturating_add(60),
            })
        })
    }
    fn current(
        &self,
        c: &reconciliation::ReconciliationCheck<'_>,
        g: &reconciliation::ReconciliationGrant,
        t: i64,
    ) -> Result<(), RegistryError> {
        if !self.0.is_closed(&c.request.lease, &c.request.evidence)
            || g.digest != hex(&Sha256::digest(c.attribution.as_bytes()))
            || t >= g.expires_at
        {
            return Err(RegistryError::Denied);
        }
        Ok(())
    }
}
impl ProviderRegistry {
    /// Adds the simulated model account's final statements.
    pub(crate) fn with_billing(
        mut self,
        billing: Arc<crate::offline::billing::OfflineBilling>,
    ) -> Self {
        self.reconciliation = Arc::new(OfflineReconciliation(billing));
        self
    }
    /// Offline-validation registry: production storage and MACs with the offline
    /// verifier. Reconciliation stays `Unavailable` without [`Self::with_billing`].
    pub async fn open_offline(b: &ControllerBootstrap) -> Result<Self, RegistryError> {
        let mut registry = Self::open(b).await?;
        registry.verifier = Arc::new(OfflineVerifier);
        Ok(registry)
    }
    /// The planner's current credential reference: the production connection,
    /// consent, credential and entitlement checks for exactly one model. It needs
    /// no attempt, because a plan precedes every attempt.
    pub(in crate::controller_keys) async fn planner_reference(
        &self,
        c: &mut SqliteConnection,
        p: &ProjectId,
        connection: &str,
        model: &str,
        t: i64,
    ) -> Result<
        (
            super::super::secret_broker::RecordScope,
            super::super::secret_broker::SecretVersion,
        ),
        RegistryError,
    > {
        let id = ConnectionId::parse(connection.to_owned())?;
        let (r, g) = gate::entitled(c, self, p, &id, AccessMode::ApiKey, model, t).await?;
        if !identity_is_offline(
            &r,
            &g.entitlement
                .as_ref()
                .ok_or(RegistryError::Denied)?
                .evidence,
        ) {
            return Err(RegistryError::Denied);
        }
        Ok((
            store::broker_scope(p, &r, &g.credential)?,
            super::super::secret_broker::SecretVersion::new(g.credential.version as u64)
                .map_err(|_| RegistryError::Integrity)?,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn record(provider: &str, mode: AccessMode) -> ConnectionRecord {
        ConnectionRecord {
            id: ConnectionId::parse("offline-connection".into()).unwrap(),
            format: 1,
            installation: "00".repeat(16),
            owner: Some("owner".into()),
            provider: provider.into(),
            account: "offline-model-account".into(),
            mode,
            integration: "offline-integration".into(),
            deployment: "offline-deployment".into(),
            version: 1,
            revoked: false,
            models: vec!["offline/model".into()],
            entitlement: None,
        }
    }
    #[test]
    fn offline_verifier_identity_requires_every_offline_prefix_and_api_mode() {
        let evidence = EvidenceRef::new("offline-evidence-1").unwrap();
        assert!(identity_is_offline(
            &record("offline-model-provider", AccessMode::ApiKey),
            &evidence
        ));
        // A real provider name, CLI mode or non-offline evidence is never attested.
        assert!(!identity_is_offline(
            &record("openai", AccessMode::ApiKey),
            &evidence
        ));
        assert!(!identity_is_offline(
            &record("offline-model-provider", AccessMode::CliSession),
            &evidence
        ));
        assert!(!identity_is_offline(
            &record("offline-model-provider", AccessMode::ApiKey),
            &EvidenceRef::new("provider-evidence").unwrap()
        ));
        let mut real_account = record("offline-model-provider", AccessMode::ApiKey);
        real_account.account = "acct-123".into();
        assert!(!identity_is_offline(&real_account, &evidence));
    }
}
