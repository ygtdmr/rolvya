use super::super::human_auth::HumanAuth;
use super::super::{FILE_BYTES, WrappingKey, decode, decode_version, encode, encode_parts, verify};
use super::backup::{BackupKey, BackupManifest, TableInventory, inventory, older_inventory};
use super::envelope::Opened;
use super::files::PrivateDirectory;
use super::*;
use crate::BeginImmediate as _;

const KIT_DOMAIN: &[u8] = b"rolvya/emergency-kek-recovery/xchacha20poly1305/v2\0";
/// Kits written before key rotation existed hold version 1 only and stay readable.
const KIT_DOMAIN_V1: &[u8] = b"rolvya/emergency-kek-recovery/xchacha20poly1305/v1\0";
const MAX_KIT_BYTES: usize = 65536;
const MAX_KIT_METADATA: usize = 32768;
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct KitMetadataV1 {
    version: u32,
    installation: String,
    key_id: String,
    key_version: u64,
    created_at: i64,
}
#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct KitKey {
    key_id: String,
    key_version: u64,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct KitMetadata {
    version: u32,
    installation: String,
    /// Version 1 first, then every retained version in ascending order.
    keys: Vec<KitKey>,
    created_at: i64,
}
/// Every key version of one installation. `root` has no active KEK of its own.
struct KitKeys {
    root: ControllerKey,
    rotated: Vec<WrappingKey>,
}
impl KitKeys {
    fn matching(
        &self,
        row: &sqlx::sqlite::SqliteRow,
    ) -> Result<Option<&WrappingKey>, OperationError> {
        let version = row.try_get::<i64, _>("key_version")? as u64;
        let id: Vec<u8> = row.try_get("key_id")?;
        let Some(k) = self
            .rotated
            .iter()
            .find(|k| k.metadata.key_version == version && k.metadata.key.0.as_slice() == id)
        else {
            return Ok(None);
        };
        verify(
            &k.metadata,
            &k.material,
            &row.try_get::<Vec<u8>, _>("verifier")?,
        )
        .map_err(|_| OperationError::Integrity)?;
        Ok(Some(k))
    }
}
#[derive(Serialize, Deserialize)]
pub struct RestoreReceipt {
    pub restore_id: String,
    pub backup_id: String,
    pub installation: String,
    pub schema: i64,
    /// The backup's schema when it was older and migrated forward before activation.
    pub upgraded_from: Option<i64>,
    pub external_reconciliation_required: bool,
    pub key_recovered: bool,
}

impl HostOperator {
    /// OS-random 256-bit secret published only to a new restricted file. No plaintext output.
    /// Recovery custodians must retain this separately and off-host before relying on the kit.
    pub fn generate_protection_secret(path: &Path) -> Result<(), OperationError> {
        let d = PrivateDirectory::open(path.parent().ok_or(OperationError::UnsafeFilesystem)?)?;
        let mut bytes = Zeroizing::new([0; 32]);
        getrandom::fill(&mut *bytes).map_err(|_| OperationError::Unavailable)?;
        d.publish(
            path.file_name()
                .and_then(|x| x.to_str())
                .ok_or(OperationError::UnsafeFilesystem)?,
            &*bytes,
        )
    }
    pub async fn export_recovery_kit(
        &self,
        destination: &Path,
        recovery_secret: &[u8],
    ) -> Result<(), OperationError> {
        self.config.validate_host()?;
        self.separate_kit_path(destination)?;
        let key = self
            .bootstrap
            .load_existing()
            .await
            .map_err(|_| OperationError::RecoveryRequired)?;
        let recovery = BackupKey::from_bytes(recovery_secret)?;
        // Every retained version, including a staged one, so that older snapshots and
        // the next activation both stay recoverable from one kit.
        let mut c = self.store.pool.acquire().await?;
        let rows = sqlx::query("SELECT key_version,state FROM controller_kek_versions WHERE state IN ('staged','active','retired') ORDER BY key_version")
            .fetch_all(&mut *c)
            .await?;
        let mut rotated = Vec::with_capacity(rows.len());
        let mut staged = None;
        for row in rows {
            let version: i64 = row.try_get("key_version")?;
            rotated.push(
                self.bootstrap
                    .kek_in(&mut c, &key, version)
                    .await
                    .map_err(|_| OperationError::RecoveryRequired)?,
            );
            if row.try_get::<&str, _>("state")? == "staged" {
                staged = Some(version);
            }
        }
        drop(c);
        // Distinct independently held keys are mandatory; do not reuse the ordinary backup key.
        if recovery_secret == key.material.as_slice()
            || rotated
                .iter()
                .any(|k| recovery_secret == k.material.as_slice())
            || files::private_file(&self.config.backup_key, 32)?.as_slice() == recovery_secret
        {
            return Err(OperationError::Unauthorized);
        }
        let metadata = KitMetadata {
            version: 2,
            installation: key.coding_installation(),
            keys: std::iter::once(&key.metadata)
                .chain(rotated.iter().map(|k| &k.metadata))
                .map(|m| KitKey {
                    key_id: hex(&m.key.0),
                    key_version: m.key_version,
                })
                .collect(),
            created_at: now()?,
        };
        let bytes = canonical(&metadata)?;
        let mut plain = Zeroizing::new(Vec::with_capacity(
            4 + bytes.len() + FILE_BYTES * metadata.keys.len(),
        ));
        plain.extend((bytes.len() as u32).to_be_bytes());
        plain.extend(&bytes);
        plain.extend(encode(&key).as_slice());
        for k in &rotated {
            plain.extend(encode_parts(&k.metadata, &k.material).as_slice());
        }
        let id = random_id()?;
        self.event(
            &id,
            "key_export_prepared",
            &key.coding_record_seal(b"ops/recovery-kit", &bytes),
            None,
        )
        .await?;
        checkpoint("kit-intent");
        let envelope = backup::seal(&recovery, KIT_DOMAIN, &plain)?;
        let directory = PrivateDirectory::open(
            destination
                .parent()
                .ok_or(OperationError::UnsafeFilesystem)?,
        )?;
        let name = destination
            .file_name()
            .and_then(|x| x.to_str())
            .ok_or(OperationError::UnsafeFilesystem)?;
        directory.publish(name, &envelope)?;
        checkpoint("kit-published");
        let actual = directory.read(name, MAX_KIT_BYTES)?;
        let recovered = decode_kit(&recovery, &actual)?;
        if recovered.root.metadata != key.metadata
            || recovered.root.material != key.material
            || recovered.rotated.len() != rotated.len()
            || recovered
                .rotated
                .iter()
                .zip(&rotated)
                .any(|(a, b)| a.metadata != b.metadata || a.material != b.material)
        {
            return Err(OperationError::Integrity);
        }
        let digest = Sha256::digest(&actual);
        let mut tx = self.store.pool.begin_immediate().await?;
        operator::event(&mut tx, &id, "key_export_verified", &digest).await?;
        if let (Some(version), Some(k)) = (staged, rotated.last()) {
            // Activation is impossible until a kit with this exact key was read back.
            one(sqlx::query("UPDATE controller_kek_versions SET kit_sha256=? WHERE key_version=? AND state='staged' AND key_id=?")
                .bind(digest.as_slice())
                .bind(version)
                .bind(k.metadata.key.0.as_slice())
                .execute(&mut *tx)
                .await?
                .rows_affected())?;
        }
        checkpoint("kit-before-commit");
        tx.commit().await?;
        Ok(())
    }
    fn separate_kit_path(&self, path: &Path) -> Result<(), OperationError> {
        let parent = path.parent().ok_or(OperationError::UnsafeFilesystem)?;
        PrivateDirectory::open(parent)?;
        for root in self.config.protected_directories()? {
            if parent.starts_with(root) || root.starts_with(parent) {
                return Err(OperationError::UnsafeFilesystem);
            }
        }
        Ok(())
    }
    /// Restores only into an empty target layout, never an active installation.
    /// Publication is staged: the DB is paused before its final pathname exists.
    pub async fn restore_database(
        config: &DeploymentConfig,
        source: &impl BackupDestination,
        id: &str,
    ) -> Result<RestoreReceipt, OperationError> {
        config.validate_host()?;
        let data = PrivateDirectory::open(
            config
                .database
                .parent()
                .ok_or(OperationError::UnsafeFilesystem)?,
        )?;
        let _lock = data.lock()?;
        if std::fs::read_dir(&data.path)
            .map_err(|_| OperationError::UnsafeFilesystem)?
            .next()
            .is_some()
            || std::fs::read_dir(&config.custody)
                .map_err(|_| OperationError::UnsafeFilesystem)?
                .next()
                .is_some()
        {
            return Err(OperationError::Conflict);
        }
        let key = BackupKey::load(&config.backup_key)?;
        // Authenticate the complete backup before the first write, then read it again.
        let point = backup::verified(source, &key, id).await?;
        let manifest = &point.manifest;
        if manifest.id != id {
            return Err(OperationError::Integrity);
        }
        let current = crate::MIGRATOR
            .iter()
            .last()
            .ok_or(OperationError::Integrity)?
            .version;
        // An older backup is verified and migrated forward in scratch first. The target
        // data and key directories stay empty until the migrated database is complete.
        let staging = "restore.pending.sqlite";
        let (expected, upgraded_from) = match manifest.schema.cmp(&current) {
            std::cmp::Ordering::Equal => {
                extract(source, &key, &point, &data, staging).await?;
                (manifest.tables.clone(), None)
            }
            std::cmp::Ordering::Less => {
                let tables = upgrade(config, source, &key, &point, &data, staging).await?;
                (tables, Some(manifest.schema))
            }
            std::cmp::Ordering::Greater => return Err(OperationError::Integrity),
        };
        checkpoint("restore-file");
        let staged = data.path.join(staging);
        let (schema, tables) = inventory(&staged).await?;
        if schema != current || tables != expected {
            return Err(OperationError::Integrity);
        }
        let store = PlanStore::open_existing(&staged).await?;
        let mut tx = store.pool.begin_immediate().await?;
        let identity: Vec<u8> = sqlx::query_scalar(
            "SELECT installation_id FROM controller_installation WHERE state='ready'",
        )
        .fetch_one(&mut *tx)
        .await?;
        if hex(&identity) != manifest.installation {
            return Err(OperationError::Integrity);
        }
        let restore_id = random_id()?;
        let manifest_digest = hex(&Sha256::digest(canonical(manifest)?));
        one(
            sqlx::query("INSERT INTO controller_restore_holds VALUES(?,?,?,?)")
                .bind(&restore_id)
                .bind(id)
                .bind(&manifest_digest)
                .bind(now()?)
                .execute(&mut *tx)
                .await?
                .rows_affected(),
        )?;
        operator::event(
            &mut tx,
            &restore_id,
            "restore_paused",
            &operator::hex_decode(&manifest_digest)?,
        )
        .await?;
        checkpoint("restore-before-commit");
        tx.commit().await?;
        checkpoint("restore-after-commit");
        store.check_integrity().await?;
        sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
            .execute(&store.pool)
            .await?;
        store.close().await;
        // Closing SQLite/checkpoint is not a filesystem transaction. Retain staging on interruption.
        data.publish_from(
            config
                .database
                .file_name()
                .and_then(|x| x.to_str())
                .ok_or(OperationError::UnsafeFilesystem)?,
            &mut data.open_file(staging, files::MAX_BACKUP_BYTES)?,
        )?;
        checkpoint("restore-published");
        data.remove(staging)?;
        Ok(RestoreReceipt {
            restore_id,
            backup_id: id.to_owned(),
            installation: manifest.installation.clone(),
            schema,
            upgraded_from,
            external_reconciliation_required: true,
            key_recovered: false,
        })
    }
    pub async fn recover_controller_key(
        &self,
        kit: &Path,
        recovery_secret: &[u8],
    ) -> Result<RestoreReceipt, OperationError> {
        self.config.validate_host()?;
        self.separate_kit_path(kit)?;
        let recovery = BackupKey::from_bytes(recovery_secret)?;
        let recovered = decode_kit(&recovery, &files::private_file(kit, MAX_KIT_BYTES)?)?;
        let mut tx = self.store.pool.begin_immediate().await?;
        let row = sqlx::query("SELECT * FROM controller_restore_holds ORDER BY rowid DESC LIMIT 1")
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(OperationError::RecoveryRequired)?;
        let id: String = row.try_get("restore_id")?;
        let done:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM controller_operation_events WHERE request_id=? AND kind='key_recovered')").bind(&id).fetch_one(&mut *tx).await?;
        if done {
            return Err(OperationError::Conflict);
        }
        let installation = sqlx::query("SELECT * FROM controller_installation WHERE state='ready'")
            .fetch_one(&mut *tx)
            .await?;
        let root = &recovered.root;
        if installation.try_get::<Vec<u8>, _>("installation_id")? != root.metadata.installation.0
            || installation.try_get::<Vec<u8>, _>("key_id")? != root.metadata.key.0
            || installation.try_get::<i64, _>("key_version")? as u64 != root.metadata.key_version
        {
            return Err(OperationError::Integrity);
        }
        verify(
            &root.metadata,
            &root.material,
            &installation.try_get::<Vec<u8>, _>("verifier")?,
        )
        .map_err(|_| OperationError::Integrity)?;
        // The restored database decides which versions it needs. A newer kit may hold
        // more; an older one that lacks a needed version is refused before any write.
        let mut needed = Vec::new();
        let mut active = None;
        for r in sqlx::query("SELECT * FROM controller_kek_versions WHERE state IN ('staged','active','retired') ORDER BY key_version")
            .fetch_all(&mut *tx)
            .await?
        {
            let state: &str = r.try_get("state")?;
            match recovered.matching(&r)? {
                Some(k) => {
                    if state == "active" {
                        active = Some(k);
                    }
                    needed.push(k);
                }
                // A staged key wraps nothing; the rotation can be abandoned.
                None if state == "staged" => {}
                None => return Err(OperationError::Integrity),
            }
        }
        let schema: i64 =
            sqlx::query_scalar("SELECT max(version) FROM _sqlx_migrations WHERE success=1")
                .fetch_one(&mut *tx)
                .await?;
        tx.commit().await?;
        let directory = self
            .bootstrap
            .directory
            .reopen()
            .map_err(|_| OperationError::UnsafeFilesystem)?;
        let _lock = directory.lock().map_err(|_| OperationError::Conflict)?;
        // Resume after any published key, never overwrite one.
        let files = std::iter::once((&root.metadata, &root.material))
            .chain(needed.iter().map(|k| (&k.metadata, &k.material)));
        for (metadata, material) in files {
            let version = metadata.key_version;
            directory
                .discard_unpublished(version)
                .map_err(|_| OperationError::UnsafeFilesystem)?;
            let bytes = encode_parts(metadata, material);
            match directory.read(version, |_| Ok(())) {
                Ok(existing) if *existing == *bytes => {}
                Err(super::super::BootstrapError::MissingKey) => directory
                    .publish(version, &bytes, |_| Ok(()))
                    .map_err(|_| OperationError::RecoveryRequired)?,
                _ => return Err(OperationError::RecoveryRequired),
            }
            checkpoint(&format!("recovery-key-{version}"));
        }
        checkpoint("recovery-key-published");
        let key = self
            .bootstrap
            .load_existing()
            .await
            .map_err(|_| OperationError::RecoveryRequired)?;
        if key.wrapping() != active.map_or(&root.metadata, |k| &k.metadata) {
            return Err(OperationError::Integrity);
        }
        let mut c = self.store.pool.acquire().await?;
        super::super::rewrap::all(&mut c, &key, None)
            .await
            .map_err(|_| OperationError::Integrity)?;
        drop(c);
        let auth = HumanAuth::open(&self.bootstrap)
            .await
            .map_err(|_| OperationError::RecoveryRequired)?;
        auth.restrict_sessions_after_restore(&id)
            .await
            .map_err(|_| OperationError::RecoveryRequired)?;
        let mut tx = self.store.pool.begin_immediate().await?;
        operator::event(
            &mut tx,
            &id,
            "key_recovered",
            &key.coding_record_seal(b"ops/recovered-key", id.as_bytes()),
        )
        .await?;
        checkpoint("recovery-before-commit");
        tx.commit().await?;
        checkpoint("recovery-after-commit");
        self.store.check_integrity().await?;
        Ok(RestoreReceipt {
            restore_id: id,
            backup_id: row.try_get("backup_id")?,
            installation: key.coding_installation(),
            schema,
            upgraded_from: None,
            external_reconciliation_required: true,
            key_recovered: true,
        })
    }
}
const UPGRADE: &str = "restore.upgrade.sqlite";
/// Writes the database of an already verified point to a new private file. The second read
/// must be the same envelope, byte for byte.
async fn extract(
    source: &impl BackupDestination,
    key: &BackupKey,
    point: &Opened,
    directory: &PrivateDirectory,
    name: &str,
) -> Result<(), OperationError> {
    let envelope = source.get(point.manifest.id.as_str()).await?;
    directory.publish_with(name, |file| {
        if envelope::open(key, envelope, file)?.digest != point.digest {
            return Err(OperationError::Integrity);
        }
        Ok(())
    })
}
/// Brings an authenticated older backup forward to this build's schema inside the private
/// scratch directory. Its inventory must match the manifest before any migration runs. Only
/// the embedded, checksum-verified migrations are applied. Refusal or interruption leaves
/// the restore target untouched; a leftover scratch copy is discarded on the next attempt.
async fn upgrade(
    config: &DeploymentConfig,
    source: &impl BackupDestination,
    key: &BackupKey,
    point: &Opened,
    target: &PrivateDirectory,
    staging: &str,
) -> Result<Vec<TableInventory>, OperationError> {
    let scratch = PrivateDirectory::open(&config.scratch)?;
    let _lock = scratch.lock()?;
    discard_upgrade(&scratch)?;
    extract(source, key, point, &scratch, UPGRADE).await?;
    let migrated = migrate_forward(&scratch, &point.manifest).await;
    let result = migrated.and_then(|tables| {
        let mut database = scratch.open_file(UPGRADE, files::MAX_BACKUP_BYTES)?;
        target.publish_from(staging, &mut database)?;
        Ok(tables)
    });
    if let Err(e) = discard_upgrade(&scratch) {
        if result.is_ok() {
            target.remove(staging)?;
        }
        return Err(result.err().unwrap_or(e));
    }
    result
}
async fn migrate_forward(
    scratch: &PrivateDirectory,
    manifest: &BackupManifest,
) -> Result<Vec<TableInventory>, OperationError> {
    let path = scratch.path.join(UPGRADE);
    let (schema, tables) = older_inventory(&path).await?;
    if schema != manifest.schema || tables != manifest.tables {
        return Err(OperationError::Integrity);
    }
    checkpoint("restore-upgrade-verified");
    let store = PlanStore::open(&path)
        .await
        .map_err(|_| OperationError::Integrity)?;
    let settled = async {
        store.check_integrity().await?;
        sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
            .execute(&store.pool)
            .await?;
        Ok::<_, OperationError>(())
    }
    .await;
    store.close().await;
    settled?;
    checkpoint("restore-upgraded");
    let (_, tables) = inventory(&path).await?;
    Ok(tables)
}
fn discard_upgrade(scratch: &PrivateDirectory) -> Result<(), OperationError> {
    for name in [
        UPGRADE.to_owned(),
        format!("{UPGRADE}-wal"),
        format!("{UPGRADE}-shm"),
        format!(".{UPGRADE}.pending"),
    ] {
        if scratch.present(&name)? {
            scratch.remove(&name)?;
        }
    }
    Ok(())
}
fn decode_kit(key: &BackupKey, bytes: &[u8]) -> Result<KitKeys, OperationError> {
    if bytes.len() > MAX_KIT_BYTES {
        return Err(OperationError::ResourceLimit);
    }
    let (plain, current) = match backup::unseal(key, KIT_DOMAIN, bytes) {
        Ok(plain) => (plain, true),
        Err(_) => (backup::unseal(key, KIT_DOMAIN_V1, bytes)?, false),
    };
    let n = u32::from_be_bytes(
        plain
            .get(..4)
            .ok_or(OperationError::Integrity)?
            .try_into()
            .map_err(|_| OperationError::Integrity)?,
    ) as usize;
    if n > MAX_KIT_METADATA {
        return Err(OperationError::Integrity);
    }
    let metadata = plain.get(4..4 + n).ok_or(OperationError::Integrity)?;
    let m = if current {
        serde_json::from_slice::<KitMetadata>(metadata)
            .ok()
            .filter(|m| m.version == 2)
    } else {
        serde_json::from_slice::<KitMetadataV1>(metadata)
            .ok()
            .filter(|m| m.version == 1)
            .map(|m| KitMetadata {
                version: m.version,
                installation: m.installation,
                keys: vec![KitKey {
                    key_id: m.key_id,
                    key_version: m.key_version,
                }],
                created_at: m.created_at,
            })
    }
    .ok_or(OperationError::Integrity)?;
    let (files, rest) = plain[4 + n..].as_chunks::<FILE_BYTES>();
    if !rest.is_empty()
        || files.len() != m.keys.len()
        || m.created_at < 0
        || !m.keys.is_sorted_by(|a, b| a.key_version < b.key_version)
    {
        return Err(OperationError::Integrity);
    }
    let (first, others) = files.split_first().ok_or(OperationError::Integrity)?;
    let root = decode(first).map_err(|_| OperationError::Integrity)?;
    let rotated = others
        .iter()
        .zip(&m.keys[1..])
        .map(|(f, k)| decode_version(f, k.key_version).map_err(|_| OperationError::Integrity))
        .collect::<Result<Vec<_>, _>>()?;
    let actual = std::iter::once(&root.metadata).chain(rotated.iter().map(|k| &k.metadata));
    if m.installation != root.coding_installation()
        || !actual.zip(&m.keys).all(|(a, k)| {
            a.installation == root.metadata.installation
                && hex(&a.key.0) == k.key_id
                && a.key_version == k.key_version
        })
    {
        return Err(OperationError::Integrity);
    }
    Ok(KitKeys { root, rotated })
}
#[cfg(test)]
fn checkpoint(s: &str) {
    super::tests::checkpoint(s)
}
#[cfg(not(test))]
fn checkpoint(_: &str) {}
