//! RC-07 storage of the activity archive (ADR 0030, approved 2026-10-22 policy).
//!
//! The project Owner chooses, among administrator-allowed targets, where new
//! checkpoints are written, and separately approves copying the verified history to
//! another target. A proposal is not consent: the exact-action Owner executor applies
//! it. A host command performs the copy with durable, resumable progress, four total
//! attempts per object and 5/10/20-second base waits. Nothing is ever deleted, and
//! reads switch to the new target only after every object and the whole checkpoint
//! chain were verified there.
use super::*;
use crate::finance::{
    self, EvidenceRef, FinanceError, FinancialAuthorization, FinancialCommand, FinancialRequest,
    LiabilityId, ReconciliationState,
};
use crate::{PrincipalId, RequestId};
use hmac::{Hmac, KeyInit, Mac};
use rolvya_domain::money::{CostBreakdown, Currency, Money};
use std::collections::BTreeSet;

const PROPOSAL_SECONDS: i64 = 600;
pub(crate) const MAX_OBJECTS: usize = 65_536;
/// Approved storage default: one initial attempt and at most three retries.
pub const ATTEMPTS: i64 = 4;
/// Approved base waits before attempts 2, 3 and 4. Jitter is added, never removed.
pub const BASE_WAITS: [i64; 3] = [5, 10, 20];
/// Whole-manifest verification may send objects back to copying this often.
const PASSES: usize = 3;
const OPEN: &str = "('ready','copying','verifying','paused_retryable','paused_budget','blocked')";
const ACTOR: &str = "activity-migration";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum StorageRequest {
    /// Where new checkpoints and segments are written. History stays where it is.
    Target {
        target: String,
    },
    /// Copies the whole verified history to `target`. The source is kept.
    Migration {
        target: String,
    },
    Cancel {
        migration: String,
    },
}
impl StorageRequest {
    fn kind(&self) -> &'static str {
        match self {
            Self::Target { .. } => "target",
            Self::Migration { .. } => "migration",
            Self::Cancel { .. } => "cancel",
        }
    }
}
/// What the Owner approves for a migration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Manifest {
    /// Where history is read from now.
    pub source: String,
    pub sha256: String,
    pub objects: i64,
    pub bytes: i64,
    pub currency: Option<String>,
    /// The most the whole migration may reserve: each object's exposure, four times.
    pub ceiling: i64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Proposal {
    installation: String,
    id: String,
    project: String,
    actor: String,
    request: StorageRequest,
    /// The target history version that a target choice replaces.
    expected_version: i64,
    manifest: Option<Manifest>,
    created_at: i64,
    expires_at: i64,
}
/// One object of a manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Item {
    pub(crate) name: String,
    pub(crate) sha256: String,
    pub(crate) bytes: usize,
}
fn store_of<'a>(t: &'a Target, name: &str) -> &'a Arc<dyn ActivityStore> {
    if name.ends_with(".checkpoint") {
        &t.checkpoints
    } else {
        &t.objects
    }
}
fn manifest_digest(items: &[Item]) -> String {
    let mut h = Sha256::new();
    h.update(b"rolvya/activity-manifest/v1\0");
    for i in items {
        for part in [i.name.as_bytes(), i.sha256.as_bytes()] {
            h.update((part.len() as u64).to_be_bytes());
            h.update(part);
        }
        h.update((i.bytes as u64).to_be_bytes());
    }
    super::super::operations::hex(&h.finalize())
}
fn mac(k: &ControllerKey, parts: &[&[u8]]) -> [u8; 32] {
    let mut m = Hmac::<Sha256>::new_from_slice(&k.material[..]).expect("HMAC key length");
    for p in [
        b"rolvya/activity-storage/v1".as_slice(),
        &k.metadata.installation.0,
        &k.metadata.key.0,
        &k.metadata.key_version.to_be_bytes(),
    ]
    .into_iter()
    .chain(parts.iter().copied())
    {
        m.update(&(p.len() as u32).to_be_bytes());
        m.update(p);
    }
    m.finalize().into_bytes().into()
}
async fn event(
    c: &mut SqliteConnection,
    project: &str,
    reference: &str,
    kind: &str,
    ordinal: Option<i64>,
    detail: Option<&str>,
    now: i64,
) -> Outcome<()> {
    sqlx::query("INSERT INTO activity_storage_events(project_id,reference,kind,ordinal,detail,recorded_at) VALUES(?,?,?,?,?,?)")
        .bind(project)
        .bind(reference)
        .bind(kind)
        .bind(ordinal)
        .bind(detail)
        .bind(now)
        .execute(c)
        .await?;
    Ok(())
}
async fn target_version(c: &mut SqliteConnection, p: &ProjectId) -> Outcome<i64> {
    Ok(sqlx::query_scalar(
        "SELECT coalesce(max(version),0) FROM activity_storage_targets WHERE project_id=?",
    )
    .bind(p.as_str())
    .fetch_one(c)
    .await?)
}
async fn open_migration(c: &mut SqliteConnection, p: &ProjectId) -> Outcome<Option<String>> {
    Ok(sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT migration_id FROM activity_migrations WHERE project_id=? AND state IN {OPEN}"
    )))
    .bind(p.as_str())
    .fetch_optional(c)
    .await?)
}
async fn manifest_rows(c: &mut SqliteConnection, id: &str) -> Outcome<Vec<Item>> {
    sqlx::query("SELECT name,sha256,bytes FROM activity_migration_objects WHERE migration_id=? ORDER BY ordinal")
        .bind(id)
        .fetch_all(c)
        .await?
        .iter()
        .map(|r| {
            Ok(Item {
                name: r.try_get(0)?,
                sha256: r.try_get(1)?,
                bytes: usize::try_from(r.try_get::<i64, _>(2)?)
                    .map_err(|_| ActivityError::Storage)?,
            })
        })
        .collect()
}

impl ActivityArchive {
    /// The project's whole verified history, read from where it is now: every
    /// segment before the checkpoint that names it.
    pub(crate) async fn manifest_items(
        &self,
        store: &PlanStore,
        project: &ProjectId,
    ) -> Outcome<(Placement, Vec<Item>)> {
        let (p, reader) = self.view(store, project).await?;
        let chain = self.list_in(&reader, store, project).await?;
        let mut items = Vec::new();
        let mut seen = BTreeSet::new();
        for v in &chain {
            for (class, object) in &v.checkpoint.objects {
                let name = format!("{}.segment", object.sha256);
                if seen.insert(name.clone()) {
                    let (_, bytes) = self.segment_sized(&reader, project, *class, object).await?;
                    items.push(Item {
                        name,
                        sha256: object.sha256.clone(),
                        bytes,
                    });
                }
            }
            items.push(Item {
                name: self.name(project, v.checkpoint.number),
                sha256: v.digest.clone(),
                bytes: v.size,
            });
            if items.len() > MAX_OBJECTS {
                return Err(ActivityError::ResourceLimit);
            }
        }
        Ok((p, items))
    }
    /// Each object's declared exposure, four times: every attempt may be charged.
    fn ceiling(&self, target: &str, items: &[Item]) -> Outcome<i64> {
        let t = self
            .target(target)
            .ok_or(ActivityError::Unverified("target_not_allowed"))?;
        let mut total: i64 = 0;
        for i in items {
            let (s, x) = store_of(t, &i.name).exposure(i.bytes);
            if s < 0 || x < 0 {
                return Err(ActivityError::ResourceLimit);
            }
            total = s
                .checked_add(x)
                .and_then(|e| e.checked_mul(ATTEMPTS))
                .and_then(|e| total.checked_add(e))
                .ok_or(ActivityError::ResourceLimit)?;
        }
        Ok(total)
    }
    fn allowed(&self, target: &str) -> Outcome<()> {
        if self.target(target).is_some() {
            Ok(())
        } else {
            Err(ActivityError::Unverified("target_not_allowed"))
        }
    }
    /// What is still true of a request now, inside the caller's transaction.
    async fn check(
        &self,
        c: &mut SqliteConnection,
        p: &ProjectId,
        r: &StorageRequest,
    ) -> Outcome<Placement> {
        let now = placement(c, p).await?;
        match r {
            StorageRequest::Target { target } => {
                self.allowed(target)?;
                if *target == now.write {
                    return Err(ActivityError::Conflict);
                }
            }
            StorageRequest::Migration { target } => {
                self.allowed(target)?;
                if *target == now.home || open_migration(c, p).await?.is_some() {
                    return Err(ActivityError::Conflict);
                }
            }
            StorageRequest::Cancel { migration } => {
                if open_migration(c, p).await?.as_deref() != Some(migration.as_str()) {
                    return Err(ActivityError::Conflict);
                }
            }
        }
        Ok(now)
    }
    /// Stages an exact proposal. `items` is the manifest of a migration, read from
    /// storage before this transaction; it must still describe the same placement.
    /// Returns the digest the Owner's action names, and the manifest it approves.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn stage_storage(
        &self,
        c: &mut SqliteConnection,
        k: &ControllerKey,
        actor: &str,
        p: &ProjectId,
        r: &StorageRequest,
        items: Option<(&Placement, &[Item])>,
        now: i64,
        id: &str,
    ) -> Outcome<(String, Option<Manifest>)> {
        let current = self.check(c, p, r).await?;
        let manifest = match (r, items) {
            (StorageRequest::Migration { target }, Some((seen, items))) => {
                if *seen != current || items.is_empty() || items.len() > MAX_OBJECTS {
                    return Err(ActivityError::Conflict);
                }
                let ceiling = self.ceiling(target, items)?;
                let currency = if ceiling > 0 {
                    Some(
                        finance::account(c, p)
                            .await
                            .map_err(|_| ActivityError::Unverified("budget_missing"))?
                            .to_string(),
                    )
                } else {
                    None
                };
                Some(Manifest {
                    source: current.home.clone(),
                    sha256: manifest_digest(items),
                    objects: items.len() as i64,
                    bytes: items.iter().map(|i| i.bytes as i64).sum(),
                    currency,
                    ceiling,
                })
            }
            (StorageRequest::Migration { .. }, None) | (_, Some(_)) => {
                return Err(ActivityError::Conflict);
            }
            _ => None,
        };
        let proposal = Proposal {
            installation: self.installation.clone(),
            id: id.to_owned(),
            project: p.as_str().to_owned(),
            actor: actor.to_owned(),
            request: r.clone(),
            expected_version: target_version(c, p).await?,
            manifest,
            created_at: now,
            expires_at: now
                .checked_add(PROPOSAL_SECONDS)
                .ok_or(ActivityError::ResourceLimit)?,
        };
        let text = String::from_utf8(encode(&proposal)?).map_err(|_| ActivityError::Storage)?;
        sqlx::query("INSERT INTO activity_storage_proposals(proposal_id,project_id,actor,kind,record,record_mac,expires_at) VALUES(?,?,?,?,?,?,?)")
            .bind(id)
            .bind(p.as_str())
            .bind(actor)
            .bind(r.kind())
            .bind(&text)
            .bind(mac(k, &[text.as_bytes()]).as_slice())
            .bind(proposal.expires_at)
            .execute(&mut *c)
            .await?;
        if let Some((_, items)) = items {
            for (n, i) in items.iter().enumerate() {
                sqlx::query("INSERT INTO activity_migration_objects(migration_id,ordinal,name,sha256,bytes) VALUES(?,?,?,?,?)")
                    .bind(id)
                    .bind(n as i64)
                    .bind(&i.name)
                    .bind(&i.sha256)
                    .bind(i.bytes as i64)
                    .execute(&mut *c)
                    .await?;
            }
        }
        Ok((sha(text.as_bytes()), proposal.manifest))
    }
    #[allow(clippy::too_many_arguments)]
    async fn proposal(
        &self,
        c: &mut SqliteConnection,
        k: &ControllerKey,
        id: &str,
        digest: &str,
        actor: &str,
        p: &ProjectId,
        now: i64,
    ) -> Outcome<Proposal> {
        let r = sqlx::query("SELECT * FROM activity_storage_proposals WHERE proposal_id=? AND project_id=? AND actor=? AND state='pending'")
            .bind(id)
            .bind(p.as_str())
            .bind(actor)
            .fetch_optional(&mut *c)
            .await?
            .ok_or(ActivityError::Conflict)?;
        let text: String = r.try_get("record")?;
        let tag: Vec<u8> = r.try_get("record_mac")?;
        if !bool::from(subtle::ConstantTimeEq::ct_eq(
            tag.as_slice(),
            mac(k, &[text.as_bytes()]).as_slice(),
        )) || sha(text.as_bytes()) != digest
        {
            return Err(ActivityError::Unverified("proposal_altered"));
        }
        let v: Proposal = serde_json::from_str(&text).map_err(unverified("proposal_altered"))?;
        if v.id != id
            || v.actor != actor
            || v.project != p.as_str()
            || v.installation != self.installation
            || v.request.kind() != r.try_get::<&str, _>("kind")?
            || v.expires_at != r.try_get::<i64, _>("expires_at")?
        {
            return Err(ActivityError::Unverified("proposal_altered"));
        }
        if now < v.created_at || now >= v.expires_at {
            return Err(ActivityError::Conflict);
        }
        self.check(c, p, &v.request).await?;
        match (&v.request, &v.manifest) {
            (StorageRequest::Target { .. }, None) | (StorageRequest::Cancel { .. }, None) => {
                if v.expected_version != target_version(c, p).await? {
                    return Err(ActivityError::Conflict);
                }
            }
            (StorageRequest::Migration { target }, Some(m)) => {
                let items = manifest_rows(c, id).await?;
                let home = placement(c, p).await?.home;
                if manifest_digest(&items) != m.sha256
                    || items.len() as i64 != m.objects
                    || self.ceiling(target, &items)? != m.ceiling
                {
                    return Err(ActivityError::Unverified("manifest_altered"));
                }
                if home != m.source {
                    return Err(ActivityError::Conflict);
                }
            }
            _ => return Err(ActivityError::Unverified("proposal_altered")),
        }
        Ok(v)
    }
    /// Called only by the exact-action Owner executor, inside its transaction.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn validate_storage(
        &self,
        c: &mut SqliteConnection,
        k: &ControllerKey,
        id: &str,
        digest: &str,
        actor: &str,
        p: &ProjectId,
        now: i64,
    ) -> Outcome<()> {
        self.proposal(c, k, id, digest, actor, p, now)
            .await
            .map(|_| ())
    }
    /// Applies a validated proposal once. Returns when the proposal expires.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn apply_storage(
        &self,
        c: &mut SqliteConnection,
        k: &ControllerKey,
        id: &str,
        digest: &str,
        actor: &str,
        p: &ProjectId,
        now: i64,
    ) -> Outcome<i64> {
        let v = self.proposal(c, k, id, digest, actor, p, now).await?;
        match (&v.request, &v.manifest) {
            (StorageRequest::Target { target }, _) => {
                sqlx::query("INSERT INTO activity_storage_targets VALUES(?,?,?,?,?,?)")
                    .bind(p.as_str())
                    .bind(v.expected_version + 1)
                    .bind(target)
                    .bind(id)
                    .bind(actor)
                    .bind(now)
                    .execute(&mut *c)
                    .await?;
                event(c, p.as_str(), id, "target_selected", None, None, now).await?;
            }
            (StorageRequest::Migration { target }, Some(m)) => {
                sqlx::query("INSERT INTO activity_migrations(migration_id,project_id,source,target,manifest,objects,currency,ceiling,actor,approved_at,state,updated_at) VALUES(?,?,?,?,?,?,?,?,?,?,'ready',?)")
                    .bind(id)
                    .bind(p.as_str())
                    .bind(&m.source)
                    .bind(target)
                    .bind(&m.sha256)
                    .bind(m.objects)
                    .bind(&m.currency)
                    .bind(m.ceiling)
                    .bind(actor)
                    .bind(now)
                    .bind(now)
                    .execute(&mut *c)
                    .await?;
                event(c, p.as_str(), id, "migration_approved", None, None, now).await?;
            }
            (StorageRequest::Cancel { migration }, _) => {
                let n = sqlx::query(sqlx::AssertSqlSafe(format!("UPDATE activity_migrations SET state='cancelled',reason='owner_cancelled',updated_at=? WHERE migration_id=? AND project_id=? AND state IN {OPEN}")))
                    .bind(now)
                    .bind(migration)
                    .bind(p.as_str())
                    .execute(&mut *c)
                    .await?
                    .rows_affected();
                if n != 1 {
                    return Err(ActivityError::Conflict);
                }
                event(
                    c,
                    p.as_str(),
                    migration,
                    "migration_cancelled",
                    None,
                    None,
                    now,
                )
                .await?;
            }
            (StorageRequest::Migration { .. }, None) => {
                return Err(ActivityError::Unverified("proposal_altered"));
            }
        }
        let n = sqlx::query(
            "UPDATE activity_storage_proposals SET state='applied' WHERE proposal_id=? AND state='pending'",
        )
        .bind(id)
        .execute(&mut *c)
        .await?
        .rows_affected();
        if n != 1 {
            return Err(ActivityError::Conflict);
        }
        Ok(v.expires_at)
    }
    /// Owner-visible state: allowed targets, placement and every migration.
    pub(crate) async fn storage_status(
        &self,
        c: &mut SqliteConnection,
        p: &ProjectId,
    ) -> Outcome<serde_json::Value> {
        let placement = placement(c, p).await?;
        let targets: Vec<_> = self
            .targets
            .keys()
            .map(|id| serde_json::json!({"id":id,"independentlyProtected":self.target_protected(id)}))
            .collect();
        let rows = sqlx::query("SELECT m.*,(SELECT count(*) FROM activity_migration_objects o WHERE o.migration_id=m.migration_id AND o.state='verified') AS verified,(SELECT max(eligible_at) FROM activity_migration_objects o WHERE o.migration_id=m.migration_id AND o.state<>'verified') AS eligible FROM activity_migrations m WHERE m.project_id=? ORDER BY m.approved_at DESC,m.rowid DESC LIMIT 20")
            .bind(p.as_str())
            .fetch_all(&mut *c)
            .await?;
        let mut migrations = Vec::new();
        for r in rows {
            migrations.push(serde_json::json!({
                "migration": r.try_get::<String, _>("migration_id")?,
                "source": r.try_get::<String, _>("source")?,
                "target": r.try_get::<String, _>("target")?,
                "state": r.try_get::<String, _>("state")?,
                "reason": r.try_get::<Option<String>, _>("reason")?,
                "objects": r.try_get::<i64, _>("objects")?,
                "verified": r.try_get::<i64, _>("verified")?,
                "nextEligibleAt": r.try_get::<Option<i64>, _>("eligible")?.filter(|t| *t > 0),
                "currency": r.try_get::<Option<String>, _>("currency")?,
                "ceiling": r.try_get::<i64, _>("ceiling")?,
                "reserved": r.try_get::<i64, _>("reserved")?,
                "sourceDeleted": false,
            }));
        }
        Ok(serde_json::json!({
            "schema": 1,
            "project": p.as_str(),
            "targets": targets,
            "write": placement.write,
            "home": placement.home,
            "migrations": migrations,
        }))
    }
}

/// Time and waiting of a migration run. Tests replace it; the host sleeps.
pub trait Pace: Send + Sync {
    fn now(&self) -> i64;
    /// A bounded random addition, in seconds, to an approved base wait.
    fn jitter(&self, base: i64) -> i64;
    /// Waits until `until`; `false` when this run does not wait that long.
    fn wait(&self, until: i64) -> Pin<Box<dyn Future<Output = bool> + Send + '_>>;
}
/// At most one fifth of the base wait: 0–1, 0–2 and 0–4 seconds.
pub fn jitter_bound(base: i64) -> i64 {
    base / 5
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrationReport {
    pub migration: String,
    pub project: String,
    pub state: String,
    pub reason: Option<String>,
    pub objects: i64,
    pub verified: i64,
}
struct Run {
    id: String,
    project: ProjectId,
    target: String,
    manifest: String,
    currency: Option<Currency>,
    ceiling: i64,
    actor: String,
    generation: i64,
}
#[derive(Debug)]
enum Stop {
    /// The migration changed state and this run ends for it.
    Paused,
    /// Another run or the Owner changed it; this run must not write.
    Fenced,
}
type Step<T> = Result<T, Stop>;
/// What one attempt found or did.
enum Transfer {
    Present,
    Written,
}
struct Exactly<'a>(&'a FinancialRequest);
impl FinancialAuthorization for Exactly<'_> {
    fn permits(&self, _: &PrincipalId, r: &FinancialRequest, _: i64) -> bool {
        r == self.0
    }
}
fn ids(m: &Run, ordinal: i64, attempt: i64) -> Outcome<(LiabilityId, String)> {
    let tail = format!("{}-{ordinal}-{attempt}", m.id);
    Ok((
        LiabilityId::new(format!("activity-{tail}")).map_err(|_| ActivityError::Storage)?,
        tail,
    ))
}
fn costs(currency: Currency, storage: i64, transfer: i64) -> Outcome<CostBreakdown> {
    let m = |n| Money::new(n, currency).map_err(|_| ActivityError::ResourceLimit);
    Ok(CostBreakdown {
        ai_api: m(0)?,
        compute: m(0)?,
        storage: m(storage)?,
        transfer: m(transfer)?,
    })
}
fn transient(e: ActivityError) -> Option<i64> {
    match e {
        ActivityError::Storage => Some(0),
        ActivityError::Throttled(s) => Some(i64::from(s)),
        _ => None,
    }
}
fn blocking(e: ActivityError) -> &'static str {
    match e {
        ActivityError::Unverified(r @ ("source_missing" | "source_changed")) => r,
        ActivityError::ResourceLimit => "resource_limit",
        _ => "destination_mismatch",
    }
}

impl ActivityArchive {
    /// Runs every unfinished migration whose Owner approval and target are still
    /// valid. Requires the caller's exclusive writer lock. One migration's failure
    /// does not stop the others.
    pub async fn migrate(
        &self,
        store: &PlanStore,
        pace: &dyn Pace,
    ) -> Outcome<Vec<MigrationReport>> {
        let mut c = store.pool.begin().await?;
        let open: Vec<(String, String)> = sqlx::query_as(sqlx::AssertSqlSafe(format!("SELECT migration_id,project_id FROM activity_migrations WHERE state IN {OPEN} OR (state='cancelled' AND EXISTS(SELECT 1 FROM activity_migration_objects o WHERE o.migration_id=activity_migrations.migration_id AND o.inflight=1)) ORDER BY approved_at,rowid")))
            .fetch_all(&mut *c)
            .await?;
        // A project under a restore hold copies nothing; the others continue.
        let mut ids = Vec::with_capacity(open.len());
        let mut held = false;
        for (id, project) in open {
            let project = ProjectId::new(project).map_err(|_| ActivityError::Storage)?;
            if super::super::operations::external_authority_available(&mut c, &project).await? {
                ids.push(id);
            } else {
                held = true;
            }
        }
        c.commit().await?;
        if held && ids.is_empty() {
            return Err(ActivityError::Conflict);
        }
        let mut out = Vec::new();
        for id in ids {
            match self.run(store, pace, &id).await {
                Ok(()) | Err(Stop::Paused) | Err(Stop::Fenced) => {}
            }
            out.push(self.report(store, &id).await?);
        }
        Ok(out)
    }
    async fn report(&self, store: &PlanStore, id: &str) -> Outcome<MigrationReport> {
        let r = sqlx::query("SELECT project_id,state,reason,objects,(SELECT count(*) FROM activity_migration_objects o WHERE o.migration_id=m.migration_id AND o.state='verified') FROM activity_migrations m WHERE migration_id=?")
            .bind(id)
            .fetch_one(&store.pool)
            .await?;
        Ok(MigrationReport {
            migration: id.to_owned(),
            project: r.try_get(0)?,
            state: r.try_get(1)?,
            reason: r.try_get(2)?,
            objects: r.try_get(3)?,
            verified: r.try_get(4)?,
        })
    }
    async fn run(&self, store: &PlanStore, pace: &dyn Pace, id: &str) -> Step<()> {
        let (m, state) = self.load(store, id).await?;
        // A cancelled migration only has its interrupted attempts closed.
        let m = if state == "cancelled" {
            m
        } else {
            self.begin(store, pace, m).await?
        };
        // An attempt that a crash interrupted may have been charged: settle it at
        // its full bound before anything else, and look at the destination again.
        let inflight: Vec<(i64, i64)> = sqlx::query_as("SELECT ordinal,attempts FROM activity_migration_objects WHERE migration_id=? AND inflight=1")
            .bind(id)
            .fetch_all(&store.pool)
            .await
            .map_err(|_| Stop::Paused)?;
        for (ordinal, attempt) in inflight {
            let tx = self.close(store, &m, ordinal, attempt, true).await?;
            tx.commit().await.map_err(|_| Stop::Paused)?;
        }
        if state == "cancelled" || state == "blocked" {
            return Ok(());
        }
        if !self.owner_current(store, &m).await? {
            return self
                .block(store, &m, "owner_authority", None, pace.now())
                .await;
        }
        let Some(target) = self.target(&m.target).cloned() else {
            return self
                .block(store, &m, "target_not_allowed", None, pace.now())
                .await;
        };
        let items = {
            let mut c = store.pool.acquire().await.map_err(|_| Stop::Paused)?;
            manifest_rows(&mut c, id).await.map_err(|_| Stop::Paused)?
        };
        if manifest_digest(&items) != m.manifest {
            return self
                .block(store, &m, "manifest_altered", None, pace.now())
                .await;
        }
        let source = {
            let mut c = store.pool.acquire().await.map_err(|_| Stop::Paused)?;
            let p = placement(&mut c, &m.project)
                .await
                .map_err(|_| Stop::Paused)?;
            self.reader(&p, Some(&m.target))
        };
        for _ in 0..PASSES {
            self.copy(store, pace, &m, &target, &source, &items).await?;
            if self.verify_all(store, pace, &m, &target, &items).await? {
                return Ok(());
            }
        }
        self.block(store, &m, "verification_unstable", None, pace.now())
            .await
    }
    async fn load(&self, store: &PlanStore, id: &str) -> Step<(Run, String)> {
        let r = sqlx::query("SELECT * FROM activity_migrations WHERE migration_id=?")
            .bind(id)
            .fetch_one(&store.pool)
            .await
            .map_err(|_| Stop::Paused)?;
        let get = |_: sqlx::Error| Stop::Paused;
        let currency: Option<String> = r.try_get("currency").map_err(get)?;
        let m = Run {
            id: id.to_owned(),
            project: ProjectId::new(r.try_get::<String, _>("project_id").map_err(get)?)
                .map_err(|_| Stop::Paused)?,
            target: r.try_get("target").map_err(get)?,
            manifest: r.try_get("manifest").map_err(get)?,
            currency: currency
                .map(|c| Currency::new(&c))
                .transpose()
                .map_err(|_| Stop::Paused)?,
            ceiling: r.try_get("ceiling").map_err(get)?,
            actor: r.try_get("actor").map_err(get)?,
            generation: r.try_get("generation").map_err(get)?,
        };
        Ok((m, r.try_get("state").map_err(get)?))
    }
    /// Takes the next generation: any older run can no longer write.
    async fn begin(&self, store: &PlanStore, pace: &dyn Pace, mut m: Run) -> Step<Run> {
        let n = sqlx::query("UPDATE activity_migrations SET generation=?,updated_at=? WHERE migration_id=? AND generation=?")
            .bind(m.generation + 1)
            .bind(pace.now())
            .bind(&m.id)
            .bind(m.generation)
            .execute(&store.pool)
            .await
            .map_err(|_| Stop::Fenced)?
            .rows_affected();
        if n != 1 {
            return Err(Stop::Fenced);
        }
        m.generation += 1;
        Ok(m)
    }
    /// The approving Owner still holds the role, and the approval was applied by
    /// the exact-action executor.
    async fn owner_current(&self, store: &PlanStore, m: &Run) -> Step<bool> {
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM human_memberships h JOIN human_users u USING(user_id) WHERE h.project_id=?1 AND h.user_id=?2 AND h.role='owner' AND h.state='active' AND u.state='active') AND EXISTS(SELECT 1 FROM human_owner_actions a JOIN human_owner_effects e USING(action_id) WHERE a.project_id=?1 AND a.actor=?2 AND a.state='committed' AND json_extract(a.payload,'$.type')='ActivityStorage' AND json_extract(a.payload,'$.proposal')=?3)")
            .bind(m.project.as_str())
            .bind(&m.actor)
            .bind(&m.id)
            .fetch_one(&store.pool)
            .await
            .map_err(|_| Stop::Paused)
    }
    /// This run still owns the migration, and it is still unfinished.
    async fn fenced(c: &mut SqliteConnection, m: &Run) -> Step<()> {
        let ok: bool = sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT EXISTS(SELECT 1 FROM activity_migrations WHERE migration_id=? AND generation=? AND state IN {OPEN} AND state<>'blocked')")))
            .bind(&m.id)
            .bind(m.generation)
            .fetch_one(c)
            .await
            .map_err(|_| Stop::Paused)?;
        if ok { Ok(()) } else { Err(Stop::Fenced) }
    }
    async fn set_state(
        &self,
        store: &PlanStore,
        m: &Run,
        state: &str,
        reason: Option<&str>,
        ordinal: Option<i64>,
        now: i64,
    ) -> Step<()> {
        let mut tx = store
            .pool
            .begin_immediate()
            .await
            .map_err(|_| Stop::Paused)?;
        Self::fenced(&mut tx, m).await?;
        let previous: String =
            sqlx::query_scalar("SELECT state FROM activity_migrations WHERE migration_id=?")
                .bind(&m.id)
                .fetch_one(&mut *tx)
                .await
                .map_err(|_| Stop::Paused)?;
        sqlx::query(
            "UPDATE activity_migrations SET state=?,reason=?,updated_at=? WHERE migration_id=?",
        )
        .bind(state)
        .bind(reason)
        .bind(now)
        .bind(&m.id)
        .execute(&mut *tx)
        .await
        .map_err(|_| Stop::Paused)?;
        let kind = match state {
            "copying" if previous != "copying" && previous != "ready" => Some("resumed"),
            "copying" => None,
            other => Some(other),
        };
        if let Some(kind) = kind {
            event(
                &mut tx,
                m.project.as_str(),
                &m.id,
                kind,
                ordinal,
                reason,
                now,
            )
            .await
            .map_err(|_| Stop::Paused)?;
        }
        tx.commit().await.map_err(|_| Stop::Paused)
    }
    async fn block(
        &self,
        store: &PlanStore,
        m: &Run,
        reason: &str,
        ordinal: Option<i64>,
        now: i64,
    ) -> Step<()> {
        self.set_state(store, m, "blocked", Some(reason), ordinal, now)
            .await?;
        Err(Stop::Paused)
    }
    async fn pause(
        &self,
        store: &PlanStore,
        m: &Run,
        state: &str,
        reason: &str,
        ordinal: i64,
        now: i64,
    ) -> Step<()> {
        self.set_state(store, m, state, Some(reason), Some(ordinal), now)
            .await?;
        Err(Stop::Paused)
    }
    async fn copy(
        &self,
        store: &PlanStore,
        pace: &dyn Pace,
        m: &Run,
        target: &Target,
        source: &Target,
        items: &[Item],
    ) -> Step<()> {
        loop {
            let next: Option<(i64, String, i64, i64)> = sqlx::query_as("SELECT ordinal,state,attempts,eligible_at FROM activity_migration_objects WHERE migration_id=? AND state<>'verified' ORDER BY ordinal LIMIT 1")
                .bind(&m.id)
                .fetch_optional(&store.pool)
                .await
                .map_err(|_| Stop::Paused)?;
            let Some((ordinal, _, attempts, eligible)) = next else {
                return Ok(());
            };
            let item = usize::try_from(ordinal)
                .ok()
                .and_then(|n| items.get(n))
                .ok_or(Stop::Paused)?;
            if attempts >= ATTEMPTS {
                return self
                    .block(store, m, "retry_exhausted", Some(ordinal), pace.now())
                    .await;
            }
            if eligible > pace.now() && !pace.wait(eligible).await {
                return self
                    .pause(store, m, "paused_retryable", "waiting", ordinal, pace.now())
                    .await;
            }
            let attempt = attempts + 1;
            self.intent(store, pace, m, target, item, ordinal, attempt)
                .await?;
            crash("migration-intent");
            let outcome = self.transfer(target, source, item).await;
            let now = pace.now();
            match outcome {
                Ok(t) => {
                    let charged = matches!(t, Transfer::Written);
                    let mut tx = self.close(store, m, ordinal, attempt, charged).await?;
                    sqlx::query("UPDATE activity_migration_objects SET state='verified',failure=NULL WHERE migration_id=? AND ordinal=?")
                        .bind(&m.id)
                        .bind(ordinal)
                        .execute(&mut *tx)
                        .await
                        .map_err(|_| Stop::Paused)?;
                    let detail = (!charged).then_some("already_present");
                    event(
                        &mut tx,
                        m.project.as_str(),
                        &m.id,
                        "object_verified",
                        Some(ordinal),
                        detail,
                        now,
                    )
                    .await
                    .map_err(|_| Stop::Paused)?;
                    tx.commit().await.map_err(|_| Stop::Paused)?;
                    crash("migration-recorded");
                }
                Err(e) => match transient(e) {
                    Some(floor) => {
                        let wait = usize::try_from(attempt - 1)
                            .ok()
                            .and_then(|n| BASE_WAITS.get(n))
                            .map(|b| b + pace.jitter(*b).clamp(0, jitter_bound(*b)));
                        let eligible = wait
                            .map(|w| (now + w).max(now.saturating_add(floor)))
                            .unwrap_or(now);
                        let class = if matches!(e, ActivityError::Throttled(_)) {
                            "throttled"
                        } else {
                            "transient"
                        };
                        let mut tx = self.close(store, m, ordinal, attempt, true).await?;
                        sqlx::query("UPDATE activity_migration_objects SET failure=?,eligible_at=? WHERE migration_id=? AND ordinal=?")
                            .bind(class)
                            .bind(eligible)
                            .bind(&m.id)
                            .bind(ordinal)
                            .execute(&mut *tx)
                            .await
                            .map_err(|_| Stop::Paused)?;
                        event(
                            &mut tx,
                            m.project.as_str(),
                            &m.id,
                            "attempt_failed",
                            Some(ordinal),
                            Some(class),
                            now,
                        )
                        .await
                        .map_err(|_| Stop::Paused)?;
                        tx.commit().await.map_err(|_| Stop::Paused)?;
                        if attempt >= ATTEMPTS {
                            return self
                                .block(store, m, "retry_exhausted", Some(ordinal), now)
                                .await;
                        }
                        self.set_state(
                            store,
                            m,
                            "paused_retryable",
                            Some(class),
                            Some(ordinal),
                            now,
                        )
                        .await?;
                    }
                    None => {
                        let reason = blocking(e);
                        let mut tx = self.close(store, m, ordinal, attempt, true).await?;
                        sqlx::query("UPDATE activity_migration_objects SET failure=? WHERE migration_id=? AND ordinal=?")
                            .bind(reason)
                            .bind(&m.id)
                            .bind(ordinal)
                            .execute(&mut *tx)
                            .await
                            .map_err(|_| Stop::Paused)?;
                        tx.commit().await.map_err(|_| Stop::Paused)?;
                        return self.block(store, m, reason, Some(ordinal), now).await;
                    }
                },
            }
        }
    }
    /// Records the attempt and reserves its full exposure first: whatever happens
    /// next, the attempt is counted and its cost is bounded.
    #[allow(clippy::too_many_arguments)]
    async fn intent(
        &self,
        store: &PlanStore,
        pace: &dyn Pace,
        m: &Run,
        target: &Target,
        item: &Item,
        ordinal: i64,
        attempt: i64,
    ) -> Step<()> {
        let now = pace.now();
        let (s, x) = store_of(target, &item.name).exposure(item.bytes);
        let total = s.checked_add(x).ok_or(Stop::Paused)?;
        let mut tx = store
            .pool
            .begin_immediate()
            .await
            .map_err(|_| Stop::Paused)?;
        Self::fenced(&mut tx, m).await?;
        if total > 0 {
            let reserved: i64 =
                sqlx::query_scalar("SELECT reserved FROM activity_migrations WHERE migration_id=?")
                    .bind(&m.id)
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(|_| Stop::Paused)?;
            let currency = m.currency.ok_or(Stop::Paused)?;
            if reserved.checked_add(total).is_none_or(|r| r > m.ceiling) {
                drop(tx);
                return self
                    .pause(store, m, "paused_budget", "migration_ceiling", ordinal, now)
                    .await;
            }
            let (liability, tail) = ids(m, ordinal, attempt).map_err(|_| Stop::Paused)?;
            let request = FinancialRequest {
                project: m.project.clone(),
                request_id: RequestId::new(format!("activity-reserve-{tail}"))
                    .map_err(|_| Stop::Paused)?,
                actor: PrincipalId::new(ACTOR).map_err(|_| Stop::Paused)?,
                reason: "Owner-approved activity archive migration attempt".into(),
                command: FinancialCommand::Reserve {
                    liability,
                    maximum: costs(currency, s, x).map_err(|_| Stop::Paused)?,
                    bound_evidence: EvidenceRef::new(format!("activity-bound-{}", m.id))
                        .map_err(|_| Stop::Paused)?,
                },
            };
            match finance::apply_in(&mut tx, &request, &Exactly(&request)).await {
                Ok(_) => {}
                Err(e) => {
                    drop(tx);
                    let reason = match e {
                        FinanceError::InsufficientBudget => "budget",
                        FinanceError::UncertainExposure => "uncertain_exposure",
                        _ => "budget_unavailable",
                    };
                    return self
                        .pause(store, m, "paused_budget", reason, ordinal, now)
                        .await;
                }
            }
            sqlx::query("UPDATE activity_migrations SET reserved=reserved+? WHERE migration_id=?")
                .bind(total)
                .bind(&m.id)
                .execute(&mut *tx)
                .await
                .map_err(|_| Stop::Paused)?;
        }
        let previous: String =
            sqlx::query_scalar("SELECT state FROM activity_migrations WHERE migration_id=?")
                .bind(&m.id)
                .fetch_one(&mut *tx)
                .await
                .map_err(|_| Stop::Paused)?;
        if previous.starts_with("paused_") {
            event(
                &mut tx,
                m.project.as_str(),
                &m.id,
                "resumed",
                Some(ordinal),
                None,
                now,
            )
            .await
            .map_err(|_| Stop::Paused)?;
        }
        let n = sqlx::query("UPDATE activity_migration_objects SET attempts=?,inflight=1,state='pending' WHERE migration_id=? AND ordinal=? AND attempts=? AND inflight=0")
            .bind(attempt)
            .bind(&m.id)
            .bind(ordinal)
            .bind(attempt - 1)
            .execute(&mut *tx)
            .await
            .map_err(|_| Stop::Paused)?
            .rows_affected();
        if n != 1 {
            return Err(Stop::Fenced);
        }
        sqlx::query("UPDATE activity_migrations SET state='copying',reason=NULL,updated_at=? WHERE migration_id=?")
            .bind(now)
            .bind(&m.id)
            .execute(&mut *tx)
            .await
            .map_err(|_| Stop::Paused)?;
        event(
            &mut tx,
            m.project.as_str(),
            &m.id,
            "attempt_started",
            Some(ordinal),
            None,
            now,
        )
        .await
        .map_err(|_| Stop::Paused)?;
        tx.commit().await.map_err(|_| Stop::Paused)
    }
    /// The destination first: an earlier attempt may already have written it.
    async fn transfer(&self, target: &Target, source: &Target, item: &Item) -> Outcome<Transfer> {
        let destination = store_of(target, &item.name);
        if let Some(b) = destination.get(&item.name, item.bytes).await? {
            return if sha(&b) == item.sha256 {
                Ok(Transfer::Present)
            } else {
                Err(ActivityError::Unverified("destination_mismatch"))
            };
        }
        let bytes = match store_of(source, &item.name)
            .get(&item.name, item.bytes)
            .await
        {
            Ok(Some(b)) => b,
            Ok(None) => return Err(ActivityError::Unverified("source_missing")),
            Err(ActivityError::Unverified(_)) => {
                return Err(ActivityError::Unverified("source_changed"));
            }
            Err(e) => return Err(e),
        };
        if sha(&bytes) != item.sha256 {
            return Err(ActivityError::Unverified("source_changed"));
        }
        destination.put_new(&item.name, &bytes).await?;
        crash("migration-written");
        match destination.get(&item.name, item.bytes).await? {
            Some(b) if sha(&b) == item.sha256 => Ok(Transfer::Written),
            Some(_) => Err(ActivityError::Unverified("destination_mismatch")),
            None => Err(ActivityError::Storage),
        }
    }
    /// Settles the attempt's reservation — at its full bound when anything may have
    /// been written — and ends the attempt. Returns the open transaction only if this
    /// run still owns the migration; a cancelled or fenced migration still has its
    /// attempt closed, and the run stops.
    async fn close(
        &self,
        store: &PlanStore,
        m: &Run,
        ordinal: i64,
        attempt: i64,
        charged: bool,
    ) -> Step<sqlx::Transaction<'static, sqlx::Sqlite>> {
        let mut tx = store
            .pool
            .begin_immediate()
            .await
            .map_err(|_| Stop::Paused)?;
        if let Some(currency) = m.currency {
            self.settle(&mut tx, m, currency, ordinal, attempt, charged)
                .await?;
        }
        let owned = Self::fenced(&mut tx, m).await.is_ok();
        let n = sqlx::query("UPDATE activity_migration_objects SET inflight=0 WHERE migration_id=? AND ordinal=? AND attempts=? AND inflight=1")
            .bind(&m.id)
            .bind(ordinal)
            .bind(attempt)
            .execute(&mut *tx)
            .await
            .map_err(|_| Stop::Paused)?
            .rows_affected();
        if n != 1 {
            return Err(Stop::Fenced);
        }
        if owned {
            Ok(tx)
        } else {
            tx.commit().await.map_err(|_| Stop::Paused)?;
            Err(Stop::Fenced)
        }
    }
    /// Closes one attempt's liability. Nothing written: nothing charged. Written or
    /// unknown: charged at the reserved bound, never assumed to be zero.
    async fn settle(
        &self,
        c: &mut SqliteConnection,
        m: &Run,
        currency: Currency,
        ordinal: i64,
        attempt: i64,
        charged: bool,
    ) -> Step<()> {
        let (liability, tail) = ids(m, ordinal, attempt).map_err(|_| Stop::Paused)?;
        let Some(balance) = finance::liability(c, &m.project, &liability, currency)
            .await
            .map_err(|_| Stop::Paused)?
        else {
            // A zero-exposure attempt reserves nothing.
            return Ok(());
        };
        if balance.finalized {
            return Ok(());
        }
        let zero = costs(currency, 0, 0).map_err(|_| Stop::Paused)?;
        let request = FinancialRequest {
            project: m.project.clone(),
            request_id: RequestId::new(format!("activity-settle-{tail}"))
                .map_err(|_| Stop::Paused)?,
            actor: PrincipalId::new(ACTOR).map_err(|_| Stop::Paused)?,
            reason: "Activity archive migration attempt closed at its declared bound".into(),
            command: FinancialCommand::Reconcile {
                liability,
                expected_revision: balance.revision,
                settled: if charged { balance.held } else { zero },
                remaining_hold: zero,
                remaining_provisional: zero,
                state: ReconciliationState::Final,
                evidence: EvidenceRef::new(format!("activity-settle-{tail}"))
                    .map_err(|_| Stop::Paused)?,
            },
        };
        finance::apply_in(c, &request, &Exactly(&request))
            .await
            .map(|_| ())
            .map_err(|_| Stop::Paused)
    }
    /// Reads every object back from the target alone and checks the whole chain
    /// there. `true` once completion is recorded.
    async fn verify_all(
        &self,
        store: &PlanStore,
        pace: &dyn Pace,
        m: &Run,
        target: &Target,
        items: &[Item],
    ) -> Step<bool> {
        self.set_state(store, m, "verifying", None, None, pace.now())
            .await?;
        let mut missing = Vec::new();
        for (n, item) in items.iter().enumerate() {
            match store_of(target, &item.name)
                .get(&item.name, item.bytes)
                .await
            {
                Ok(Some(b)) if sha(&b) == item.sha256 => {}
                Ok(Some(_)) | Err(ActivityError::Unverified(_)) => {
                    return self
                        .block(store, m, "destination_mismatch", Some(n as i64), pace.now())
                        .await
                        .map(|_| false);
                }
                Ok(None) => missing.push(n as i64),
                Err(_) => {
                    return self
                        .pause(
                            store,
                            m,
                            "paused_retryable",
                            "verification_unavailable",
                            n as i64,
                            pace.now(),
                        )
                        .await
                        .map(|_| false);
                }
            }
        }
        if !missing.is_empty() {
            // Evidence that no longer holds is not reused.
            let mut tx = store
                .pool
                .begin_immediate()
                .await
                .map_err(|_| Stop::Paused)?;
            Self::fenced(&mut tx, m).await?;
            for n in &missing {
                sqlx::query("UPDATE activity_migration_objects SET state='pending',failure='destination_missing' WHERE migration_id=? AND ordinal=?")
                    .bind(&m.id)
                    .bind(n)
                    .execute(&mut *tx)
                    .await
                    .map_err(|_| Stop::Paused)?;
            }
            sqlx::query("UPDATE activity_migrations SET state='copying',reason='destination_missing',updated_at=? WHERE migration_id=?")
                .bind(pace.now())
                .bind(&m.id)
                .execute(&mut *tx)
                .await
                .map_err(|_| Stop::Paused)?;
            tx.commit().await.map_err(|_| Stop::Paused)?;
            return Ok(false);
        }
        let only = Target {
            objects: target.objects.clone(),
            checkpoints: target.checkpoints.clone(),
        };
        let chain = match self.chain(&only, &m.project).await {
            Ok(chain) => chain,
            Err(_) => {
                return self
                    .block(store, m, "checkpoint_unverified", None, pace.now())
                    .await
                    .map(|_| false);
            }
        };
        let signed: BTreeMap<String, &str> = chain
            .iter()
            .map(|v| {
                (
                    self.name(&m.project, v.checkpoint.number),
                    v.digest.as_str(),
                )
            })
            .collect();
        let continuous = items
            .iter()
            .filter(|i| i.name.ends_with(".checkpoint"))
            .all(|i| signed.get(&i.name) == Some(&i.sha256.as_str()));
        if !continuous {
            return self
                .block(store, m, "checkpoint_unverified", None, pace.now())
                .await
                .map(|_| false);
        }
        crash("migration-verified");
        let now = pace.now();
        let mut tx = store
            .pool
            .begin_immediate()
            .await
            .map_err(|_| Stop::Paused)?;
        Self::fenced(&mut tx, m).await?;
        sqlx::query("UPDATE activity_migrations SET state='completed_verified',reason=NULL,updated_at=? WHERE migration_id=?")
            .bind(now)
            .bind(&m.id)
            .execute(&mut *tx)
            .await
            .map_err(|_| Stop::Paused)?;
        event(
            &mut tx,
            m.project.as_str(),
            &m.id,
            "completed_verified",
            None,
            None,
            now,
        )
        .await
        .map_err(|_| Stop::Paused)?;
        tx.commit().await.map_err(|_| Stop::Paused)?;
        Ok(true)
    }
}
