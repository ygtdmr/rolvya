//! RC-06 activity archive and tamper-evident audit checkpoints (ADR 0030).
//!
//! Event rows are immutable evidence that other tables reference, so nothing is
//! moved or deleted. A host command copies redacted metadata of every new event,
//! with a digest of the complete row, into content-addressed segments, and signs
//! one hash-chained checkpoint per run. Segments and checkpoints live outside
//! SQLite; the signing key is never loaded by the web service. A local directory is
//! not an independent trust root, and is reported as such.
use super::ControllerKey;
use crate::{BeginImmediate as _, PlanStore};
use base64::{Engine, engine::general_purpose::STANDARD};
use ring::signature::{ED25519, Ed25519KeyPair, KeyPair, UnparsedPublicKey};
use rolvya_domain::ids::ProjectId;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use sqlx::{Row, SqliteConnection};
use std::{collections::BTreeMap, future::Future, pin::Pin, sync::Arc};

pub(crate) mod storage;
pub use storage::{MigrationReport, Pace, StorageRequest};

/// Events stay in the ordinary panel for this long once they are archived.
pub(crate) const ACTIVE_SECONDS: i64 = 90 * 86_400;
const ROUTINE_SECONDS: i64 = 365 * 86_400;
const CRITICAL_SECONDS: i64 = 3 * 366 * 86_400;
/// Bounds one segment, one retrieval response and one run.
const MAX_ENTRIES: usize = 2000;
const MAX_CHECKPOINTS_PER_RUN: usize = 200;
const MAX_CHECKPOINTS: u64 = 100_000;
const MAX_CHECKPOINT_BYTES: usize = 16_384;
const MAX_SEGMENT_BYTES: usize = 1_048_576;
const DOMAIN: &[u8] = b"rolvya/activity-checkpoint/v1\0";
const INITIAL: &str = "initial";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivityError {
    /// Evidence is missing, altered or does not match the trust root.
    Unverified(&'static str),
    Conflict,
    Storage,
    ResourceLimit,
    /// The provider asked to wait at least this many seconds (RC-07).
    Throttled(u32),
}
impl From<sqlx::Error> for ActivityError {
    fn from(_: sqlx::Error) -> Self {
        Self::Storage
    }
}
type Outcome<T> = Result<T, ActivityError>;
type StoreFuture<'a, T> = Pin<Box<dyn Future<Output = Outcome<T>> + Send + 'a>>;

/// Provider-neutral object storage. Nothing here can overwrite or delete.
pub trait ActivityStore: Send + Sync {
    /// Creates `name`, or succeeds without effect if it already holds `bytes`.
    fn put_new<'a>(&'a self, name: &'a str, bytes: &'a [u8]) -> StoreFuture<'a, ()>;
    fn get<'a>(&'a self, name: &'a str, limit: usize) -> StoreFuture<'a, Option<Vec<u8>>>;
    /// Whether the storage itself is independent of this host's administrator.
    fn independently_protected(&self) -> bool;
    /// The most that writing `bytes` once can be charged, as (storage, transfer) in
    /// minor units of the project's budget currency. Reads are not charged.
    fn exposure(&self, _bytes: usize) -> (i64, i64) {
        (0, 0)
    }
}

/// The target configured first. It needs no Owner choice.
pub const PRIMARY: &str = "primary";
/// One administrator-allowed storage target: segments and checkpoints.
#[derive(Clone)]
pub struct Target {
    pub(crate) objects: Arc<dyn ActivityStore>,
    pub(crate) checkpoints: Arc<dyn ActivityStore>,
}
/// Reads try each store in order. Content is checked by digest and signature,
/// so the order affects availability, never what is accepted.
struct Layered(Vec<Arc<dyn ActivityStore>>);
impl ActivityStore for Layered {
    fn put_new<'a>(&'a self, _: &'a str, _: &'a [u8]) -> StoreFuture<'a, ()> {
        Box::pin(async { Err(ActivityError::Storage) })
    }
    fn get<'a>(&'a self, name: &'a str, limit: usize) -> StoreFuture<'a, Option<Vec<u8>>> {
        Box::pin(async move {
            for store in &self.0 {
                if let Some(bytes) = store.get(name, limit).await? {
                    return Ok(Some(bytes));
                }
            }
            Ok(None)
        })
    }
    fn independently_protected(&self) -> bool {
        self.0.iter().all(|s| s.independently_protected())
    }
}
/// Where one project's archive is read from and written to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placement {
    /// New checkpoints and segments go here.
    pub write: String,
    /// The target of the last verified migration, else `primary`.
    pub home: String,
    /// Read order: home, write, every earlier write target, `primary`.
    pub read: Vec<String>,
}
pub(crate) async fn placement(c: &mut SqliteConnection, project: &ProjectId) -> Outcome<Placement> {
    let history: Vec<String> = sqlx::query_scalar(
        "SELECT target FROM activity_storage_targets WHERE project_id=? ORDER BY version DESC",
    )
    .bind(project.as_str())
    .fetch_all(&mut *c)
    .await?;
    let home: Option<String> = sqlx::query_scalar("SELECT target FROM activity_migrations WHERE project_id=? AND state='completed_verified' ORDER BY updated_at DESC,rowid DESC LIMIT 1")
        .bind(project.as_str())
        .fetch_optional(&mut *c)
        .await?;
    let write = history
        .first()
        .cloned()
        .unwrap_or_else(|| PRIMARY.to_owned());
    let home = home.unwrap_or_else(|| PRIMARY.to_owned());
    let mut read: Vec<String> = Vec::new();
    for t in [home.clone(), write.clone()]
        .into_iter()
        .chain(history)
        .chain([PRIMARY.to_owned()])
    {
        if !read.contains(&t) {
            read.push(t);
        }
    }
    Ok(Placement { write, home, read })
}
pub(crate) fn valid_target_id(id: &str) -> bool {
    (1..=32).contains(&id.len())
        && id.as_bytes()[0].is_ascii_lowercase()
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Class {
    Routine,
    Critical,
}
impl Class {
    pub(crate) fn parse(s: &str) -> Option<Self> {
        match s {
            "routine" => Some(Self::Routine),
            "critical" => Some(Self::Critical),
            _ => None,
        }
    }
    fn retention(self) -> i64 {
        match self {
            Self::Routine => ROUTINE_SECONDS,
            Self::Critical => CRITICAL_SECONDS,
        }
    }
}
/// Server policy; a worker or event content never chooses a class. Every string is
/// a fixed literal, and `row` lists columns explicitly so that a later migration
/// cannot silently change a digest.
struct Source {
    name: &'static str,
    table: &'static str,
    class: Class,
    sequence: &'static str,
    event: &'static str,
    at: &'static str,
    row: &'static str,
}
const fn source(
    name: &'static str,
    table: &'static str,
    class: Class,
    event: &'static str,
    at: &'static str,
    row: &'static str,
) -> Source {
    Source {
        name,
        table,
        class,
        sequence: "sequence",
        event,
        at,
        row,
    }
}
const SOURCES: [Source; 9] = [
    source(
        "scheduler",
        "scheduler_events",
        Class::Routine,
        "kind",
        "recorded_at",
        "sequence,project_id,request_id,kind,actor,recorded_at,payload",
    ),
    source(
        "worker",
        "worker_events",
        Class::Routine,
        "kind",
        "recorded_at",
        "sequence,project_id,attempt_id,kind,recorded_at,payload",
    ),
    Source {
        sequence: "rowid",
        ..source(
            "publication",
            "git_publication_events",
            Class::Routine,
            "kind",
            "recorded_at",
            "rowid,project_id,operation_id,revision,kind,record,hex(record_mac),recorded_at",
        )
    },
    source(
        "activation",
        "activation_events",
        Class::Critical,
        "'activated'",
        "NULL",
        "sequence,project_id,plan_id,version,fingerprint,actor,request_id",
    ),
    source(
        "finance",
        "financial_events",
        Class::Critical,
        "kind",
        "recorded_at",
        "sequence,project_id,request_id,actor,recorded_at,kind,payload,billing_evidence",
    ),
    source(
        "governance",
        "human_governance_events",
        Class::Critical,
        "event",
        "occurred_at",
        "sequence,project_id,actor,request_id,event,reference,occurred_at",
    ),
    source(
        "provider",
        "provider_security_events",
        Class::Critical,
        "kind",
        "recorded_at",
        "sequence,project_id,connection_id,request_id,kind,reason,recorded_at",
    ),
    source(
        "secret",
        "secret_events",
        Class::Critical,
        "outcome",
        "recorded_at",
        "sequence,project_id,request_id,connection_id,record_id,action,outcome,recorded_at",
    ),
    source(
        "worker_security",
        "worker_security_events",
        Class::Critical,
        "kind",
        "recorded_at",
        "sequence,project_id,attempt_id,enrollment_id,request_id,kind,recorded_at",
    ),
];

/// Redacted: no actor, reference, payload or credential. `row` commits to them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub source: String,
    pub sequence: i64,
    pub event: String,
    pub at: Option<i64>,
    pub(crate) row: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Segment {
    format: u8,
    installation: String,
    project: String,
    class: Class,
    entries: Vec<Entry>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Range {
    pub after: i64,
    pub through: i64,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Object {
    pub sha256: String,
    pub entries: usize,
    pub first_at: Option<i64>,
    pub last_at: Option<i64>,
    /// End of the minimum retention. Nothing is deleted when it passes.
    pub retain_until: i64,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Checkpoint {
    format: u8,
    installation: String,
    project: String,
    pub number: u64,
    /// `initial`, or the restore that this database went through.
    pub epoch: String,
    previous: Option<String>,
    pub created_at: i64,
    ranges: BTreeMap<String, Range>,
    pub objects: BTreeMap<Class, Object>,
    key: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Signed {
    checkpoint: Checkpoint,
    signature: String,
}
#[derive(Debug, Clone)]
pub struct Verified {
    pub checkpoint: Checkpoint,
    digest: String,
    size: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Problem {
    pub checkpoint: Option<u64>,
    pub reason: &'static str,
}
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectReport {
    pub project: String,
    pub checkpoints: usize,
    pub entries: usize,
    /// Events newer than the last checkpoint. Not yet protected, not a problem.
    pub uncovered: usize,
    pub problems: Vec<Problem>,
}

/// The private half. Held only by the host command that creates checkpoints.
pub struct ActivitySigner(Ed25519KeyPair);
impl ActivitySigner {
    pub fn from_seed(seed: &[u8]) -> Outcome<Self> {
        if seed.len() != 32 || seed.iter().all(|b| *b == 0) {
            return Err(ActivityError::Unverified("signing key"));
        }
        Ed25519KeyPair::from_seed_unchecked(seed)
            .map(Self)
            .map_err(|_| ActivityError::Unverified("signing key"))
    }
    pub fn public(&self) -> Vec<u8> {
        self.0.public_key().as_ref().to_vec()
    }
}

pub struct ActivityArchive {
    targets: BTreeMap<String, Target>,
    public: Vec<u8>,
    installation: String,
}
fn sha(bytes: &[u8]) -> String {
    super::operations::hex(&Sha256::digest(bytes))
}
fn encode<T: Serialize>(v: &T) -> Outcome<Vec<u8>> {
    serde_json::to_vec(v).map_err(|_| ActivityError::Storage)
}
fn unverified<E>(reason: &'static str) -> impl Fn(E) -> ActivityError {
    move |_| ActivityError::Unverified(reason)
}
async fn epoch(c: &mut SqliteConnection) -> Outcome<String> {
    Ok(sqlx::query_scalar(
        "SELECT restore_id FROM controller_restore_holds ORDER BY recorded_at DESC,rowid DESC LIMIT 1",
    )
    .fetch_optional(c)
    .await?
    .unwrap_or_else(|| INITIAL.to_owned()))
}
/// Rows of one source in `(after, through]`, oldest first.
async fn rows(
    c: &mut SqliteConnection,
    s: &Source,
    project: &str,
    range: Range,
    limit: usize,
) -> Outcome<Vec<Entry>> {
    let query = format!(
        "SELECT {seq},{event},{at},json_array({row}) FROM {table} WHERE project_id=? AND {seq}>? AND {seq}<=? ORDER BY {seq} LIMIT ?",
        seq = s.sequence,
        event = s.event,
        at = s.at,
        row = s.row,
        table = s.table
    );
    let limit = i64::try_from(limit).map_err(|_| ActivityError::ResourceLimit)?;
    sqlx::query(sqlx::AssertSqlSafe(query.as_str()))
        .bind(project)
        .bind(range.after)
        .bind(range.through)
        .bind(limit)
        .fetch_all(c)
        .await?
        .iter()
        .map(|r| {
            Ok(Entry {
                source: s.name.to_owned(),
                sequence: r.try_get(0)?,
                event: r.try_get(1)?,
                at: r.try_get(2)?,
                row: sha(r.try_get::<String, _>(3)?.as_bytes()),
            })
        })
        .collect()
}
/// How far one project's events are archived, per source, in the current epoch.
/// Used only to hide old archived events from the ordinary panel.
pub(crate) async fn covered(
    c: &mut SqliteConnection,
    project: &ProjectId,
    source: &str,
) -> Outcome<i64> {
    let epoch = epoch(c).await?;
    Ok(sqlx::query_scalar("SELECT json_extract(coverage,'$.'||?) FROM activity_checkpoints WHERE project_id=? AND epoch=? ORDER BY number DESC LIMIT 1")
        .bind(source)
        .bind(project.as_str())
        .bind(epoch)
        .fetch_optional(c)
        .await?
        .flatten()
        .unwrap_or(0))
}

impl ActivityArchive {
    pub fn new(
        objects: Arc<dyn ActivityStore>,
        checkpoints: Arc<dyn ActivityStore>,
        public: Vec<u8>,
        key: &ControllerKey,
    ) -> Self {
        Self {
            targets: BTreeMap::from([(
                PRIMARY.to_owned(),
                Target {
                    objects,
                    checkpoints,
                },
            )]),
            public,
            installation: key.coding_installation(),
        }
    }
    /// An additional administrator-allowed target (RC-07).
    pub fn with_target(
        mut self,
        id: &str,
        objects: Arc<dyn ActivityStore>,
        checkpoints: Arc<dyn ActivityStore>,
    ) -> Outcome<Self> {
        if !valid_target_id(id) || self.targets.contains_key(id) {
            return Err(ActivityError::Conflict);
        }
        self.targets.insert(
            id.to_owned(),
            Target {
                objects,
                checkpoints,
            },
        );
        Ok(self)
    }
    /// The administrator allowlist.
    pub fn target_ids(&self) -> impl Iterator<Item = &str> {
        self.targets.keys().map(String::as_str)
    }
    pub(crate) fn target(&self, id: &str) -> Option<&Target> {
        self.targets.get(id)
    }
    pub fn independently_protected(&self) -> bool {
        self.targets
            .values()
            .all(|t| t.objects.independently_protected() && t.checkpoints.independently_protected())
    }
    pub fn target_protected(&self, id: &str) -> bool {
        self.targets.get(id).is_some_and(|t| {
            t.objects.independently_protected() && t.checkpoints.independently_protected()
        })
    }
    /// Reads every allowed target of the placement, in order, except `skip`.
    /// A target that is no longer allowed is not read; what only it held is then
    /// reported missing.
    pub(crate) fn reader(&self, p: &Placement, skip: Option<&str>) -> Target {
        let stores: Vec<&Target> = p
            .read
            .iter()
            .filter(|t| Some(t.as_str()) != skip)
            .filter_map(|t| self.targets.get(t))
            .collect();
        Target {
            objects: Arc::new(Layered(stores.iter().map(|t| t.objects.clone()).collect())),
            checkpoints: Arc::new(Layered(
                stores.iter().map(|t| t.checkpoints.clone()).collect(),
            )),
        }
    }
    async fn view(&self, store: &PlanStore, project: &ProjectId) -> Outcome<(Placement, Target)> {
        let mut read = store.pool.begin().await?;
        let p = placement(&mut read, project).await?;
        read.commit().await?;
        if !self.targets.contains_key(&p.home) {
            return Err(ActivityError::Unverified("target_not_allowed"));
        }
        let reader = self.reader(&p, None);
        Ok((p, reader))
    }

    fn name(&self, project: &ProjectId, number: u64) -> String {
        let chain = sha(format!("{}\0{}", self.installation, project.as_str()).as_bytes());
        format!("{}-{number:010}.checkpoint", &chain[..40])
    }
    fn signed_bytes(checkpoint: &Checkpoint) -> Outcome<Vec<u8>> {
        let mut bytes = DOMAIN.to_vec();
        bytes.extend(encode(checkpoint)?);
        Ok(bytes)
    }
    /// The whole chain, with every signature, link and identity checked.
    pub(crate) async fn chain(
        &self,
        t: &Target,
        project: &ProjectId,
    ) -> Result<Vec<Verified>, (u64, ActivityError)> {
        let mut out: Vec<Verified> = Vec::new();
        for number in 1..=MAX_CHECKPOINTS {
            let at = |e| (number, e);
            let Some(bytes) = t
                .checkpoints
                .get(&self.name(project, number), MAX_CHECKPOINT_BYTES)
                .await
                .map_err(at)?
            else {
                return Ok(out);
            };
            let signed: Signed = serde_json::from_slice(&bytes)
                .map_err(unverified("checkpoint_invalid"))
                .map_err(at)?;
            let signature = STANDARD
                .decode(&signed.signature)
                .map_err(unverified("checkpoint_signature"))
                .map_err(at)?;
            UnparsedPublicKey::new(&ED25519, &self.public)
                .verify(
                    &Self::signed_bytes(&signed.checkpoint).map_err(at)?,
                    &signature,
                )
                .map_err(unverified("checkpoint_signature"))
                .map_err(at)?;
            let c = signed.checkpoint;
            let last = out.last();
            let continued = last.filter(|l| l.checkpoint.epoch == c.epoch);
            let contiguous = SOURCES.iter().all(|s| {
                let from = continued.map_or(0, |l| {
                    l.checkpoint.ranges.get(s.name).map_or(0, |r| r.through)
                });
                c.ranges
                    .get(s.name)
                    .is_some_and(|r| r.after == from && r.through >= r.after)
            });
            if c.format != 1
                || c.installation != self.installation
                || c.project != project.as_str()
                || c.number != number
                || c.previous.as_ref() != last.map(|l| &l.digest)
                || c.ranges.len() != SOURCES.len()
                || !contiguous
            {
                return Err(at(ActivityError::Unverified("checkpoint_chain")));
            }
            out.push(Verified {
                checkpoint: c,
                digest: sha(&bytes),
                size: bytes.len(),
            });
        }
        Err((MAX_CHECKPOINTS, ActivityError::ResourceLimit))
    }
    async fn segment(
        &self,
        t: &Target,
        project: &ProjectId,
        class: Class,
        object: &Object,
    ) -> Outcome<Vec<Entry>> {
        self.segment_sized(t, project, class, object)
            .await
            .map(|(e, _)| e)
    }
    async fn segment_sized(
        &self,
        t: &Target,
        project: &ProjectId,
        class: Class,
        object: &Object,
    ) -> Outcome<(Vec<Entry>, usize)> {
        let bytes = t
            .objects
            .get(&format!("{}.segment", object.sha256), MAX_SEGMENT_BYTES)
            .await?
            .ok_or(ActivityError::Unverified("segment_missing"))?;
        if sha(&bytes) != object.sha256 {
            return Err(ActivityError::Unverified("segment_altered"));
        }
        let s: Segment = serde_json::from_slice(&bytes).map_err(unverified("segment_altered"))?;
        if s.format != 1
            || s.installation != self.installation
            || s.project != project.as_str()
            || s.class != class
            || s.entries.len() != object.entries
        {
            return Err(ActivityError::Unverified("segment_scope"));
        }
        Ok((s.entries, bytes.len()))
    }
    /// Every archived entry of a checkpoint, in source order.
    async fn entries(
        &self,
        t: &Target,
        project: &ProjectId,
        c: &Checkpoint,
    ) -> Outcome<Vec<Entry>> {
        let mut out = Vec::new();
        for (class, object) in &c.objects {
            out.extend(self.segment(t, project, *class, object).await?);
        }
        Ok(out)
    }
    /// The database still holds exactly the archived rows.
    async fn matches(
        conn: &mut SqliteConnection,
        project: &ProjectId,
        c: &Checkpoint,
        archived: &[Entry],
    ) -> Outcome<()> {
        let mut total = 0;
        for s in &SOURCES {
            let range = *c
                .ranges
                .get(s.name)
                .ok_or(ActivityError::Unverified("checkpoint_chain"))?;
            let stored = rows(conn, s, project.as_str(), range, MAX_ENTRIES + 1).await?;
            let expected: Vec<_> = archived.iter().filter(|e| e.source == s.name).collect();
            if stored.len() != expected.len() {
                return Err(ActivityError::Unverified("rows_missing_or_added"));
            }
            if stored.iter().zip(expected).any(|(a, b)| a != b) {
                return Err(ActivityError::Unverified("rows_altered"));
            }
            total += stored.len();
        }
        if total != archived.len() {
            return Err(ActivityError::Unverified("segment_scope"));
        }
        Ok(())
    }
    async fn known(
        c: &mut SqliteConnection,
        project: &ProjectId,
    ) -> Outcome<BTreeMap<u64, String>> {
        sqlx::query("SELECT number,digest FROM activity_checkpoints WHERE project_id=?")
            .bind(project.as_str())
            .fetch_all(c)
            .await?
            .iter()
            .map(|r| Ok((r.try_get::<i64, _>(0)? as u64, r.try_get(1)?)))
            .collect()
    }
    /// Every checkpoint that the database recorded is still in the signed chain.
    fn remembered(
        chain: &[Verified],
        known: &BTreeMap<u64, String>,
    ) -> Result<(), (u64, ActivityError)> {
        for (number, digest) in known {
            let stored = usize::try_from(*number)
                .ok()
                .and_then(|n| chain.get(n.checked_sub(1)?));
            match stored {
                None => return Err((*number, ActivityError::Unverified("checkpoint_missing"))),
                Some(v) if v.digest != *digest => {
                    return Err((*number, ActivityError::Unverified("checkpoint_replaced")));
                }
                Some(_) => {}
            }
        }
        Ok(())
    }
    async fn record(conn: &mut SqliteConnection, project: &ProjectId, v: &Verified) -> Outcome<()> {
        let coverage: BTreeMap<_, _> = v
            .checkpoint
            .ranges
            .iter()
            .map(|(k, r)| (k, r.through))
            .collect();
        let number =
            i64::try_from(v.checkpoint.number).map_err(|_| ActivityError::ResourceLimit)?;
        sqlx::query("INSERT INTO activity_checkpoints VALUES(?,?,?,?,?,?)")
            .bind(project.as_str())
            .bind(number)
            .bind(&v.checkpoint.epoch)
            .bind(&v.digest)
            .bind(String::from_utf8(encode(&coverage)?).map_err(|_| ActivityError::Storage)?)
            .bind(v.checkpoint.created_at)
            .execute(conn)
            .await?;
        Ok(())
    }
    /// Records a checkpoint only if it is still true of the database and still
    /// extends what the database knows.
    async fn adopt(
        &self,
        t: &Target,
        store: &PlanStore,
        project: &ProjectId,
        v: &Verified,
    ) -> Outcome<()> {
        let archived = self.entries(t, project, &v.checkpoint).await?;
        let mut tx = store.pool.begin_immediate().await?;
        if epoch(&mut tx).await? != v.checkpoint.epoch {
            return Err(ActivityError::Conflict);
        }
        Self::matches(&mut tx, project, &v.checkpoint, &archived).await?;
        Self::record(&mut tx, project, v).await?;
        tx.commit().await?;
        Ok(())
    }
    /// Archives and signs every event that no checkpoint covers yet. Requires an
    /// exclusive lock held by the caller. A crash leaves either the old state or a
    /// complete signed checkpoint, which the next run records.
    pub async fn archive(
        &self,
        store: &PlanStore,
        project: &ProjectId,
        signer: &ActivitySigner,
        now: i64,
    ) -> Outcome<usize> {
        if signer.public() != self.public {
            return Err(ActivityError::Unverified("signing key"));
        }
        let (p, reader) = self.view(store, project).await?;
        let write = self
            .targets
            .get(&p.write)
            .ok_or(ActivityError::Unverified("target_not_allowed"))?;
        for created in 0..MAX_CHECKPOINTS_PER_RUN {
            let chain = self.chain(&reader, project).await.map_err(|(_, e)| e)?;
            let mut read = store.pool.begin().await?;
            let current = epoch(&mut read).await?;
            let known = Self::known(&mut read, project).await?;
            read.commit().await?;
            Self::remembered(&chain, &known).map_err(|(_, e)| e)?;
            for v in &chain {
                if known.contains_key(&v.checkpoint.number) {
                    continue;
                }
                if v.checkpoint.epoch == current {
                    // A run that ended before recording its checkpoint.
                    self.adopt(&reader, store, project, v).await?;
                } else if current == INITIAL {
                    return Err(ActivityError::Unverified("checkpoint_ahead"));
                }
                // Otherwise: history from before the restore of this database.
            }
            let last = chain.last();
            let from = |name: &str| {
                last.filter(|l| l.checkpoint.epoch == current)
                    .and_then(|l| l.checkpoint.ranges.get(name))
                    .map_or(0, |r| r.through)
            };
            let mut read = store.pool.begin().await?;
            let mut ranges = BTreeMap::new();
            let mut classes: BTreeMap<Class, Vec<Entry>> = BTreeMap::new();
            let mut room = MAX_ENTRIES;
            for s in &SOURCES {
                let after = from(s.name);
                let open = Range {
                    after,
                    through: i64::MAX,
                };
                let found = rows(&mut read, s, project.as_str(), open, room).await?;
                room -= found.len();
                let through = found.last().map_or(after, |e| e.sequence);
                ranges.insert(s.name.to_owned(), Range { after, through });
                if !found.is_empty() {
                    classes.entry(s.class).or_default().extend(found);
                }
            }
            read.commit().await?;
            if classes.is_empty() {
                return Ok(created);
            }
            let mut objects = BTreeMap::new();
            for (class, entries) in classes {
                let times = || entries.iter().filter_map(|e| e.at);
                let last_at = times().max();
                // An event without a recorded time is kept from the archive time on.
                let untimed = entries.iter().any(|e| e.at.is_none()).then_some(now);
                let object = Object {
                    sha256: String::new(),
                    entries: entries.len(),
                    first_at: times().min(),
                    last_at,
                    retain_until: last_at
                        .max(untimed)
                        .unwrap_or(now)
                        .saturating_add(class.retention()),
                };
                let bytes = encode(&Segment {
                    format: 1,
                    installation: self.installation.clone(),
                    project: project.as_str().to_owned(),
                    class,
                    entries,
                })?;
                if bytes.len() > MAX_SEGMENT_BYTES {
                    return Err(ActivityError::ResourceLimit);
                }
                let sha256 = sha(&bytes);
                write
                    .objects
                    .put_new(&format!("{sha256}.segment"), &bytes)
                    .await?;
                objects.insert(class, Object { sha256, ..object });
            }
            crash("activity-segments");
            let checkpoint = Checkpoint {
                format: 1,
                installation: self.installation.clone(),
                project: project.as_str().to_owned(),
                number: last.map_or(1, |l| l.checkpoint.number + 1),
                epoch: current,
                previous: last.map(|l| l.digest.clone()),
                created_at: now,
                ranges,
                objects,
                key: sha(&self.public),
            };
            let signature =
                STANDARD.encode(signer.0.sign(&Self::signed_bytes(&checkpoint)?).as_ref());
            let number = checkpoint.number;
            let bytes = encode(&Signed {
                checkpoint: checkpoint.clone(),
                signature,
            })?;
            if bytes.len() > MAX_CHECKPOINT_BYTES {
                return Err(ActivityError::ResourceLimit);
            }
            write
                .checkpoints
                .put_new(&self.name(project, number), &bytes)
                .await?;
            crash("activity-checkpoint");
            self.adopt(
                &reader,
                store,
                project,
                &Verified {
                    checkpoint,
                    digest: sha(&bytes),
                    size: bytes.len(),
                },
            )
            .await?;
            crash("activity-recorded");
        }
        Err(ActivityError::ResourceLimit)
    }
    /// Complete verification of one project. Problems are reported, never repaired.
    pub async fn verify(&self, store: &PlanStore, project: &ProjectId) -> Outcome<ProjectReport> {
        let mut report = ProjectReport {
            project: project.as_str().to_owned(),
            checkpoints: 0,
            entries: 0,
            uncovered: 0,
            problems: Vec::new(),
        };
        let mut note = |checkpoint: Option<u64>, e: ActivityError| match e {
            ActivityError::Unverified(reason) => {
                report.problems.push(Problem { checkpoint, reason });
                Ok(())
            }
            e => Err(e),
        };
        let reader = match self.view(store, project).await {
            Ok((_, reader)) => reader,
            Err(e) => {
                note(None, e)?;
                return Ok(report);
            }
        };
        let chain = match self.chain(&reader, project).await {
            Ok(chain) => chain,
            Err((n, e)) => {
                note(Some(n), e)?;
                return Ok(report);
            }
        };
        let mut read = store.pool.begin().await?;
        let current = epoch(&mut read).await?;
        let known = Self::known(&mut read, project).await?;
        if let Err((n, e)) = Self::remembered(&chain, &known) {
            note(Some(n), e)?;
        }
        let mut entries = 0;
        for v in &chain {
            let c = &v.checkpoint;
            if !known.contains_key(&c.number) && current == INITIAL {
                note(
                    Some(c.number),
                    ActivityError::Unverified("checkpoint_not_recorded"),
                )?;
            }
            match self.entries(&reader, project, c).await {
                Ok(archived) => {
                    entries += archived.len();
                    // Rows from before a restore are no longer in this database.
                    if c.epoch == current
                        && let Err(e) = Self::matches(&mut read, project, c, &archived).await
                    {
                        note(Some(c.number), e)?;
                    }
                }
                Err(e) => note(Some(c.number), e)?,
            }
        }
        let mut uncovered = 0;
        for s in &SOURCES {
            let after = chain
                .last()
                .filter(|l| l.checkpoint.epoch == current)
                .and_then(|l| l.checkpoint.ranges.get(s.name))
                .map_or(0, |r| r.through);
            let open = Range {
                after,
                through: i64::MAX,
            };
            uncovered += rows(&mut read, s, project.as_str(), open, MAX_ENTRIES)
                .await?
                .len();
        }
        read.commit().await?;
        report.checkpoints = chain.len();
        report.entries = entries;
        report.uncovered = uncovered;
        Ok(report)
    }
    /// The verified chain, for an authorized reader.
    pub async fn list(&self, store: &PlanStore, project: &ProjectId) -> Outcome<Vec<Verified>> {
        let (_, reader) = self.view(store, project).await?;
        self.list_in(&reader, store, project).await
    }
    async fn list_in(
        &self,
        reader: &Target,
        store: &PlanStore,
        project: &ProjectId,
    ) -> Outcome<Vec<Verified>> {
        let chain = self.chain(reader, project).await.map_err(|(_, e)| e)?;
        let mut read = store.pool.begin().await?;
        let known = Self::known(&mut read, project).await?;
        read.commit().await?;
        Self::remembered(&chain, &known).map_err(|(_, e)| e)?;
        Ok(chain)
    }
    /// One archived segment, only if its chain, object and database rows verify.
    pub async fn read(
        &self,
        store: &PlanStore,
        project: &ProjectId,
        number: u64,
        class: Class,
    ) -> Outcome<Option<Vec<Entry>>> {
        let (_, reader) = self.view(store, project).await?;
        let chain = self.list_in(&reader, store, project).await?;
        let Some(c) = chain
            .iter()
            .map(|v| &v.checkpoint)
            .find(|c| c.number == number)
        else {
            return Ok(None);
        };
        let archived = self.entries(&reader, project, c).await?;
        let mut read = store.pool.begin().await?;
        if epoch(&mut read).await? == c.epoch {
            Self::matches(&mut read, project, c, &archived).await?;
        }
        read.commit().await?;
        Ok(c.objects.contains_key(&class).then(|| {
            let of = |e: &Entry| {
                SOURCES
                    .iter()
                    .any(|s| s.name == e.source && s.class == class)
            };
            archived.into_iter().filter(of).collect()
        }))
    }
}
#[cfg(test)]
fn crash(stage: &str) {
    super::operations::tests::checkpoint(stage);
}
#[cfg(not(test))]
fn crash(_: &str) {}

#[cfg(test)]
pub(in crate::controller_keys) mod fixture {
    use super::*;
    use std::sync::Mutex;
    pub(in crate::controller_keys) type Gate = (tokio::sync::Notify, tokio::sync::Notify);
    /// A distinct provider without directories, write-once, under the same contract.
    #[derive(Default)]
    pub(in crate::controller_keys) struct MemoryStore(
        pub(in crate::controller_keys) Mutex<BTreeMap<String, Vec<u8>>>,
        /// Holds every read until released: (entered, release).
        pub(in crate::controller_keys) Mutex<Option<Arc<Gate>>>,
    );
    impl ActivityStore for MemoryStore {
        fn put_new<'a>(
            &'a self,
            name: &'a str,
            bytes: &'a [u8],
        ) -> Pin<Box<dyn Future<Output = Result<(), ActivityError>> + Send + 'a>> {
            Box::pin(async move {
                let mut m = self.0.lock().unwrap();
                match m.get(name) {
                    Some(old) if old == bytes => Ok(()),
                    Some(_) => Err(ActivityError::Conflict),
                    None => {
                        m.insert(name.to_owned(), bytes.to_vec());
                        Ok(())
                    }
                }
            })
        }
        fn get<'a>(
            &'a self,
            name: &'a str,
            limit: usize,
        ) -> Pin<Box<dyn Future<Output = Result<Option<Vec<u8>>, ActivityError>> + Send + 'a>>
        {
            Box::pin(async move {
                let gate = self.1.lock().unwrap().clone();
                if let Some(gate) = gate {
                    gate.0.notify_one();
                    gate.1.notified().await;
                }
                let found = self.0.lock().unwrap().get(name).cloned();
                if found.as_ref().is_some_and(|b| b.len() > limit) {
                    return Err(ActivityError::Unverified("object_oversized"));
                }
                Ok(found)
            })
        }
        fn independently_protected(&self) -> bool {
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{fixture::MemoryStore, *};
    const PROJECT: &str = "project-a";

    fn archive(signer: &ActivitySigner) -> (ActivityArchive, Arc<MemoryStore>, Arc<MemoryStore>) {
        let (objects, checkpoints) = (
            Arc::new(MemoryStore::default()),
            Arc::new(MemoryStore::default()),
        );
        let archive = ActivityArchive {
            targets: BTreeMap::from([(
                PRIMARY.to_owned(),
                Target {
                    objects: objects.clone(),
                    checkpoints: checkpoints.clone(),
                },
            )]),
            public: signer.public(),
            installation: "installation".into(),
        };
        (archive, objects, checkpoints)
    }
    fn checkpoint(number: u64, previous: Option<String>, after: i64, through: i64) -> Checkpoint {
        Checkpoint {
            format: 1,
            installation: "installation".into(),
            project: PROJECT.into(),
            number,
            epoch: INITIAL.into(),
            previous,
            created_at: 0,
            ranges: SOURCES
                .iter()
                .map(|s| (s.name.to_owned(), Range { after, through }))
                .collect(),
            objects: BTreeMap::new(),
            key: "k".into(),
        }
    }
    /// Correctly signed, whatever it says.
    async fn publish(
        a: &ActivityArchive,
        signer: &ActivitySigner,
        name: u64,
        c: &Checkpoint,
    ) -> String {
        let signature = STANDARD.encode(
            signer
                .0
                .sign(&ActivityArchive::signed_bytes(c).unwrap())
                .as_ref(),
        );
        let bytes = encode(&Signed {
            checkpoint: c.clone(),
            signature,
        })
        .unwrap();
        let project = ProjectId::new(PROJECT).unwrap();
        a.targets[PRIMARY]
            .checkpoints
            .put_new(&a.name(&project, name), &bytes)
            .await
            .unwrap();
        sha(&bytes)
    }
    /// A signature alone proves nothing about order, scope or coverage.
    #[tokio::test]
    async fn a_correctly_signed_checkpoint_must_still_continue_its_own_chain() {
        let signer = ActivitySigner::from_seed(&[3; 32]).unwrap();
        let project = ProjectId::new(PROJECT).unwrap();
        type Change = fn(&mut Checkpoint);
        let cases: [(Change, bool); 12] = [
            (|_| {}, true),
            (|c| c.previous = None, false),
            (|c| c.previous = Some("0".repeat(64)), false),
            (|c| c.number = 3, false),
            (|c| c.project = "project-b".into(), false),
            (|c| c.installation = "other".into(), false),
            (|c| c.format = 2, false),
            // A hole, an overlap, a reversed range, and a forgotten or extra source.
            (|c| c.ranges.get_mut("finance").unwrap().after = 6, false),
            (|c| c.ranges.get_mut("finance").unwrap().after = 4, false),
            (|c| c.ranges.get_mut("finance").unwrap().through = 4, false),
            (
                |c| {
                    c.ranges.remove("finance");
                },
                false,
            ),
            (
                |c| {
                    c.ranges.insert(
                        "x".into(),
                        Range {
                            after: 0,
                            through: 0,
                        },
                    );
                },
                false,
            ),
        ];
        for (n, (change, accepted)) in cases.into_iter().enumerate() {
            let (a, _, _) = archive(&signer);
            let first = publish(&a, &signer, 1, &checkpoint(1, None, 0, 5)).await;
            let mut second = checkpoint(2, Some(first), 5, 9);
            change(&mut second);
            publish(&a, &signer, 2, &second).await;
            let chain = a.chain(&a.targets[PRIMARY], &project).await;
            assert_eq!(chain.is_ok(), accepted, "{n}");
            if let Err((number, e)) = chain {
                assert_eq!(
                    (number, e),
                    (2, ActivityError::Unverified("checkpoint_chain"))
                );
            }
        }
    }
    /// A stored segment is accepted only for the exact scope it was signed for.
    #[tokio::test]
    async fn a_segment_of_another_scope_is_refused() {
        let signer = ActivitySigner::from_seed(&[3; 32]).unwrap();
        let project = ProjectId::new(PROJECT).unwrap();
        let (a, objects, _) = archive(&signer);
        let segment = Segment {
            format: 1,
            installation: "installation".into(),
            project: PROJECT.into(),
            class: Class::Routine,
            entries: vec![],
        };
        type Change = fn(&mut Segment);
        let cases: [(Change, bool); 5] = [
            (|_| {}, true),
            (|s| s.project = "project-b".into(), false),
            (|s| s.installation = "other".into(), false),
            (|s| s.class = Class::Critical, false),
            (|s| s.format = 2, false),
        ];
        for (n, (change, accepted)) in cases.into_iter().enumerate() {
            let mut s = segment.clone();
            change(&mut s);
            let bytes = encode(&s).unwrap();
            let object = |entries| Object {
                sha256: sha(&bytes),
                entries,
                first_at: None,
                last_at: None,
                retain_until: 0,
            };
            objects
                .put_new(&format!("{}.segment", sha(&bytes)), &bytes)
                .await
                .unwrap();
            let t = &a.targets[PRIMARY];
            let read = a.segment(t, &project, Class::Routine, &object(0)).await;
            assert_eq!(read.is_ok(), accepted, "{n}");
            assert!(
                a.segment(t, &project, Class::Routine, &object(1))
                    .await
                    .is_err()
            );
        }
    }
}
