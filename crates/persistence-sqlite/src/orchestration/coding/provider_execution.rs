//! Per-call evidence under existing attempt authority. Missing completion is an
//! unknown external effect, never permission to repeat a paid request.
use super::price::{CallSize, MAX_OUTPUT_TOKENS};
use super::store::{decode, same};
use super::*;
use crate::controller_keys::provider_accounts::permit;
use crate::controller_keys::worker_auth::https::agent::{
    Adapter, AgentOperation, ExecutionEvidence, MODEL_CALL_SECONDS, StepReceipt,
};
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Call {
    work: Digest,
    step: u16,
    adapter: Adapter,
    request: Digest,
    maximum: i64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    proxy: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    expires_at: Option<i64>,
}
/// Limits that the controller sets for a call that it makes itself.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ProxyBounds {
    pub expires_at: i64,
    pub request_bytes: u64,
}
impl SyntheticCoordinator {
    pub(crate) async fn coding_proxy_in(
        &self,
        c: &mut SqliteConnection,
        l: &LeaseRef,
        op: &AgentOperation,
        bounds: ProxyBounds,
        now: i64,
    ) -> Result<StepReceipt, OrchestrationError> {
        self.coding_agent_origin_in(c, l, op, now, Some(bounds))
            .await
    }
    pub(crate) async fn coding_agent_in(
        &self,
        c: &mut SqliteConnection,
        l: &LeaseRef,
        op: &AgentOperation,
        now: i64,
    ) -> Result<StepReceipt, OrchestrationError> {
        self.coding_agent_origin_in(c, l, op, now, None).await
    }
    pub(crate) async fn coding_agent_work_in(
        &self,
        c: &mut SqliteConnection,
        l: &LeaseRef,
        now: i64,
    ) -> Result<super::work::CodingWork, OrchestrationError> {
        let w = self.coding_work_in(c, l, now).await?;
        let current = crate::controller_keys::provider_accounts::coding_model_binding(
            c,
            &self.coding_authority()?.key,
            &l.task.plan.project_id,
            &w.connection,
        )
        .await
        .map_err(|_| OrchestrationError::ScopeMismatch)?;
        same(
            w.model_account
                .as_ref()
                .ok_or(OrchestrationError::VerificationUnavailable)?,
            &current,
        )?;
        Ok(w)
    }
    async fn coding_agent_origin_in(
        &self,
        c: &mut SqliteConnection,
        l: &LeaseRef,
        op: &AgentOperation,
        now: i64,
        bounds: Option<ProxyBounds>,
    ) -> Result<StepReceipt, OrchestrationError> {
        let w = self.coding_agent_work_in(c, l, now).await?;
        // Only the controller's own call can be paid for: it alone knows the request
        // and holds the key. A worker's report of a call is never an authority.
        if bounds.is_none() && !self.simulated_price()? {
            return Err(OrchestrationError::VerificationUnavailable);
        }
        let proxy_expiry = bounds.map(|b| b.expires_at);
        let (work, step) = match op {
            AgentOperation::Start { work, step, .. }
            | AgentOperation::Finish { work, step, .. } => (work, *step),
        };
        if work != &w.identity || !(1..=8).contains(&step) {
            return Err(OrchestrationError::ScopeMismatch);
        }
        let rows=sqlx::query("SELECT body,seal FROM coding_agent_calls WHERE project_id=? AND attempt_id=? ORDER BY step").bind(l.task.plan.project_id.as_str()).bind(l.attempt_id.as_str()).fetch_all(&mut *c).await?;
        let mut calls = Vec::new();
        let mut used = 0i64;
        for row in rows {
            let call: Call = decode(&row.get::<Vec<u8>, _>(0), 4096)?;
            self.coding_authority()?
                .verify(b"provider-call", &call, &row.get::<Vec<u8>, _>(1))?;
            if call.work != w.identity
                || usize::from(call.step) != calls.len() + 1
                || call.maximum < 0
                || call.proxy != call.expires_at.is_some()
            {
                return Err(OrchestrationError::InvalidArtifact);
            }
            used = used
                .checked_add(call.maximum)
                .ok_or(OrchestrationError::LimitExceeded)?;
            calls.push(call);
        }
        let mut execute = false;
        let call = match op {
            AgentOperation::Start {
                adapter,
                request_sha256,
                ..
            } => {
                crate::worker_control::coding_provider_ready(c, l, now).await?;
                if !adapter.matches_binding(
                    w.model_account
                        .as_ref()
                        .ok_or(OrchestrationError::ScopeMismatch)?,
                ) {
                    return Err(OrchestrationError::ScopeMismatch);
                }
                if (adapter == &Adapter::OpenAiApi || adapter == &Adapter::AnthropicApi)
                    && w.profile.access_mode != rolvya_domain::plan::AccessMode::ApiKey
                {
                    return Err(OrchestrationError::ScopeMismatch);
                }
                if let Some(expiry) = proxy_expiry
                    && (expiry <= now
                        || expiry > now.saturating_add(MODEL_CALL_SECONDS)
                        || expiry > w.expires_at)
                {
                    return Err(OrchestrationError::LimitExceeded);
                }
                let mut call = Call {
                    work: w.identity.clone(),
                    step,
                    adapter: *adapter,
                    request: request_sha256.clone(),
                    maximum: 0,
                    proxy: proxy_expiry.is_some(),
                    expires_at: proxy_expiry,
                };
                if let Some(old) = calls.get(usize::from(step) - 1) {
                    // Replay never extends the original call deadline and never
                    // changes what was reserved for it.
                    call.maximum = old.maximum;
                    if old.proxy {
                        call.expires_at = old.expires_at;
                    }
                    same(old, &call)?;
                } else {
                    if usize::from(step) != calls.len() + 1
                        || calls
                            .first()
                            .is_some_and(|p| p.adapter != *adapter || p.proxy != call.proxy)
                    {
                        return Err(OrchestrationError::Conflict);
                    }
                    if let Some(previous) = calls.last() {
                        let evidence = self
                            .agent_observation(c, l, previous)
                            .await?
                            .ok_or(OrchestrationError::RecoveryRequired)?;
                        if !evidence.completed {
                            return Err(OrchestrationError::RecoveryRequired);
                        }
                    }
                    let admitted = admission::live(c, l, now).await?;
                    let mut earlier_output = 0;
                    for previous in &calls {
                        let evidence = self.agent_observation(c, l, previous).await?;
                        earlier_output += evidence
                            .and_then(|e| e.usage.output_tokens)
                            .unwrap_or(MAX_OUTPUT_TOKENS.into());
                    }
                    let size = bounds.map(|b| CallSize {
                        request_bytes: b.request_bytes,
                        earlier_output,
                    });
                    let currency = admitted.permit.maximum.ai_api.currency();
                    let permit = if self.simulated_price()? {
                        None
                    } else {
                        Some(
                            permit::for_work(c, &self.coding_authority()?.key, &w, now)
                                .await
                                .map_err(|_| OrchestrationError::VerificationUnavailable)?,
                        )
                    };
                    call.maximum = match &permit {
                        Some(permit) => permit.maximum(
                            &w,
                            size.ok_or(OrchestrationError::VerificationUnavailable)?,
                            currency,
                            now,
                        )?,
                        None => self.simulated_maximum(&w, size, currency, now)?,
                    };
                    if !(0..=1_000_000).contains(&call.maximum) {
                        return Err(OrchestrationError::LimitExceeded);
                    }
                    let total = used
                        .checked_add(call.maximum)
                        .ok_or(OrchestrationError::LimitExceeded)?;
                    if total > admitted.permit.maximum.ai_api.minor_units() {
                        return Err(OrchestrationError::LimitExceeded);
                    }
                    // Existing scope check already verifies all four live holds.
                    one(
                        sqlx::query("INSERT INTO coding_agent_calls VALUES(?,?,?,?,?,?)")
                            .bind(l.task.plan.project_id.as_str())
                            .bind(l.attempt_id.as_str())
                            .bind(i64::from(step))
                            .bind(encode(&call, 4096)?)
                            .bind(self.coding_authority()?.seal(b"provider-call", &call)?)
                            .bind(now)
                            .execute(&mut *c)
                            .await?
                            .rows_affected(),
                    )?;
                    // In the same transaction: a call without its share of the permit
                    // is not recorded and therefore never sent.
                    if let Some(permit) = permit {
                        let until = call.expires_at.ok_or(OrchestrationError::ScopeMismatch)?;
                        permit
                            .take(c, &w, step, call.maximum, until, now)
                            .await
                            .map_err(|_| OrchestrationError::LimitExceeded)?;
                    }
                    execute = true;
                }
                call
            }
            AgentOperation::Finish { evidence, .. } => {
                let call = calls
                    .get(usize::from(step) - 1)
                    .ok_or(OrchestrationError::MissingArtifact)?;
                if call.proxy != proxy_expiry.is_some()
                    || (evidence.completed && evidence.response_sha256.is_none())
                    || call.adapter != evidence.adapter
                    || evidence
                        .usage
                        .counts()
                        .iter()
                        .flatten()
                        .any(|v| *v > 1_000_000_000)
                {
                    return Err(OrchestrationError::InvalidArtifact);
                }
                if let Some(old) = self.agent_observation(c, l, call).await? {
                    same(&old, evidence)?;
                } else {
                    if call.proxy
                        && evidence.completed
                        && call.expires_at.is_none_or(|expiry| now >= expiry)
                    {
                        return Err(OrchestrationError::RecoveryRequired);
                    }
                    one(
                        sqlx::query("INSERT INTO coding_agent_observations VALUES(?,?,?,?,?,?)")
                            .bind(l.task.plan.project_id.as_str())
                            .bind(l.attempt_id.as_str())
                            .bind(i64::from(step))
                            .bind(encode(evidence, 4096)?)
                            .bind(
                                self.coding_authority()?
                                    .seal(b"provider-observation", &(call, evidence))?,
                            )
                            .bind(now)
                            .execute(&mut *c)
                            .await?
                            .rows_affected(),
                    )?;
                }
                call.clone()
            }
        };
        Ok(StepReceipt {
            operation: commitment(&call)?,
            max_output_tokens: MAX_OUTPUT_TOKENS,
            authorized_minor: call.maximum,
            execute,
        })
    }
    /// Whether a test calculates calls without a permit. Never in a built controller.
    fn simulated_price(&self) -> Result<bool, OrchestrationError> {
        let authority = self.coding_authority()?;
        #[cfg(test)]
        return Ok(authority.model_price.is_some() || authority.agent_maximum.is_some());
        #[cfg(not(test))]
        {
            let _ = authority;
            Ok(false)
        }
    }
    fn simulated_maximum(
        &self,
        w: &super::work::CodingWork,
        size: Option<CallSize>,
        currency: rolvya_domain::money::Currency,
        now: i64,
    ) -> Result<i64, OrchestrationError> {
        #[cfg(test)]
        {
            let authority = self.coding_authority()?;
            if let Some(price) = &authority.model_price {
                let account = w
                    .model_account
                    .as_ref()
                    .ok_or(OrchestrationError::ScopeMismatch)?;
                return price.maximum(
                    &account.provider,
                    w.profile.model.as_str(),
                    size.ok_or(OrchestrationError::VerificationUnavailable)?,
                    currency,
                    now,
                );
            }
            if let Some(maximum) = authority.agent_maximum {
                return Ok(maximum);
            }
        }
        let _ = (w, size, currency, now);
        Err(OrchestrationError::VerificationUnavailable)
    }
    async fn proxy_call(
        &self,
        c: &mut SqliteConnection,
        l: &LeaseRef,
        work: &Digest,
        step: u16,
    ) -> Result<Call, OrchestrationError> {
        let row=sqlx::query("SELECT body,seal FROM coding_agent_calls WHERE project_id=? AND attempt_id=? AND step=?").bind(l.task.plan.project_id.as_str()).bind(l.attempt_id.as_str()).bind(i64::from(step)).fetch_optional(c).await?.ok_or(OrchestrationError::MissingArtifact)?;
        let call: Call = decode(&row.get::<Vec<u8>, _>(0), 4096)?;
        self.coding_authority()?
            .verify(b"provider-call", &call, &row.get::<Vec<u8>, _>(1))?;
        if !call.proxy || call.work != *work || call.step != step || call.expires_at.is_none() {
            return Err(OrchestrationError::ScopeMismatch);
        }
        Ok(call)
    }
    pub(crate) async fn coding_proxy_previous_in(
        &self,
        c: &mut SqliteConnection,
        l: &LeaseRef,
        work: &Digest,
        step: u16,
        expected: &Digest,
    ) -> Result<ExecutionEvidence, OrchestrationError> {
        let call = self.proxy_call(c, l, work, step).await?;
        let e = self
            .agent_observation(c, l, &call)
            .await?
            .ok_or(OrchestrationError::RecoveryRequired)?;
        if !e.completed || e.adapter != call.adapter || e.response_sha256.as_ref() != Some(expected)
        {
            return Err(OrchestrationError::InvalidArtifact);
        }
        Ok(e)
    }
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn coding_proxy_current_in(
        &self,
        c: &mut SqliteConnection,
        l: &LeaseRef,
        work: &Digest,
        step: u16,
        operation: &Digest,
        now: i64,
        pending: bool,
    ) -> Result<i64, OrchestrationError> {
        let w = self.coding_agent_work_in(c, l, now).await?;
        if w.identity != *work {
            return Err(OrchestrationError::ScopeMismatch);
        }
        crate::worker_control::coding_provider_ready(c, l, now).await?;
        let call = self.proxy_call(c, l, work, step).await?;
        let expiry = call.expires_at.ok_or(OrchestrationError::ScopeMismatch)?;
        if commitment(&call)? != *operation
            || now >= expiry
            || (pending && self.agent_observation(c, l, &call).await?.is_some())
        {
            return Err(OrchestrationError::RecoveryRequired);
        }
        Ok(expiry)
    }
    /// Asked before the key is opened and again before the request leaves: the permit
    /// that paid for this call is still open. It is not asked for the answer. By then
    /// the call is billed, and an Owner who renews or cancels must not lose it.
    pub(crate) async fn coding_proxy_payable_in(
        &self,
        c: &mut SqliteConnection,
        l: &LeaseRef,
        w: &super::work::CodingWork,
        step: u16,
        now: i64,
    ) -> Result<(), OrchestrationError> {
        if self.simulated_price()? {
            return Ok(());
        }
        let call = self.proxy_call(c, l, &w.identity, step).await?;
        let key = &self.coding_authority()?.key;
        permit::current(c, key, w, step, call.maximum, now)
            .await
            .map_err(|_| OrchestrationError::VerificationUnavailable)
    }
    async fn agent_observation(
        &self,
        c: &mut SqliteConnection,
        l: &LeaseRef,
        call: &Call,
    ) -> Result<Option<ExecutionEvidence>, OrchestrationError> {
        let row=sqlx::query("SELECT body,seal FROM coding_agent_observations WHERE project_id=? AND attempt_id=? AND step=?").bind(l.task.plan.project_id.as_str()).bind(l.attempt_id.as_str()).bind(i64::from(call.step)).fetch_optional(c).await?;
        row.map(|r| {
            let e: ExecutionEvidence = decode(&r.get::<Vec<u8>, _>(0), 4096)?;
            self.coding_authority()?.verify(
                b"provider-observation",
                &(call, &e),
                &r.get::<Vec<u8>, _>(1),
            )?;
            Ok(e)
        })
        .transpose()
    }
    #[cfg(test)]
    pub(crate) fn fixture_agent_enable(&mut self, maximum: i64) {
        self.coding.as_mut().unwrap().agent_maximum = Some(maximum);
    }
    #[cfg(test)]
    pub(crate) fn fixture_model_price(&mut self, price: super::price::ModelPrice) {
        self.coding.as_mut().unwrap().model_price = Some(price);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_provider_call_bytes_keep_original_mac_input() {
        let legacy = format!(
            r#"{{"work":"{}","step":1,"adapter":"open_ai_api","request":"{}","maximum":1}}"#,
            "a".repeat(64),
            "b".repeat(64)
        );
        let call: Call = serde_json::from_str(&legacy).unwrap();
        assert!(!call.proxy);
        assert_eq!(call.expires_at, None);
        assert_eq!(serde_json::to_string(&call).unwrap(), legacy);
        let mut proxy = call.clone();
        proxy.proxy = true;
        proxy.expires_at = Some(10);
        assert_ne!(commitment(&call).unwrap(), commitment(&proxy).unwrap());
        proxy.expires_at = Some(11);
        assert_ne!(commitment(&call).unwrap(), commitment(&proxy).unwrap());
    }
}
