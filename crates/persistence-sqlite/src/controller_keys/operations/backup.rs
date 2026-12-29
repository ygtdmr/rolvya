use super::files::{MAX_BACKUP_BYTES, PrivateDirectory};
use super::*;
use crate::BeginImmediate as _;
use chacha20poly1305::{
    KeyInit, XChaCha20Poly1305, XNonce,
    aead::{Aead, Payload},
};
use sqlx::{Column, ConnectOptions, Connection, TypeInfo, ValueRef};
use std::{future::Future, io::Read, pin::Pin};

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BackupClass {
    Frequent,
    Daily,
}
impl BackupClass {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Frequent => "frequent",
            Self::Daily => "daily",
        }
    }
}
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TableInventory {
    pub name: String,
    pub rows: u64,
    pub sha256: String,
}
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct BackupManifest {
    pub version: u32,
    pub id: String,
    pub installation: String,
    pub key_id: String,
    pub key_version: u64,
    pub schema: i64,
    pub created_at: i64,
    pub class: BackupClass,
    pub database_bytes: u64,
    pub database_sha256: String,
    pub tables: Vec<TableInventory>,
    pub external_artifact_bytes_included: bool,
}
#[derive(Serialize, Deserialize)]
pub struct BackupReceipt {
    pub id: String,
    pub envelope_sha256: String,
    pub destination: String,
    pub local_filesystem_only: bool,
}
type DestinationFuture<'a, T> =
    Pin<Box<dyn Future<Output = Result<T, OperationError>> + Send + 'a>>;
/// Trusted storage adapter, not a claim that a local destination is off-host.
/// Success is independently read back and authenticated before SQLite records verification.
pub trait BackupDestination: Send + Sync {
    fn identity(&self) -> String;
    /// Stores everything `content` yields under a new name. Nothing may remain under that
    /// name if reading fails.
    fn put<'a>(
        &'a self,
        id: &'a str,
        content: &'a mut (dyn Read + Send),
    ) -> DestinationFuture<'a, ()>;
    fn get<'a>(&'a self, id: &'a str) -> DestinationFuture<'a, Box<dyn Read + Send>>;
    fn delete<'a>(&'a self, id: &'a str) -> DestinationFuture<'a, ()>;
    fn local_filesystem_only(&self) -> bool;
}
pub struct FilesystemDestination {
    directory: PrivateDirectory,
}
impl FilesystemDestination {
    pub fn open(path: &Path) -> Result<Self, OperationError> {
        Ok(Self {
            directory: PrivateDirectory::open(path)?,
        })
    }
    pub(super) fn file(&self, id: &str) -> Result<std::fs::File, OperationError> {
        self.directory
            .open_file(&filename(id)?, envelope::MAX_ENVELOPE)
    }
}
fn filename(id: &str) -> Result<String, OperationError> {
    if !config::digest(id) {
        return Err(OperationError::Integrity);
    }
    Ok(format!("{id}.rvbackup"))
}
impl BackupDestination for FilesystemDestination {
    fn identity(&self) -> String {
        hex(&Sha256::digest(
            self.directory.path.as_os_str().as_encoded_bytes(),
        ))
    }
    fn put<'a>(
        &'a self,
        id: &'a str,
        content: &'a mut (dyn Read + Send),
    ) -> DestinationFuture<'a, ()> {
        Box::pin(async move { self.directory.publish_from(&filename(id)?, content) })
    }
    fn get<'a>(&'a self, id: &'a str) -> DestinationFuture<'a, Box<dyn Read + Send>> {
        Box::pin(async move { Ok(Box::new(self.file(id)?) as Box<dyn Read + Send>) })
    }
    fn delete<'a>(&'a self, id: &'a str) -> DestinationFuture<'a, ()> {
        Box::pin(async move { self.directory.remove(&filename(id)?) })
    }
    fn local_filesystem_only(&self) -> bool {
        true
    }
}
pub(super) struct BackupKey(Zeroizing<[u8; 32]>);
impl BackupKey {
    pub(super) fn load(path: &Path) -> Result<Self, OperationError> {
        Self::from_bytes(&files::private_file(path, 32)?)
    }
    pub(super) fn from_bytes(bytes: &[u8]) -> Result<Self, OperationError> {
        if bytes.len() != 32 || bytes.iter().all(|b| *b == 0) {
            return Err(OperationError::Unauthorized);
        }
        let mut key = Zeroizing::new([0; 32]);
        key.copy_from_slice(bytes);
        Ok(Self(key))
    }
    pub(super) fn material(&self) -> &[u8] {
        &self.0[..]
    }
}
// One small message, such as an emergency kit. Backups use `envelope`.
// Fixed domain, random nonce, authenticated lengths/version. No configurable KDF/cipher.
pub(super) fn seal(
    key: &BackupKey,
    domain: &[u8],
    plain: &[u8],
) -> Result<Zeroizing<Vec<u8>>, OperationError> {
    if plain.len() > MAX_BACKUP_BYTES + 131072 {
        return Err(OperationError::ResourceLimit);
    }
    let mut nonce = [0; 24];
    getrandom::fill(&mut nonce).map_err(|_| OperationError::Unavailable)?;
    let cipher =
        XChaCha20Poly1305::new_from_slice(&key.0[..]).map_err(|_| OperationError::Integrity)?;
    let encrypted = cipher
        .encrypt(
            (&nonce).into(),
            Payload {
                msg: plain,
                aad: domain,
            },
        )
        .map_err(|_| OperationError::Integrity)?;
    let mut bytes = Zeroizing::new(b"ROLVYAOP1".to_vec());
    bytes.extend(nonce);
    bytes.extend(encrypted);
    Ok(bytes)
}
pub(super) fn unseal(
    key: &BackupKey,
    domain: &[u8],
    bytes: &[u8],
) -> Result<Zeroizing<Vec<u8>>, OperationError> {
    if bytes.len() < 49 || bytes.len() > MAX_BACKUP_BYTES + 131072 || &bytes[..9] != b"ROLVYAOP1" {
        return Err(OperationError::Integrity);
    }
    let cipher =
        XChaCha20Poly1305::new_from_slice(&key.0[..]).map_err(|_| OperationError::Integrity)?;
    cipher
        .decrypt(
            <&XNonce>::try_from(&bytes[9..33]).map_err(|_| OperationError::Integrity)?,
            Payload {
                msg: &bytes[33..],
                aad: domain,
            },
        )
        .map(Zeroizing::new)
        .map_err(|_| OperationError::Integrity)
}
/// Reads one stored point completely and authenticates it. Nothing is kept of the database.
pub(super) async fn verified(
    destination: &impl BackupDestination,
    key: &BackupKey,
    id: &str,
) -> Result<envelope::Opened, OperationError> {
    envelope::open(key, destination.get(id).await?, &mut std::io::sink())
}
/// The newest recovery point may be this old, here and outside the host.
pub(super) const FREQUENT_SECONDS: i64 = 900;
/// `serve` looks once a minute, and once a minute for copies outside the host. Starting two
/// minutes early keeps both inside [`FREQUENT_SECONDS`].
const FREQUENT_INTERVAL_SECONDS: i64 = FREQUENT_SECONDS - 120;
const DAY_SECONDS: i64 = 86400;
const HOUR_SECONDS: i64 = 3600;
/// Tables that change without any change worth a new recovery point: the control loop's
/// liveness and the record of the backups themselves. Operation events are compared by kind.
const BACKUP_BOOKKEEPING: [&str; 5] = [
    "controller_runtime_heartbeat",
    "controller_backup_points",
    "controller_backup_check",
    "controller_backup_copies",
    "controller_operation_events",
];
/// The newest recorded point of any class at this destination.
async fn newest_point(
    store: &PlanStore,
    destination: &impl BackupDestination,
) -> Result<Option<sqlx::sqlite::SqliteRow>, OperationError> {
    Ok(sqlx::query("SELECT * FROM controller_backup_points WHERE destination=? ORDER BY recorded_at DESC,request_id DESC LIMIT 1")
        .bind(destination.identity())
        .fetch_optional(&store.pool)
        .await?)
}
/// The newest point of one class that retention has not removed.
pub(super) async fn newest_unretired(
    store: &PlanStore,
    destination: &impl BackupDestination,
    class: BackupClass,
) -> Result<Option<sqlx::sqlite::SqliteRow>, OperationError> {
    Ok(sqlx::query("SELECT * FROM controller_backup_points b WHERE class=? AND destination=? AND NOT EXISTS(SELECT 1 FROM controller_operation_events e WHERE e.request_id=b.request_id AND e.kind='backup_retired') ORDER BY recorded_at DESC,request_id DESC LIMIT 1")
        .bind(class.name())
        .bind(destination.identity())
        .fetch_optional(&store.pool)
        .await?)
}
/// Reads the point a row records and requires it to be exactly that point.
pub(super) async fn recorded_point(
    destination: &FilesystemDestination,
    key: &BackupKey,
    class: BackupClass,
    row: &sqlx::sqlite::SqliteRow,
) -> Result<envelope::Opened, OperationError> {
    let id: String = row.try_get("request_id")?;
    let point = verified(destination, key, &id).await?;
    let m = &point.manifest;
    if m.id != id
        || m.class != class
        || m.created_at != row.try_get::<i64, _>("recorded_at")?
        || point.digest != row.try_get::<String, _>("envelope_sha256")?
    {
        return Err(OperationError::Integrity);
    }
    Ok(point)
}
#[cfg(test)]
pub(super) async fn stored(destination: &impl BackupDestination, id: &str) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut source = destination.get(id).await.unwrap();
    source.read_to_end(&mut bytes).unwrap();
    bytes
}
#[cfg(test)]
pub(super) fn decode(
    key: &BackupKey,
    bytes: &[u8],
) -> Result<(BackupManifest, Zeroizing<Vec<u8>>), OperationError> {
    let mut db = Zeroizing::new(Vec::new());
    let opened = envelope::open(key, bytes, &mut *db)?;
    Ok((opened.manifest, db))
}
impl HostOperator {
    pub async fn backup(&self, class: BackupClass) -> Result<BackupReceipt, OperationError> {
        let destination = FilesystemDestination::open(&self.config.backup_destination)?;
        self.backup_to(class, &destination).await
    }
    /// The scheduled backup of one class, when it is due. A frequent backup is skipped when
    /// nothing changed since the newest verified point; a daily one is always taken.
    pub(super) async fn scheduled_backup(&self, class: BackupClass) -> Result<(), OperationError> {
        let (last, seconds) = match class {
            BackupClass::Frequent => (
                "SELECT max(t) FROM (SELECT recorded_at AS t FROM controller_backup_points WHERE class='frequent' UNION ALL SELECT checked_at FROM controller_backup_check)",
                FREQUENT_INTERVAL_SECONDS,
            ),
            BackupClass::Daily => (
                "SELECT max(recorded_at) FROM controller_backup_points WHERE class='daily'",
                DAY_SECONDS,
            ),
        };
        let last: Option<i64> = sqlx::query_scalar(last).fetch_one(&self.store.pool).await?;
        if last.is_some_and(|last| now().is_ok_and(|t| t.saturating_sub(last) < seconds)) {
            return Ok(());
        }
        if class == BackupClass::Frequent && self.unchanged_since_backup().await? {
            return Ok(());
        }
        self.backup(class).await.map(|_| ())
    }
    /// Whether the newest point still holds everything the database holds. The point must
    /// be intact, so a damaged or missing one leads to a new backup. Records a positive
    /// result with the time at which the comparison started.
    pub(super) async fn unchanged_since_backup(&self) -> Result<bool, OperationError> {
        self.config.validate_host()?;
        let started = now()?;
        let destination = FilesystemDestination::open(&self.config.backup_destination)?;
        let Some(row) = newest_point(&self.store, &destination).await? else {
            return Ok(false);
        };
        let id: String = row.try_get("request_id")?;
        let manifest: BackupManifest = serde_json::from_str(row.try_get("manifest")?)
            .map_err(|_| OperationError::Integrity)?;
        let compared = |tables: Vec<TableInventory>| -> Vec<TableInventory> {
            tables
                .into_iter()
                .filter(|t| !BACKUP_BOOKKEEPING.contains(&t.name.as_str()))
                .collect()
        };
        let (_, tables) = inventory(&self.config.database).await?;
        if compared(tables) != compared(manifest.tables) {
            return Ok(false);
        }
        // Taking and retiring backups writes events too. Any other event is a change, also
        // one between the start of that backup and its snapshot.
        let other: bool = sqlx::query_scalar("SELECT NOT EXISTS(SELECT 1 FROM controller_operation_events WHERE request_id=?1 AND kind='backup_prepared') OR EXISTS(SELECT 1 FROM controller_operation_events WHERE kind NOT IN ('backup_prepared','backup_verified','backup_cleanup_started','backup_retired') AND sequence>(SELECT sequence FROM controller_operation_events WHERE request_id=?1 AND kind='backup_prepared'))")
            .bind(&id)
            .fetch_one(&self.store.pool)
            .await?;
        if other {
            return Ok(false);
        }
        if !self.intact(&destination, &row).await? {
            return Ok(false);
        }
        sqlx::query("INSERT INTO controller_backup_check VALUES(1,?,?) ON CONFLICT(singleton) DO UPDATE SET request_id=excluded.request_id,checked_at=excluded.checked_at")
            .bind(&id)
            .bind(started)
            .execute(&self.store.pool)
            .await?;
        Ok(true)
    }
    /// Whether an intact point covers the last 15 minutes: taken in that time, or found to
    /// hold the unchanged database in that time.
    pub(super) async fn backup_current(&self) -> Result<bool, OperationError> {
        let destination = FilesystemDestination::open(&self.config.backup_destination)?;
        let Some(row) = newest_point(&self.store, &destination).await? else {
            return Ok(false);
        };
        let id: String = row.try_get("request_id")?;
        let checked: Option<i64> =
            sqlx::query_scalar("SELECT checked_at FROM controller_backup_check WHERE request_id=?")
                .bind(&id)
                .fetch_optional(&self.store.pool)
                .await?;
        let covered = checked
            .unwrap_or(0)
            .max(row.try_get::<i64, _>("recorded_at")?);
        if covered < now()?.saturating_sub(FREQUENT_SECONDS) {
            return Ok(false);
        }
        self.intact(&destination, &row).await
    }
    /// Whether a recorded point can be relied on: its local envelope authenticates, or this
    /// host keeps no local copies and the point's copy outside was verified and recorded.
    async fn intact(
        &self,
        destination: &FilesystemDestination,
        row: &sqlx::sqlite::SqliteRow,
    ) -> Result<bool, OperationError> {
        let id: String = row.try_get("request_id")?;
        if self.only_offsite(&id).await? {
            return Ok(true);
        }
        let key = BackupKey::load(&self.config.backup_key)?;
        Ok(match verified(destination, &key, &id).await {
            Ok(point) => point.digest == row.try_get::<String, _>("envelope_sha256")?,
            Err(_) => false,
        })
    }
    pub async fn backup_to(
        &self,
        class: BackupClass,
        destination: &impl BackupDestination,
    ) -> Result<BackupReceipt, OperationError> {
        self.config.validate_host()?;
        let scratch = PrivateDirectory::open(&self.config.scratch)?;
        let _lock = scratch.lock()?;
        let key = self
            .bootstrap
            .load_existing()
            .await
            .map_err(|_| OperationError::RecoveryRequired)?;
        let encryption = BackupKey::load(&self.config.backup_key)?;
        let id = random_id()?;
        let t = now()?;
        self.event(
            &id,
            "backup_prepared",
            &key.coding_record_seal(b"ops/backup-intent", id.as_bytes()),
            None,
        )
        .await?;
        checkpoint("backup-intent");
        let name = format!("{id}.sqlite");
        let path = self.config.scratch.join(&name);
        self.store.snapshot(&path).await?;
        let (schema, tables) = inventory(&path).await?;
        let (database_sha256, database_bytes) =
            envelope::file_digest(scratch.open_file(&name, MAX_BACKUP_BYTES)?)?;
        let manifest = BackupManifest {
            version: 1,
            id: id.clone(),
            installation: key.coding_installation(),
            // The kit needed for this point must hold this key-encryption key.
            key_id: hex(&key.wrapping().key.0),
            key_version: key.wrapping().key_version,
            schema,
            created_at: t,
            class,
            database_bytes,
            database_sha256,
            tables,
            external_artifact_bytes_included: false,
        };
        let metadata = canonical(&manifest)?;
        let mut sealed = envelope::Sealed::new(
            &encryption,
            &metadata,
            scratch.open_file(&name, MAX_BACKUP_BYTES)?,
            database_bytes,
        )?;
        checkpoint("backup-encrypted");
        destination.put(&id, &mut sealed).await?;
        let digest = sealed.digest()?;
        checkpoint("backup-published");
        // The database digest in the manifest also covers the copy that was sealed.
        let readback = verified(destination, &encryption, &id).await?;
        if readback.manifest != manifest || readback.digest != digest {
            return Err(OperationError::Integrity);
        }
        let commitment = operator::hex_decode(&digest)?;
        let mut tx = self.store.pool.begin_immediate().await?;
        one(
            sqlx::query("INSERT INTO controller_backup_points VALUES(?,?,?,?,?,?)")
                .bind(&id)
                .bind(class.name())
                .bind(std::str::from_utf8(&metadata).map_err(|_| OperationError::Integrity)?)
                .bind(&digest)
                .bind(destination.identity())
                .bind(t)
                .execute(&mut *tx)
                .await?
                .rows_affected(),
        )?;
        operator::event(&mut tx, &id, "backup_verified", &commitment).await?;
        checkpoint("backup-before-commit");
        tx.commit().await?;
        checkpoint("backup-after-commit");
        scratch.remove(&name)?;
        Ok(BackupReceipt {
            id,
            envelope_sha256: digest,
            destination: destination.identity(),
            local_filesystem_only: destination.local_filesystem_only(),
        })
    }
    async fn cleanup_started(&self, id: &str) -> Result<bool, OperationError> {
        Ok(sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM controller_operation_events WHERE request_id=? AND kind='backup_cleanup_started')").bind(id).fetch_one(&self.store.pool).await?)
    }
    /// Keeps every frequent point of the last 24 hours, then the newest one of each hour for
    /// seven days, and daily points for thirty days. The newest point of a class always stays.
    /// Deletes only verified old points after verifying newer coverage of the same class.
    /// Metadata remains append-only. Unknown/partial objects are never selected for cleanup.
    /// With `offsite_backup.keep_local` off, a point also goes as soon as its copy outside this
    /// host is recorded. Points without a copy keep the periods above.
    pub async fn retain_backups(&self) -> Result<u64, OperationError> {
        self.config.validate_host()?;
        let d = FilesystemDestination::open(&self.config.backup_destination)?;
        let _lock = d.directory.lock()?;
        let key = BackupKey::load(&self.config.backup_key)?;
        let mut deleted = 0;
        for class in [BackupClass::Frequent, BackupClass::Daily] {
            let rows=sqlx::query("SELECT * FROM controller_backup_points b WHERE class=? AND destination=? AND NOT EXISTS(SELECT 1 FROM controller_operation_events e WHERE e.request_id=b.request_id AND e.kind='backup_retired') ORDER BY recorded_at DESC,request_id DESC LIMIT 4096").bind(class.name()).bind(d.identity()).fetch_all(&self.store.pool).await?;
            let mut kept_here = Vec::new();
            for row in rows {
                let id: String = row.try_get("request_id")?;
                if !self.only_offsite(&id).await? {
                    kept_here.push(row);
                    continue;
                }
                let commitment = operator::hex_decode(row.try_get("envelope_sha256")?)?;
                if !self.cleanup_started(&id).await? {
                    self.event(&id, "backup_cleanup_started", &commitment, None)
                        .await?;
                }
                checkpoint("retention-intent");
                if d.directory.present(&filename(&id)?)? {
                    d.delete(&id).await?;
                }
                self.event(&id, "backup_retired", &commitment, None).await?;
                deleted += 1;
            }
            let rows = kept_here;
            let Some(newest) = rows.first() else { continue };
            let t = now()?;
            let cutoff = t.saturating_sub(match class {
                BackupClass::Frequent => 7 * DAY_SECONDS,
                BackupClass::Daily => 30 * DAY_SECONDS,
            });
            let recorded = |r: &sqlx::sqlite::SqliteRow| r.get::<i64, _>("recorded_at");
            // Each point due for deletion, with the newer point that replaces it.
            let mut due = Vec::new();
            let mut kept = newest;
            for row in rows.iter().skip(1) {
                let at = recorded(row);
                if at < cutoff {
                    due.push((row, newest));
                } else if class == BackupClass::Frequent
                    && at < t.saturating_sub(DAY_SECONDS)
                    && at.div_euclid(HOUR_SECONDS) == recorded(kept).div_euclid(HOUR_SECONDS)
                {
                    due.push((row, kept));
                } else {
                    kept = row;
                }
            }
            // This runs every minute. Read stored points only when a deletion needs them.
            if due.is_empty() {
                continue;
            }
            let installation = recorded_point(&d, &key, class, newest)
                .await?
                .manifest
                .installation;
            let mut checked: String = newest.try_get("request_id")?;
            for (row, replacement) in due {
                let replacing: String = replacement.try_get("request_id")?;
                if replacing != checked {
                    recorded_point(&d, &key, class, replacement).await?;
                    checked = replacing;
                }
                let id: String = row.try_get("request_id")?;
                let started = self.cleanup_started(&id).await?;
                if started && !d.directory.present(&filename(&id)?)? {
                    self.event(
                        &id,
                        "backup_retired",
                        &operator::hex_decode(row.try_get("envelope_sha256")?)?,
                        None,
                    )
                    .await?;
                    deleted += 1;
                    continue;
                }
                let point = recorded_point(&d, &key, class, row).await?;
                if point.manifest.installation != installation {
                    return Err(OperationError::Integrity);
                }
                // Record cleanup intent first. A failed unlink retains the file and never removes the newer point.
                let commitment = operator::hex_decode(&point.digest)?;
                if !started {
                    self.event(&id, "backup_cleanup_started", &commitment, None)
                        .await?;
                }
                checkpoint("retention-intent");
                d.delete(&id).await?;
                self.event(&id, "backup_retired", &commitment, None).await?;
                deleted += 1;
            }
        }
        Ok(deleted)
    }
}
/// Read-only schema, FK and complete per-table inventory. Data stays in encrypted manifests.
/// The migration history must equal this build's embedded migrations exactly.
pub(super) async fn inventory(path: &Path) -> Result<(i64, Vec<TableInventory>), OperationError> {
    inventory_with(path, false).await
}
/// As [`inventory`], but also accepts a strict prefix of the embedded migrations: a
/// database written by an earlier controller. Every recorded migration must still match
/// this build's version and checksum and must have succeeded; a newer schema is refused.
pub(super) async fn older_inventory(
    path: &Path,
) -> Result<(i64, Vec<TableInventory>), OperationError> {
    inventory_with(path, true).await
}
async fn inventory_with(
    path: &Path,
    older: bool,
) -> Result<(i64, Vec<TableInventory>), OperationError> {
    super::files::bounded_file(path, MAX_BACKUP_BYTES)?;
    let mut c = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(path)
        .read_only(true)
        .disable_statement_logging()
        .connect()
        .await?;
    let rows: Vec<String> = sqlx::query_scalar("PRAGMA integrity_check")
        .fetch_all(&mut c)
        .await?;
    if rows != ["ok"]
        || !sqlx::query("PRAGMA foreign_key_check")
            .fetch_all(&mut c)
            .await?
            .is_empty()
    {
        return Err(OperationError::Integrity);
    }
    let migrations =
        sqlx::query("SELECT version,checksum,success FROM _sqlx_migrations ORDER BY version")
            .fetch_all(&mut c)
            .await?;
    let known = crate::MIGRATOR.iter().count();
    if migrations.len() > known
        || (!older && migrations.len() != known)
        || migrations.iter().zip(crate::MIGRATOR.iter()).any(|(r, m)| {
            r.get::<i64, _>("version") != m.version
                || r.get::<Vec<u8>, _>("checksum") != m.checksum.as_ref()
                || !r.get::<bool, _>("success")
        })
    {
        return Err(OperationError::Integrity);
    }
    let schema = migrations
        .last()
        .ok_or(OperationError::Integrity)?
        .get("version");
    let names:Vec<String>=sqlx::query_scalar("SELECT name FROM sqlite_schema WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name").fetch_all(&mut c).await?;
    if names.len() > 512 {
        return Err(OperationError::ResourceLimit);
    }
    let mut out = Vec::new();
    let mut total = 0usize;
    for name in names {
        let identifier = format!("\"{}\"", name.replace('"', "\"\""));
        let mut h = Sha256::new();
        let mut count = 0u64;
        let mut after = i64::MIN;
        loop {
            let rows=sqlx::query(sqlx::AssertSqlSafe(format!("SELECT rowid AS __inventory_rowid__,* FROM {identifier} WHERE rowid>? ORDER BY rowid LIMIT 1"))).bind(after).fetch_all(&mut c).await?;
            if rows.is_empty() {
                break;
            }
            for row in rows {
                after = row.try_get(0)?;
                count = count.checked_add(1).ok_or(OperationError::ResourceLimit)?;
                h.update(b"row\0");
                for (i, col) in row.columns().iter().enumerate().skip(1) {
                    let v = row.try_get_raw(i)?;
                    let kind = v.type_info().name().to_owned();
                    h.update((col.name().len() as u64).to_be_bytes());
                    h.update(col.name().as_bytes());
                    h.update(kind.as_bytes());
                    let bytes = Zeroizing::new(if v.is_null() {
                        Vec::new()
                    } else {
                        match kind.as_str() {
                            "INTEGER" => row.try_get::<i64, _>(i)?.to_be_bytes().to_vec(),
                            "BLOB" => row.try_get::<Vec<u8>, _>(i)?,
                            "TEXT" => row.try_get::<String, _>(i)?.into_bytes(),
                            _ => return Err(OperationError::Integrity),
                        }
                    });
                    total = total
                        .checked_add(bytes.len())
                        .ok_or(OperationError::ResourceLimit)?;
                    if total > MAX_BACKUP_BYTES {
                        return Err(OperationError::ResourceLimit);
                    }
                    h.update((bytes.len() as u64).to_be_bytes());
                    h.update(&*bytes);
                }
            }
        }
        out.push(TableInventory {
            name,
            rows: count,
            sha256: hex(&h.finalize()),
        });
    }
    c.close().await?;
    Ok((schema, out))
}
#[cfg(test)]
fn checkpoint(stage: &str) {
    super::tests::checkpoint(stage)
}
#[cfg(not(test))]
fn checkpoint(_: &str) {}
