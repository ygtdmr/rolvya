//! ADR 0059: the one model account that the host configuration names, and the free
//! check that its key works. Configuration and check grant no use.
use super::*;
use crate::controller_keys::secret_broker::{SecretBroker, model_intake};
use crate::controller_keys::worker_auth::https::{agent::Adapter, tls};
use std::time::Duration;

/// Where the key is used: only inside this controller.
const DEPLOYMENT: &str = "controller-proxy";
const VERIFIER: &str = "anthropic-models-v1";
const POLICY: &str = "anthropic-api-2027-01-02";
const POLICY_VERSION: i64 = 1;
const SOURCE: &str = "https://platform.claude.com/docs/en/api/models/retrieve";
/// A check proves the key at one moment; every later call proves it again.
const CHECK_SECONDS: i64 = 30 * 86400;
/// This version places no worker for a real model account, so the scheduler matches none.
const UNASSIGNED: &str = "unassigned";
const MAX_ANSWER: usize = 65536;

/// Absent from the configuration means that no model account exists at all.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelAccess {
    pub provider: String,
    /// The Owner's name for the account or workspace. The provider does not confirm it.
    pub account: String,
    pub models: Vec<String>,
}
impl ModelAccess {
    pub(in crate::controller_keys) fn validate(&self) -> Result<(), RegistryError> {
        let unique: std::collections::BTreeSet<_> = self.models.iter().collect();
        if self.provider != "anthropic"
            || !(1..=40).contains(&self.account.len())
            || !self
                .account
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            || !(1..=permit::MAX_MODELS).contains(&self.models.len())
            || unique.len() != self.models.len()
            || self.models.iter().any(|m| !permit::listed(m))
        {
            return Err(RegistryError::InvalidInput);
        }
        Ok(())
    }
    fn names(&self, r: &ConnectionRecord) -> bool {
        r.provider == self.provider
            && r.account == self.account
            && r.mode == AccessMode::ApiKey
            && r.integration == Adapter::AnthropicApi.identity()
            && r.deployment == DEPLOYMENT
    }
    fn credential(&self, version: i64) -> CredentialReference {
        let (record, purpose) = model_intake::RECORD;
        CredentialReference {
            connection: model_intake::connection(&self.provider, &self.account),
            account: self.account.clone(),
            provider: self.provider.clone(),
            record: record.into(),
            purpose: purpose.into(),
            version,
        }
    }
}
/// What is missing before a permit can be given.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(in crate::controller_keys) enum Step {
    /// The host stored no key for this project.
    Key,
    /// The Owner must approve this account, key version and these models.
    Connect,
    /// The key was not checked since the last change.
    Check,
    Permit,
    /// The Owner withdrew this account for good.
    Revoked,
}
pub(in crate::controller_keys) struct Setup {
    pub step: Step,
    pub key_version: Option<i64>,
    /// Connection, its version and the end of the last check.
    pub connection: Option<(ConnectionId, i64, Option<i64>)>,
    /// The exact change that `Connect` needs.
    pub change: Option<ConnectionChange>,
}
pub(in crate::controller_keys) async fn setup(
    c: &mut SqliteConnection,
    key: &ControllerKey,
    p: &ProjectId,
    access: &ModelAccess,
    t: i64,
) -> Result<Setup, RegistryError> {
    let key_version = model_intake::stored(c, key, p, &access.provider, &access.account)
        .await
        .map_err(|_| RegistryError::Integrity)?;
    let id: Option<String> = sqlx::query_scalar(
        "SELECT connection_id FROM provider_connections WHERE provider=? AND account=? AND mode='api_key'",
    )
    .bind(&access.provider)
    .bind(&access.account)
    .fetch_optional(&mut *c)
    .await?;
    let Some(version) = key_version else {
        return Ok(Setup {
            step: Step::Key,
            key_version,
            connection: None,
            change: None,
        });
    };
    let credential = access.credential(version);
    let Some(id) = id else {
        return Ok(Setup {
            step: Step::Connect,
            key_version,
            connection: None,
            change: Some(ConnectionChange::Enroll {
                draft: ConnectionDraft {
                    id: ConnectionId::generate()?,
                    provider: access.provider.clone(),
                    account: access.account.clone(),
                    mode: AccessMode::ApiKey,
                    integration: Adapter::AnthropicApi.identity().into(),
                    deployment: DEPLOYMENT.into(),
                    credential,
                    models: access.models.clone(),
                },
            }),
        });
    };
    let id = ConnectionId::parse(id)?;
    let r = store::connection(c, key, &id).await?;
    if !access.names(&r) {
        return Err(RegistryError::Conflict);
    }
    let g = match store::grant(c, key, &id, p).await {
        Ok(g) => Some(g),
        Err(RegistryError::Eligibility(EligibilityReason::AwaitingUserConsent)) => None,
        Err(e) => return Err(e),
    };
    let change = if r.models != access.models {
        Some(ConnectionChange::Permissions {
            connection: id.clone(),
            expected_version: r.version,
            models: access.models.clone(),
        })
    } else if g
        .as_ref()
        .is_none_or(|g| g.revoked || g.credential != credential || g.models != r.models)
    {
        Some(ConnectionChange::Grant {
            expected_grant_version: g.as_ref().map_or(0, |g| g.version),
            connection: id.clone(),
            expected_version: r.version,
            credential,
        })
    } else {
        None
    };
    let checked = g
        .as_ref()
        .filter(|g| g.verified_connection_version == Some(r.version))
        .and_then(|g| g.entitlement.as_ref())
        .map(Entitlement::deadline);
    let step = if r.revoked {
        Step::Revoked
    } else if change.is_some() {
        Step::Connect
    } else if checked.is_none_or(|until| t >= until) {
        Step::Check
    } else {
        Step::Permit
    };
    Ok(Setup {
        step,
        key_version,
        connection: Some((id, r.version, checked)),
        change: change.filter(|_| !r.revoked),
    })
}

/// Asks the provider for each configured model with the stored key. Such a request
/// uses no tokens and costs nothing. It proves the key and the models, not the name
/// of the account, its balance or its spending limit.
struct ModelCheck {
    store: PlanStore,
    broker: SecretBroker,
    access: ModelAccess,
    client: reqwest::Client,
}
impl ModelCheck {
    fn client() -> Result<reqwest::ClientBuilder, RegistryError> {
        let tls = tls::client().map_err(|_| RegistryError::Unavailable)?;
        Ok(Self::builder((*tls).clone()))
    }
    fn builder(tls: rustls::ClientConfig) -> reqwest::ClientBuilder {
        reqwest::Client::builder()
            .tls_backend_preconfigured(tls)
            .https_only(true)
            .retry(reqwest::retry::never())
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(8))
            .connect_timeout(Duration::from_secs(4))
    }
    async fn model(
        client: reqwest::Client,
        key: reqwest::header::HeaderValue,
        model: String,
    ) -> Result<(), RegistryError> {
        // The name comes from the built-in price list, never from a request.
        let mut answer = client
            .get(format!("https://api.anthropic.com/v1/models/{model}"))
            .header("x-api-key", key)
            .header("anthropic-version", "2023-06-01")
            .send()
            .await
            .map_err(|_| RegistryError::Unavailable)?;
        match answer.status().as_u16() {
            200 => {}
            401 | 403 => {
                return Err(RegistryError::Eligibility(
                    EligibilityReason::ExpiredCredentials,
                ));
            }
            404 => {
                return Err(RegistryError::Eligibility(
                    EligibilityReason::UnsupportedModelEffort,
                ));
            }
            _ => return Err(RegistryError::Unavailable),
        }
        let mut body = Vec::new();
        while let Some(part) = answer
            .chunk()
            .await
            .map_err(|_| RegistryError::Unavailable)?
        {
            if body.len() + part.len() > MAX_ANSWER {
                return Err(RegistryError::Unavailable);
            }
            body.extend_from_slice(&part);
        }
        let body: serde_json::Value =
            serde_json::from_slice(&body).map_err(|_| RegistryError::Unavailable)?;
        if body["type"] != "model" || body["id"] != model.as_str() {
            return Err(RegistryError::Eligibility(
                EligibilityReason::UnsupportedModelEffort,
            ));
        }
        Ok(())
    }
}
/// The request of the check alone, for the trial.
#[cfg(test)]
pub(in crate::controller_keys) async fn fixture_model_check(
    key: &[u8],
    model: &str,
    local: Option<&crate::controller_keys::worker_auth::https::agent::fixture::ProviderEndpoint>,
) -> Result<(), RegistryError> {
    let client = match local {
        None => ModelCheck::client()?,
        Some(e) => ModelCheck::builder(e.tls()).resolve("api.anthropic.com", e.address),
    };
    let client = client.build().map_err(|_| RegistryError::Unavailable)?;
    let mut key =
        reqwest::header::HeaderValue::from_bytes(key).map_err(|_| RegistryError::InvalidInput)?;
    key.set_sensitive(true);
    ModelCheck::model(client, key, model.into()).await
}
impl EntitlementVerifier for ModelCheck {
    fn verify<'a>(&'a self, c: &'a VerificationCheck<'a>) -> VerificationFuture<'a> {
        Box::pin(async move {
            c.validate()?;
            if !self.access.names(c.record)
                || c.record.owner.is_none()
                || c.grant.models != self.access.models
                || c.grant.credential != self.access.credential(c.grant.credential.version)
            {
                return Err(RegistryError::Denied);
            }
            let scope = store::broker_scope(&c.grant.project, c.record, &c.grant.credential)?;
            let mut tx = self.store.pool.begin_immediate().await?;
            if !crate::controller_keys::operations::external_authority_available(
                &mut tx,
                &c.grant.project,
            )
            .await?
            {
                return Err(RegistryError::Denied);
            }
            let key = self
                .broker
                .consume_model_check(
                    &mut tx,
                    &scope,
                    c.grant.credential.version as u64,
                    c.evidence.as_str(),
                )
                .await
                .map_err(|_| RegistryError::Denied)?;
            // The use is recorded before the request leaves.
            tx.commit().await?;
            // Together, because the panel waits for the answer.
            let mut checks = tokio::task::JoinSet::new();
            for model in &c.grant.models {
                checks.spawn(Self::model(self.client.clone(), key.clone(), model.clone()));
            }
            while let Some(done) = checks.join_next().await {
                done.map_err(|_| RegistryError::Unavailable)??;
            }
            let until = c
                .now
                .checked_add(CHECK_SECONDS)
                .ok_or(RegistryError::Denied)?;
            Ok(Entitlement {
                policy: PolicyClass::ApiGenerallySupported,
                permission: AccountPermission::VerifiedApi,
                cli: None,
                quota_unit: "request".into(),
                source: EvidenceSource::Provider,
                evidence: c.evidence.clone(),
                provider: c.record.provider.clone(),
                account: c.record.account.clone(),
                mode: c.record.mode,
                integration: c.record.integration.clone(),
                deployment: c.record.deployment.clone(),
                source_url: SOURCE.into(),
                revision: POLICY.into(),
                policy_version: POLICY_VERSION,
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
                    .map(|model| ModelCapability {
                        model: model.clone(),
                        revision: POLICY.into(),
                        efforts: vec![Effort::Low, Effort::Medium, Effort::High, Effort::ExtraHigh],
                        cpu_millis: 1,
                        memory_mib: 1,
                        timeout_seconds: 1,
                        infrastructure_provider: UNASSIGNED.into(),
                        infrastructure_account: UNASSIGNED.into(),
                        pool: UNASSIGNED.into(),
                        region: UNASSIGNED.into(),
                        resource_class: UNASSIGNED.into(),
                        quota_units: 1,
                    })
                    .collect(),
                // As many as the controller forwards at once.
                concurrency: 32,
                quota_window: "not-measured".into(),
                quota_ceiling: 1_000_000,
                refresh_serialized: false,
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
        if e.source != EvidenceSource::Provider
            || e.verifier != VERIFIER
            || e.revision != POLICY
            || !self.access.names(c.record)
            || t < e.collected_at
            || t >= e.expires_at
        {
            return Err(RegistryError::Denied);
        }
        Ok(())
    }
}
impl ProviderRegistry {
    /// Production storage with the free check of the configured account. Final usage
    /// statements stay unavailable.
    pub(in crate::controller_keys) async fn open_live(
        b: &ControllerBootstrap,
        access: &ModelAccess,
    ) -> Result<Self, RegistryError> {
        access.validate()?;
        let check = ModelCheck {
            store: b.store.clone(),
            broker: SecretBroker::open(b)
                .await
                .map_err(|_| RegistryError::KeyUnavailable)?,
            access: access.clone(),
            client: ModelCheck::client()?
                .build()
                .map_err(|_| RegistryError::Unavailable)?,
        };
        let mut registry = Self::open(b).await?;
        registry.verifier = Arc::new(check);
        Ok(registry)
    }
    /// The same check against a local server with the provider's host name.
    #[cfg(test)]
    pub(in crate::controller_keys) async fn fixture_live(
        b: &ControllerBootstrap,
        access: &ModelAccess,
        endpoint: &crate::controller_keys::worker_auth::https::agent::fixture::ProviderEndpoint,
    ) -> Self {
        let mut registry = Self::open(b).await.unwrap();
        registry.verifier = Arc::new(ModelCheck {
            store: b.store.clone(),
            broker: SecretBroker::open(b).await.unwrap(),
            access: access.clone(),
            client: ModelCheck::builder(endpoint.tls())
                .resolve("api.anthropic.com", endpoint.address)
                .build()
                .unwrap(),
        });
        registry
    }
}
