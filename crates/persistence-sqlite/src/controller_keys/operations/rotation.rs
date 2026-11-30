//! RC-08: host-only rotation of the key-encryption key, in approved steps.
//! `stage` publishes a new key, `export-kit` proves a kit holds it, `activate` moves
//! every data key in one transaction. Until that commit the old key is authoritative;
//! after it the new key is. No key file is ever replaced or deleted.
use super::super::{
    ControllerKey, KeyIdentifier, KeyMetadata, WrappingKey, encode_parts, rewrap, verifier,
};
use super::*;
use crate::BeginImmediate as _;
use hmac::Mac;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RotationStep {
    Stage,
    Activate,
    Abandon,
}
#[derive(Debug, Serialize)]
pub struct RotationReceipt {
    pub step: RotationStep,
    pub key_version: u64,
    /// Records moved to the new key; zero for every other step.
    pub rewrapped: u64,
    /// The write-ahead log was truncated, so it holds no older wrapped key.
    pub log_truncated: bool,
}
/// The one rotation that is not finished yet.
struct Open {
    version: i64,
    staged: bool,
    key_id: Option<Vec<u8>>,
    kit: Option<Vec<u8>>,
}
async fn open_rotation(c: &mut sqlx::SqliteConnection) -> Result<Option<Open>, OperationError> {
    let row = sqlx::query("SELECT key_version,state,key_id,kit_sha256 FROM controller_kek_versions WHERE state IN ('pending','staged')")
        .fetch_optional(c)
        .await?;
    row.map(|r| {
        Ok(Open {
            version: r.try_get("key_version")?,
            staged: r.try_get::<&str, _>("state")? == "staged",
            key_id: r.try_get("key_id")?,
            kit: r.try_get("kit_sha256")?,
        })
    })
    .transpose()
}
/// What an approval covers. Any change of state in between voids it.
async fn payload(
    c: &mut sqlx::SqliteConnection,
    key: &ControllerKey,
    step: RotationStep,
) -> Result<serde_json::Value, OperationError> {
    let open = open_rotation(c).await?;
    let version = match (step, &open) {
        // An interrupted stage resumes with a fresh approval.
        (RotationStep::Stage, None) => {
            sqlx::query_scalar::<_, i64>(
                "SELECT coalesce(max(key_version),1)+1 FROM controller_kek_versions",
            )
            .fetch_one(c)
            .await?
        }
        (RotationStep::Stage, Some(o)) if !o.staged => o.version,
        (RotationStep::Activate, Some(o)) if o.staged && o.kit.is_some() => o.version,
        (RotationStep::Abandon, Some(o)) => o.version,
        _ => return Err(OperationError::Conflict),
    };
    Ok(serde_json::json!({
        "installation": key.coding_installation(),
        "step": step,
        "from_version": key.wrapping().key_version,
        "key_version": version,
        "key_id": open.as_ref().and_then(|o| o.key_id.as_deref()).map(hex),
        "kit_sha256": open.as_ref().and_then(|o| o.kit.as_deref()).map(hex),
    }))
}
impl HostOperator {
    pub async fn prepare_key_rotation(
        &self,
        step: RotationStep,
    ) -> Result<OperatorRequest, OperationError> {
        self.config.validate_host()?;
        let key = self.rotation_key().await?;
        let mut c = self.store.pool.acquire().await?;
        let payload = payload(&mut c, &key, step).await?;
        drop(c);
        self.prepare_id(&random_id()?, "key_rotation", payload, Some(&key))
            .await
    }
    /// Run with the service stopped. A process that still holds the older key fails
    /// closed: it cannot read a moved record and cannot add one under its key.
    pub async fn rotate_key(
        &self,
        id: &str,
        approved_sha256: &str,
    ) -> Result<RotationReceipt, OperationError> {
        self.config.validate_host()?;
        let directory = self
            .bootstrap
            .directory
            .reopen()
            .map_err(|_| OperationError::UnsafeFilesystem)?;
        let _lock = directory.lock().map_err(|_| OperationError::Conflict)?;
        let key = self.rotation_key().await?;
        let r = self.request(id, Some(&key)).await?;
        if r.kind != "key_rotation" || r.sha256 != approved_sha256 {
            return Err(OperationError::Unauthorized);
        }
        let step: RotationStep = serde_json::from_value(r.payload["step"].clone())
            .map_err(|_| OperationError::Integrity)?;
        match step {
            RotationStep::Stage => self.stage(&directory, &key, &r).await,
            RotationStep::Activate => self.activate(&key, &r).await,
            RotationStep::Abandon => self.abandon(&key, &r).await,
        }
    }
    async fn rotation_key(&self) -> Result<ControllerKey, OperationError> {
        self.bootstrap
            .load_existing()
            .await
            .map_err(|_| OperationError::RecoveryRequired)
    }
    async fn stage(
        &self,
        directory: &super::super::custody::Directory,
        key: &ControllerKey,
        r: &OperatorRequest,
    ) -> Result<RotationReceipt, OperationError> {
        let mut tx = self.store.pool.begin_immediate().await?;
        let version = approved(&mut tx, key, r, RotationStep::Stage).await?;
        if open_rotation(&mut tx).await?.is_none() {
            one(sqlx::query(
                "INSERT INTO controller_kek_versions(key_version,state) VALUES(?,'pending')",
            )
            .bind(version)
            .execute(&mut *tx)
            .await?
            .rows_affected())?;
        }
        // One use: a second run of the same request stops here.
        operator::event(
            &mut tx,
            &r.id,
            "key_rotation_started",
            &operator::hex_decode(&r.sha256)?,
        )
        .await
        .map_err(|_| OperationError::Unauthorized)?;
        tx.commit().await?;
        checkpoint("rotation-pending");
        let number = u64::try_from(version).map_err(|_| OperationError::Integrity)?;
        directory
            .discard_unpublished(number)
            .map_err(|_| OperationError::UnsafeFilesystem)?;
        match self.bootstrap.kek_file(key, number) {
            // Published before an interruption. Nothing was encrypted under it.
            Ok(_) => {}
            Err(super::super::BootstrapError::MissingKey) => {
                let mut material = Zeroizing::new([0; 32]);
                let mut id = [0; 16];
                getrandom::fill(&mut *material).map_err(|_| OperationError::Unavailable)?;
                getrandom::fill(&mut id).map_err(|_| OperationError::Unavailable)?;
                let metadata = KeyMetadata {
                    installation: key.metadata.installation.clone(),
                    key: KeyIdentifier(id),
                    format_version: super::super::FORMAT,
                    key_version: number,
                };
                directory
                    .publish(number, &encode_parts(&metadata, &material), |b| {
                        use super::super::Boundary::*;
                        match b {
                            TemporaryCreated => checkpoint("rotation-temporary"),
                            ContentsWritten => checkpoint("rotation-written"),
                            FileSynced => checkpoint("rotation-synced"),
                            BeforePublication => checkpoint("rotation-unpublished"),
                            _ => {}
                        }
                        Ok(())
                    })
                    .map_err(|_| OperationError::UnsafeFilesystem)?;
            }
            Err(_) => return Err(OperationError::RecoveryRequired),
        }
        checkpoint("rotation-published");
        // The published descriptor decides, not the generated value.
        let WrappingKey { metadata, material } = self
            .bootstrap
            .kek_file(key, number)
            .map_err(|_| OperationError::RecoveryRequired)?;
        let verifier = verifier(&metadata, &material)
            .map_err(|_| OperationError::Integrity)?
            .finalize()
            .into_bytes();
        let mut tx = self.store.pool.begin_immediate().await?;
        one(sqlx::query("UPDATE controller_kek_versions SET state='staged',key_id=?,verifier=? WHERE key_version=? AND state='pending'")
            .bind(metadata.key.0.as_slice())
            .bind(verifier.as_slice())
            .bind(version)
            .execute(&mut *tx)
            .await?
            .rows_affected())?;
        operator::event(
            &mut tx,
            &r.id,
            "key_rotation_staged",
            &key.coding_record_seal(b"ops/key-rotation-staged", &metadata.key.0),
        )
        .await?;
        checkpoint("rotation-stage-before-commit");
        tx.commit().await?;
        checkpoint("rotation-stage-after-commit");
        Ok(RotationReceipt {
            step: RotationStep::Stage,
            key_version: number,
            rewrapped: 0,
            log_truncated: false,
        })
    }
    async fn activate(
        &self,
        key: &ControllerKey,
        r: &OperatorRequest,
    ) -> Result<RotationReceipt, OperationError> {
        let mut tx = self.store.pool.begin_immediate().await?;
        let version = approved(&mut tx, key, r, RotationStep::Activate).await?;
        let (next, rewrapped) = switch(&mut tx, &self.bootstrap, key, version).await?;
        operator::event(
            &mut tx,
            &r.id,
            "key_rotation_activated",
            &key.coding_record_seal(b"ops/key-rotation-activated", &next.wrapping().key.0),
        )
        .await
        .map_err(|_| OperationError::Unauthorized)?;
        checkpoint("rotation-before-commit");
        tx.commit().await?;
        checkpoint("rotation-after-commit");
        let current = self.rotation_key().await?;
        if current.wrapping() != next.wrapping() {
            return Err(OperationError::RecoveryRequired);
        }
        let busy: i64 = sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
            .fetch_one(&self.store.pool)
            .await?
            .try_get(0)?;
        Ok(RotationReceipt {
            step: RotationStep::Activate,
            key_version: next.wrapping().key_version,
            rewrapped,
            log_truncated: busy == 0,
        })
    }
    /// Gives up a key that wraps nothing. Its file stays; its number is not reused.
    async fn abandon(
        &self,
        key: &ControllerKey,
        r: &OperatorRequest,
    ) -> Result<RotationReceipt, OperationError> {
        let mut tx = self.store.pool.begin_immediate().await?;
        let version = approved(&mut tx, key, r, RotationStep::Abandon).await?;
        one(sqlx::query("UPDATE controller_kek_versions SET state='abandoned' WHERE key_version=? AND state IN ('pending','staged')")
            .bind(version)
            .execute(&mut *tx)
            .await?
            .rows_affected())?;
        operator::event(
            &mut tx,
            &r.id,
            "key_rotation_abandoned",
            &key.coding_record_seal(b"ops/key-rotation-abandoned", &version.to_be_bytes()),
        )
        .await
        .map_err(|_| OperationError::Unauthorized)?;
        tx.commit().await?;
        Ok(RotationReceipt {
            step: RotationStep::Abandon,
            key_version: u64::try_from(version).map_err(|_| OperationError::Integrity)?,
            rewrapped: 0,
            log_truncated: false,
        })
    }
}
/// Makes a staged key authoritative and moves every data key to it, in the caller's
/// transaction. Nothing changes unless that transaction commits.
pub(super) async fn switch(
    c: &mut sqlx::SqliteConnection,
    bootstrap: &ControllerBootstrap,
    key: &ControllerKey,
    version: i64,
) -> Result<(ControllerKey, u64), OperationError> {
    // Overwrite freed page content, so no older wrapped key stays in the file.
    sqlx::query("PRAGMA secure_delete=ON")
        .execute(&mut *c)
        .await?;
    let next = key.with_kek(
        bootstrap
            .kek_in(c, key, version)
            .await
            .map_err(|_| OperationError::RecoveryRequired)?,
    );
    sqlx::query("UPDATE controller_kek_versions SET state='retired' WHERE state='active'")
        .execute(&mut *c)
        .await?;
    one(sqlx::query(
        "UPDATE controller_kek_versions SET state='active' WHERE key_version=? AND state='staged'",
    )
    .bind(version)
    .execute(&mut *c)
    .await?
    .rows_affected())?;
    checkpoint("rotation-switched");
    let rewrapped = rewrap::all(c, key, Some(&next))
        .await
        .map_err(|_| OperationError::Integrity)?;
    Ok((next, rewrapped))
}
/// The approved state must be exactly the current one, inside the writer transaction.
async fn approved(
    c: &mut sqlx::SqliteConnection,
    key: &ControllerKey,
    r: &OperatorRequest,
    step: RotationStep,
) -> Result<i64, OperationError> {
    let mut expected = payload(c, key, step).await?;
    let version = expected["key_version"]
        .as_i64()
        .ok_or(OperationError::Integrity)?;
    expected["restore_checkpoint"] = r.payload["restore_checkpoint"].clone();
    if r.payload != expected {
        return Err(OperationError::Unauthorized);
    }
    Ok(version)
}
#[cfg(test)]
fn checkpoint(s: &str) {
    super::tests::checkpoint(s)
}
#[cfg(not(test))]
fn checkpoint(_: &str) {}
