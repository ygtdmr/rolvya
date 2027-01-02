//! ADR 0059: a project Owner's permit for paid model calls. It takes the place of a
//! signed evidence record for each call. It names one account and its key version,
//! the models with their prices, a total in US dollars and an end, and it grants
//! nothing else: the project budget, the attempt's reservation, the account check and
//! every gate for starting a worker stay in force.
use super::*;
use crate::orchestration::{
    OrchestrationError,
    coding::{
        price::{self, CallSize, LIST, ModelPrice},
        work::CodingWork,
    },
};
use rolvya_domain::money::Currency;

/// Longest permit, in days.
pub(in crate::controller_keys) const MAX_DAYS: i64 = price::PRICE_SECONDS / DAY;
const DAY: i64 = 86400;
/// Highest total, in US cents.
pub(in crate::controller_keys) const MAX_AMOUNT: i64 = 100_000;

/// Exactly what the Owner approves with the password entered again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(in crate::controller_keys) struct Terms {
    pub connection: String,
    pub credential_version: i64,
    pub models: Vec<String>,
    /// Digest of the price list that the Owner saw.
    pub prices: String,
    /// US cents.
    pub amount: i64,
    pub days: i64,
}
impl Terms {
    pub(in crate::controller_keys) fn validate(&self) -> Result<(), RegistryError> {
        atom(&self.connection)?;
        let unique: std::collections::BTreeSet<_> = self.models.iter().collect();
        if self.credential_version < 1
            || !(1..=MAX_MODELS).contains(&self.models.len())
            || unique.len() != self.models.len()
            || self.models.iter().any(|m| !listed(m))
            || self.prices.len() != 64
            || !self
                .prices
                .bytes()
                .all(|b| b"0123456789abcdef".contains(&b))
            || !(1..=MAX_AMOUNT).contains(&self.amount)
            || !(1..=MAX_DAYS).contains(&self.days)
        {
            return Err(RegistryError::InvalidInput);
        }
        Ok(())
    }
    /// Length-framed by the caller; no part can stand for another.
    pub(in crate::controller_keys) fn parts(&self) -> Vec<Vec<u8>> {
        let mut out = vec![
            self.connection.as_bytes().to_vec(),
            self.credential_version.to_be_bytes().to_vec(),
            self.prices.as_bytes().to_vec(),
            self.amount.to_be_bytes().to_vec(),
            self.days.to_be_bytes().to_vec(),
            (self.models.len() as u64).to_be_bytes().to_vec(),
        ];
        out.extend(self.models.iter().map(|m| m.as_bytes().to_vec()));
        out
    }
}
pub(super) const MAX_MODELS: usize = 8;
pub(super) fn listed(model: &str) -> bool {
    LIST.iter().any(|p| p.model == model)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Permit {
    format: u32,
    id: String,
    project: String,
    actor: String,
    connection: String,
    provider: String,
    account: String,
    credential_version: i64,
    models: Vec<String>,
    prices: Vec<ModelPrice>,
    amount: i64,
    granted_at: i64,
    expires_at: i64,
}
/// The current facts that these terms must still describe.
async fn target(
    c: &mut SqliteConnection,
    key: &ControllerKey,
    p: &ProjectId,
    terms: &Terms,
    t: i64,
) -> Result<ConnectionRecord, RegistryError> {
    terms.validate()?;
    if terms.prices != price::list_digest().map_err(|_| RegistryError::Integrity)? {
        return Err(RegistryError::Conflict);
    }
    let id = ConnectionId::parse(terms.connection.clone())?;
    let r = store::connection(c, key, &id).await?;
    let g = store::grant(c, key, &id, p).await?;
    if r.revoked || g.revoked || r.mode != AccessMode::ApiKey {
        return Err(RegistryError::Denied);
    }
    store::credential_guard(c, key, &r, p, &g.credential).await?;
    let e = g.entitlement.as_ref().ok_or(RegistryError::Denied)?;
    gate::verify_claims(&r, e, t)?;
    if g.credential.version != terms.credential_version
        || g.verified_connection_version != Some(r.version)
        || terms.models.iter().any(|m| {
            !g.models.contains(m)
                || !e.models.iter().any(|x| x.model == *m)
                || !LIST
                    .iter()
                    .any(|x| x.model == m && x.provider == r.provider)
        })
    {
        return Err(RegistryError::Conflict);
    }
    Ok(r)
}
pub(in crate::controller_keys) async fn validate(
    c: &mut SqliteConnection,
    key: &ControllerKey,
    p: &ProjectId,
    terms: &Terms,
    t: i64,
) -> Result<(), RegistryError> {
    target(c, key, p, terms, t).await.map(|_| ())
}
/// Who decided, when, and the consumed exact action.
pub(in crate::controller_keys) struct Decision<'a> {
    pub action: &'a str,
    pub actor: &'a str,
    pub at: i64,
}
/// Records the proven permit. It ends the project's earlier one, so two totals never
/// add up.
pub(in crate::controller_keys) async fn grant(
    c: &mut SqliteConnection,
    key: &ControllerKey,
    p: &ProjectId,
    terms: &Terms,
    by: Decision<'_>,
) -> Result<(), RegistryError> {
    let r = target(c, key, p, terms, by.at).await?;
    let expires_at = by
        .at
        .checked_add(terms.days * DAY)
        .ok_or(RegistryError::InvalidInput)?;
    let prices = LIST
        .iter()
        .filter(|x| terms.models.iter().any(|m| m == x.model))
        .map(|x| x.valid(by.at, expires_at))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| RegistryError::Integrity)?;
    if let Some(old) = open(c, key, p).await? {
        end(c, &old.id, by.actor, "replaced", by.at).await?;
    }
    let permit = Permit {
        format: 1,
        id: by.action.into(),
        project: p.as_str().into(),
        actor: by.actor.into(),
        connection: terms.connection.clone(),
        provider: r.provider,
        account: r.account,
        credential_version: terms.credential_version,
        models: terms.models.clone(),
        prices,
        amount: terms.amount,
        granted_at: by.at,
        expires_at,
    };
    let text = encode(&permit)?;
    one(
        sqlx::query("INSERT INTO model_permits VALUES(?,?,?,?,?,?,?,?,?)")
            .bind(&permit.id)
            .bind(&permit.project)
            .bind(&permit.actor)
            .bind(&permit.connection)
            .bind(permit.amount)
            .bind(permit.granted_at)
            .bind(permit.expires_at)
            .bind(&text)
            .bind(mac(key, b"model-permit", &[text.as_bytes()]).as_slice())
            .execute(&mut *c)
            .await?
            .rows_affected(),
    )?;
    if open(c, key, p).await? != Some(permit) {
        return Err(RegistryError::Integrity);
    }
    Ok(())
}
async fn end(
    c: &mut SqliteConnection,
    id: &str,
    actor: &str,
    reason: &str,
    t: i64,
) -> Result<(), RegistryError> {
    one(
        sqlx::query("INSERT INTO model_permit_endings VALUES(?,?,?,?)")
            .bind(id)
            .bind(actor)
            .bind(reason)
            .bind(t)
            .execute(c)
            .await?
            .rows_affected(),
    )
}
/// Stops new calls at once. A call that the provider already received can still be billed.
pub(in crate::controller_keys) async fn cancel(
    c: &mut SqliteConnection,
    key: &ControllerKey,
    p: &ProjectId,
    id: &str,
    actor: &str,
    t: i64,
) -> Result<(), RegistryError> {
    match open(c, key, p).await? {
        Some(permit) if permit.id == id => end(c, id, actor, "cancelled", t).await,
        _ => Err(RegistryError::Conflict),
    }
}
fn decode(key: &ControllerKey, row: &sqlx::sqlite::SqliteRow) -> Result<Permit, RegistryError> {
    let text: &str = row.try_get("record")?;
    let expected = mac(key, b"model-permit", &[text.as_bytes()]);
    if !bool::from(subtle::ConstantTimeEq::ct_eq(
        expected.as_slice(),
        row.try_get::<&[u8], _>("mac")?,
    )) {
        return Err(RegistryError::Integrity);
    }
    let x: Permit = serde_json::from_str(text).map_err(|_| RegistryError::Integrity)?;
    if x.format != 1
        || x.id != row.try_get::<&str, _>("permit_id")?
        || x.project != row.try_get::<&str, _>("project_id")?
        || x.actor != row.try_get::<&str, _>("actor")?
        || x.connection != row.try_get::<&str, _>("connection_id")?
        || x.amount != row.try_get::<i64, _>("amount")?
        || x.granted_at != row.try_get::<i64, _>("granted_at")?
        || x.expires_at != row.try_get::<i64, _>("expires_at")?
    {
        return Err(RegistryError::Integrity);
    }
    Ok(x)
}
/// The one permit that nobody ended. It can have expired.
async fn open(
    c: &mut SqliteConnection,
    key: &ControllerKey,
    p: &ProjectId,
) -> Result<Option<Permit>, RegistryError> {
    let rows = sqlx::query("SELECT * FROM model_permits p WHERE project_id=? AND NOT EXISTS(SELECT 1 FROM model_permit_endings e WHERE e.permit_id=p.permit_id) LIMIT 2")
        .bind(p.as_str())
        .fetch_all(c)
        .await?;
    match rows.as_slice() {
        [] => Ok(None),
        [row] => decode(key, row).map(Some),
        _ => Err(RegistryError::Integrity),
    }
}
async fn used(c: &mut SqliteConnection, id: &str) -> Result<(i64, i64), RegistryError> {
    Ok(sqlx::query_as(
        "SELECT coalesce(sum(maximum),0),count(*) FROM model_permit_calls WHERE permit_id=?",
    )
    .bind(id)
    .fetch_one(c)
    .await?)
}
impl Permit {
    /// Whether this permit covers this work now. Its Owner must still be one.
    async fn covers(
        &self,
        c: &mut SqliteConnection,
        w: &CodingWork,
        t: i64,
    ) -> Result<(), RegistryError> {
        let account = w.model_account.as_ref().ok_or(RegistryError::Denied)?;
        let p = &w.binding.task.plan.project_id;
        if self.project != p.as_str()
            || t < self.granted_at
            || t >= self.expires_at
            || account.mode != AccessMode::ApiKey
            || account.connection != self.connection
            || account.provider != self.provider
            || account.account != self.account
            || account.credential_version != self.credential_version
            || !self.models.iter().any(|m| m == w.profile.model.as_str())
        {
            return Err(RegistryError::Denied);
        }
        let owner:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM human_users u JOIN human_memberships m USING(user_id) WHERE user_id=? AND u.state='active' AND m.project_id=? AND m.state='active' AND m.role='owner')").bind(&self.actor).bind(p.as_str()).fetch_one(&mut *c).await?;
        if !owner || !crate::controller_keys::operations::external_authority_available(c, p).await?
        {
            return Err(RegistryError::Denied);
        }
        Ok(())
    }
    /// The most that one call can cost at the approved prices.
    pub(crate) fn maximum(
        &self,
        w: &CodingWork,
        size: CallSize,
        currency: Currency,
        t: i64,
    ) -> Result<i64, OrchestrationError> {
        let mut last = Err(OrchestrationError::VerificationUnavailable);
        // Shorter prompts first: the first line that the request fits is its price.
        for price in &self.prices {
            if price.model == w.profile.model.as_str() {
                last = price.maximum(&self.provider, &price.model, size, currency, t);
                if last.is_ok() {
                    break;
                }
            }
        }
        last
    }
    /// Takes the call's maximum from the permit, in the transaction that records the
    /// call. `until` is the latest end of the call.
    pub(crate) async fn take(
        &self,
        c: &mut SqliteConnection,
        w: &CodingWork,
        step: u16,
        maximum: i64,
        until: i64,
        t: i64,
    ) -> Result<(), RegistryError> {
        let (total, _) = used(c, &self.id).await?;
        if maximum < 1
            || until > self.expires_at
            || total.checked_add(maximum).is_none_or(|n| n > self.amount)
        {
            return Err(RegistryError::Denied);
        }
        one(
            sqlx::query("INSERT INTO model_permit_calls VALUES(?,?,?,?,?,?)")
                .bind(&self.project)
                .bind(w.binding.attempt_id.as_str())
                .bind(i64::from(step))
                .bind(&self.id)
                .bind(maximum)
                .bind(t)
                .execute(c)
                .await?
                .rows_affected(),
        )
    }
}
/// The open permit for this exact work. Without one, no model call is possible.
pub(crate) async fn for_work(
    c: &mut SqliteConnection,
    key: &ControllerKey,
    w: &CodingWork,
    t: i64,
) -> Result<Permit, RegistryError> {
    let permit = open(c, key, &w.binding.task.plan.project_id)
        .await?
        .ok_or(RegistryError::Denied)?;
    permit.covers(c, w, t).await?;
    Ok(permit)
}
/// Checked again before the key is opened and before the request leaves: the permit
/// that paid for this call is still the open one.
pub(crate) async fn current(
    c: &mut SqliteConnection,
    key: &ControllerKey,
    w: &CodingWork,
    step: u16,
    maximum: i64,
    t: i64,
) -> Result<(), RegistryError> {
    let permit = for_work(c, key, w, t).await?;
    let paid: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM model_permit_calls WHERE project_id=? AND attempt_id=? AND step=? AND permit_id=? AND maximum=?)")
        .bind(&permit.project)
        .bind(w.binding.attempt_id.as_str())
        .bind(i64::from(step))
        .bind(&permit.id)
        .bind(maximum)
        .fetch_one(c)
        .await?;
    if !paid {
        return Err(RegistryError::Denied);
    }
    Ok(())
}
/// The newest permit for the panel, also after its end.
pub(in crate::controller_keys) async fn latest(
    c: &mut SqliteConnection,
    key: &ControllerKey,
    p: &ProjectId,
    t: i64,
) -> Result<serde_json::Value, RegistryError> {
    let Some(row) = sqlx::query("SELECT p.*,e.reason,e.ended_at FROM model_permits p LEFT JOIN model_permit_endings e USING(permit_id) WHERE p.project_id=? ORDER BY e.permit_id IS NULL DESC,p.granted_at DESC,p.rowid DESC LIMIT 1")
        .bind(p.as_str())
        .fetch_optional(&mut *c)
        .await?
    else {
        return Ok(serde_json::Value::Null);
    };
    let permit = decode(key, &row)?;
    let (used, calls) = used(c, &permit.id).await?;
    let status = match row.try_get::<Option<&str>, _>("reason")? {
        Some(reason) => reason,
        None if t >= permit.expires_at => "expired",
        None => "active",
    };
    Ok(serde_json::json!({
        "id":permit.id,"status":status,"models":permit.models,"amount":permit.amount,
        "used":used,"calls":calls,"grantedAt":permit.granted_at,"expiresAt":permit.expires_at,
        "credentialVersion":permit.credential_version,
    }))
}
