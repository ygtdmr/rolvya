//! Guarded Linux controller-host bootstrap. No network, credential onboarding or recovery API.
//! Only an explicit trusted local setup policy may initialize; loading never generates keys.
use crate::BeginImmediate as _;
use crate::{PlanStore, RequestId, StoreError};
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;
use sqlx::Row;
use std::{
    fmt,
    path::{Path, PathBuf},
};
use zeroize::Zeroizing;
#[cfg(target_os = "linux")]
mod custody;
#[cfg(test)]
mod tests;

pub mod activity;
pub mod github_app;
pub mod human_auth;
pub mod operations;
pub mod provider_accounts;
pub mod qualification;
pub(in crate::controller_keys) mod rewrap;
pub mod secret_broker;
pub mod worker_auth;

const FORMAT: u32 = 1;
const KEY_VERSION: u64 = 1;
const HEADER: usize = 52;
const FILE_BYTES: usize = HEADER + 32;
const MAGIC: &[u8; 8] = b"ROLVYAK1";
const DOMAIN: &[u8] = b"rolvya/controller-key/installation-verifier/v1\0";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BootstrapError {
    NotAuthorized,
    NotInitialized,
    AlreadyInitialized,
    InitializationInProgress,
    InterruptedInstallation,
    MissingKey,
    InvalidKeyMaterial,
    InstallationMismatch,
    UnsafePath,
    InsecurePermissions,
    OwnershipMismatch,
    UnsupportedVersion,
    UnsupportedPlatform,
    UnsupportedFilesystem,
    RandomnessFailure,
    StorageFailure,
    DatabaseStateMismatch,
    RecoveryRequired,
}
impl fmt::Display for BootstrapError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Static categories only: no OS error, paths, SQL values, or secret-bearing buffers.
        write!(f, "controller bootstrap: {self:?}")
    }
}
impl std::error::Error for BootstrapError {}
impl From<sqlx::Error> for BootstrapError {
    fn from(_: sqlx::Error) -> Self {
        Self::DatabaseStateMismatch
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetupState {
    Fresh,
    Initializing,
    Initialized,
    Interrupted,
    RecoveryRequired,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallationIdentity([u8; 16]);
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyIdentifier([u8; 16]);
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyMetadata {
    pub installation: InstallationIdentity,
    pub key: KeyIdentifier,
    pub format_version: u32,
    pub key_version: u64,
}
/// Opaque, non-cloneable and non-serializable. S2-02 must add narrowly scoped crypto
/// operations inside this boundary, rather than exporting plaintext key bytes.
/// ```compile_fail
/// use rolvya_persistence_sqlite::controller_keys::ControllerKey;
/// fn export(key: &ControllerKey) { let _ = serde_json::to_string(key); }
/// ```
/// ```compile_fail
/// use rolvya_persistence_sqlite::controller_keys::ControllerKey;
/// fn export(key: &ControllerKey) { let _ = &key.material; }
/// ```
///
/// `metadata` and `material` are version 1: the installation identity, the HMAC
/// integrity root and the content origin of every envelope. They are never rotated.
/// `kek` is the active key-encryption key once a rotation was activated; until then
/// version 1 also wraps the data keys.
pub struct ControllerKey {
    metadata: KeyMetadata,
    material: Zeroizing<[u8; 32]>,
    kek: Option<WrappingKey>,
}
/// One rotated key-encryption key. It wraps data keys and has no other use.
struct WrappingKey {
    metadata: KeyMetadata,
    material: Zeroizing<[u8; 32]>,
}
impl ControllerKey {
    pub fn metadata(&self) -> &KeyMetadata {
        &self.metadata
    }
    /// The key version that currently wraps data keys.
    pub(crate) fn wrapping(&self) -> &KeyMetadata {
        self.kek.as_ref().map_or(&self.metadata, |k| &k.metadata)
    }
    fn wrapping_material(&self) -> &[u8; 32] {
        self.kek.as_ref().map_or(&self.material, |k| &k.material)
    }
    /// The same root with another key-encryption key.
    fn with_kek(&self, kek: WrappingKey) -> Self {
        Self {
            metadata: self.metadata.clone(),
            material: self.material.clone(),
            kek: Some(kek),
        }
    }
    pub(crate) fn coding_installation(&self) -> String {
        self.metadata
            .installation
            .0
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }
    // Fixed-domain internal integrity operation; no key bytes or general signer.
    pub(crate) fn coding_record_seal(&self, domain: &[u8], body: &[u8]) -> [u8; 32] {
        use hmac::{Hmac, KeyInit, Mac};
        use sha2::Sha256;
        let mut m = Hmac::<Sha256>::new_from_slice(&self.material[..]).expect("HMAC key length");
        for p in [
            b"rolvya/coding/v1".as_slice(),
            &self.metadata.installation.0,
            &self.metadata.key.0,
            &self.metadata.key_version.to_be_bytes(),
            domain,
            body,
        ] {
            m.update(&(p.len() as u64).to_be_bytes());
            m.update(p);
        }
        m.finalize().into_bytes().into()
    }
}
impl fmt::Debug for ControllerKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ControllerKey")
            .field("metadata", &self.metadata)
            .field("wrapping", self.wrapping())
            .finish_non_exhaustive()
    }
}
#[derive(Debug, Clone)]
pub struct InitializationRequest {
    request_id: RequestId,
}
impl InitializationRequest {
    pub fn new(request_id: RequestId) -> Self {
        Self { request_id }
    }
    pub fn request_id(&self) -> &RequestId {
        &self.request_id
    }
}
/// Implemented only by a trusted controller-host/offline setup command. A caller's
/// worker ID, HTTP request, configuration change or directory access is not Owner auth.
/// There is deliberately no permissive default implementation or synthetic grant here.
pub trait LocalSetupAuthorization {
    fn permits(&self, request: &InitializationRequest) -> bool;
}
#[derive(Debug, Clone, Copy)]
pub struct ServiceIdentity(u32);
impl ServiceIdentity {
    #[cfg(target_os = "linux")]
    pub fn current() -> Self {
        Self(rustix::process::geteuid().as_raw())
    }
    pub fn from_uid(uid: u32) -> Self {
        Self(uid)
    }
}
/// Deployment must supply all worker, web, image/export and backup roots as exclusions.
/// The actual database directory and repository ancestors are independently excluded.
/// The provisioned key directory must already exist with mode 0700 and expected owner.
pub struct ControllerBootstrap {
    store: PlanStore,
    database_path: PathBuf,
    #[cfg(target_os = "linux")]
    directory: custody::Directory,
    #[cfg(test)]
    hook: Box<dyn Fn(Boundary) -> Result<(), BootstrapError> + Send + Sync>,
    #[cfg(test)]
    entropy: fn(&mut [u8]) -> Result<(), BootstrapError>,
}
impl ControllerKey {
    pub(crate) async fn coding_repository_current(
        &self,
        c: &mut sqlx::SqliteConnection,
        project: &rolvya_domain::ids::ProjectId,
        version: i64,
        context: &crate::orchestration::coding::CodingContext,
        now: i64,
    ) -> Result<(), crate::orchestration::OrchestrationError> {
        use crate::orchestration::OrchestrationError as E;
        let consent = github_app::consent::current(c, self, project, now)
            .await
            .map_err(|_| E::ScopeMismatch)?;
        if consent.version != version
            || consent.binding.repository != context.repository
            || context.paths.iter().any(|p| {
                !consent
                    .binding
                    .allowed_prefixes
                    .iter()
                    .any(|prefix| p.starts_with(prefix))
            })
        {
            return Err(E::ScopeMismatch);
        }
        Ok(())
    }
}
impl ControllerBootstrap {
    /// Opens R09 with protected coding-evidence verification. No production runner
    /// authority is installed; independent coding acceptance stays fail closed.
    pub async fn coding_coordinator(
        &self,
        project: &rolvya_domain::ids::ProjectId,
        policy: &impl crate::admission::SchedulerPolicy,
        limits: rolvya_plan_validator::Limits,
    ) -> Result<crate::orchestration::SyntheticCoordinator, crate::orchestration::OrchestrationError>
    {
        let key = self
            .load_existing()
            .await
            .map_err(|_| crate::orchestration::OrchestrationError::RecoveryRequired)?;
        let mut co = crate::orchestration::SyntheticCoordinator::open(
            self.store.clone(),
            project,
            policy,
            limits,
        )
        .await?;
        co.attach_coding_key(key);
        Ok(co)
    }
    pub async fn open(
        store: PlanStore,
        directory: &Path,
        owner: ServiceIdentity,
        excluded_roots: &[PathBuf],
    ) -> Result<Self, BootstrapError> {
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (store, directory, owner, excluded_roots);
            Err(BootstrapError::UnsupportedPlatform)
        }
        #[cfg(target_os = "linux")]
        {
            let rows = sqlx::query("PRAGMA database_list")
                .fetch_all(&store.pool)
                .await?;
            let database: String = rows
                .iter()
                .find(|r| r.get::<String, _>("name") == "main")
                .ok_or(BootstrapError::DatabaseStateMismatch)?
                .try_get("file")?;
            let mut excluded = excluded_roots.to_vec();
            excluded.push(
                Path::new(&database)
                    .parent()
                    .ok_or(BootstrapError::UnsafePath)?
                    .to_path_buf(),
            );
            let directory = custody::Directory::open(directory, owner, &excluded)?;
            Ok(Self {
                store,
                database_path: database.into(),
                directory,
                #[cfg(test)]
                hook: Box::new(|_| Ok(())),
                #[cfg(test)]
                entropy: |bytes| {
                    getrandom::fill(bytes).map_err(|_| BootstrapError::RandomnessFailure)
                },
            })
        }
    }
    pub async fn state(&self) -> Result<SetupState, BootstrapError> {
        #[cfg(not(target_os = "linux"))]
        {
            Err(BootstrapError::UnsupportedPlatform)
        }
        #[cfg(target_os = "linux")]
        {
            self.directory.validate()?;
            let directory = self.directory.reopen()?;
            let _lock = match directory.lock() {
                Ok(lock) => lock,
                Err(BootstrapError::InitializationInProgress) => {
                    return Ok(SetupState::Initializing);
                }
                Err(error) => return Err(error),
            };
            let state: String =
                sqlx::query_scalar("SELECT state FROM controller_installation WHERE singleton=1")
                    .fetch_one(&self.store.pool)
                    .await?;
            Ok(match state.as_str() {
                "fresh"
                    if !self.directory.has_material()?
                        && self.empty().await?
                        && self.fresh_identity_matches().await? =>
                {
                    SetupState::Fresh
                }
                "fresh" if !self.empty().await? || !self.fresh_identity_matches().await? => {
                    SetupState::RecoveryRequired
                }
                "fresh" | "pending" => SetupState::Interrupted,
                "ready" => {
                    self.load_existing().await?;
                    SetupState::Initialized
                }
                "recovery" => SetupState::RecoveryRequired,
                _ => return Err(BootstrapError::DatabaseStateMismatch),
            })
        }
    }
    async fn empty(&self) -> Result<bool, BootstrapError> {
        Ok(
            sqlx::query_scalar::<_, i64>("SELECT NOT EXISTS(SELECT 1 FROM projects)")
                .fetch_one(&self.store.pool)
                .await?
                == 1,
        )
    }
    #[cfg(target_os = "linux")]
    fn database_identity(&self) -> Result<[u8; 16], BootstrapError> {
        let directory = custody::Directory::open(
            self.database_path
                .parent()
                .ok_or(BootstrapError::UnsafePath)?,
            ServiceIdentity::current(),
            &[],
        )?;
        directory.file_identity(
            self.database_path
                .file_name()
                .ok_or(BootstrapError::UnsafePath)?,
        )
    }
    #[cfg(target_os = "linux")]
    async fn fresh_identity_matches(&self) -> Result<bool, BootstrapError> {
        let recorded: Option<Vec<u8>> = sqlx::query_scalar(
            "SELECT birth_identity FROM controller_installation WHERE singleton=1",
        )
        .fetch_one(&self.store.pool)
        .await?;
        Ok(recorded.as_deref() == Some(self.database_identity()?.as_slice()))
    }
    pub async fn load_existing(&self) -> Result<ControllerKey, BootstrapError> {
        #[cfg(not(target_os = "linux"))]
        {
            Err(BootstrapError::UnsupportedPlatform)
        }
        #[cfg(target_os = "linux")]
        {
            let row = sqlx::query("SELECT * FROM controller_installation WHERE singleton=1")
                .fetch_one(&self.store.pool)
                .await?;
            match row.try_get::<&str, _>("state")? {
                "ready" => {}
                "pending" => return Err(BootstrapError::InterruptedInstallation),
                "fresh"
                    if !self.directory.has_material()?
                        && self.empty().await?
                        && self.fresh_identity_matches().await? =>
                {
                    return Err(BootstrapError::NotInitialized);
                }
                _ => return Err(BootstrapError::RecoveryRequired),
            }
            let mut key = decode(&*self.directory.read(KEY_VERSION, |b| self.boundary(b))?)?;
            if key.metadata.installation.0.as_slice()
                != row.try_get::<Vec<u8>, _>("installation_id")?
                || key.metadata.key.0.as_slice() != row.try_get::<Vec<u8>, _>("key_id")?
                || i64::from(key.metadata.format_version)
                    != row.try_get::<i64, _>("format_version")?
                || key.metadata.key_version
                    != u64::try_from(row.try_get::<i64, _>("key_version")?)
                        .map_err(|_| BootstrapError::UnsupportedVersion)?
            {
                return Err(BootstrapError::InstallationMismatch);
            }
            verify(
                &key.metadata,
                &key.material,
                &row.try_get::<Vec<u8>, _>("verifier")?,
            )?;
            let active: Option<i64> = sqlx::query_scalar(
                "SELECT key_version FROM controller_kek_versions WHERE state='active'",
            )
            .fetch_optional(&self.store.pool)
            .await?;
            if let Some(version) = active {
                let mut c = self.store.pool.acquire().await?;
                key.kek = Some(self.kek_in(&mut c, &key, version).await?);
            }
            self.directory.validate()?;
            Ok(key)
        }
    }
    /// Reads one rotated key file and checks it against its recorded identity.
    #[cfg(target_os = "linux")]
    async fn kek_in(
        &self,
        c: &mut sqlx::SqliteConnection,
        root: &ControllerKey,
        version: i64,
    ) -> Result<WrappingKey, BootstrapError> {
        let row = sqlx::query(
            "SELECT key_id,verifier FROM controller_kek_versions WHERE key_version=? AND key_id IS NOT NULL",
        )
        .bind(version)
        .fetch_optional(c)
        .await?
        .ok_or(BootstrapError::DatabaseStateMismatch)?;
        let version = u64::try_from(version).map_err(|_| BootstrapError::UnsupportedVersion)?;
        let kek = self.kek_file(root, version)?;
        if kek.metadata.key.0.as_slice() != row.try_get::<Vec<u8>, _>("key_id")? {
            return Err(BootstrapError::InstallationMismatch);
        }
        verify(
            &kek.metadata,
            &kek.material,
            &row.try_get::<Vec<u8>, _>("verifier")?,
        )?;
        Ok(kek)
    }
    /// Reads one rotated key file whose identity is not recorded yet.
    #[cfg(target_os = "linux")]
    fn kek_file(&self, root: &ControllerKey, version: u64) -> Result<WrappingKey, BootstrapError> {
        let kek = decode_version(
            &*self.directory.read(version, |b| self.boundary(b))?,
            version,
        )?;
        if kek.metadata.installation != root.metadata.installation
            || kek.metadata.key == root.metadata.key
            || kek.material == root.material
        {
            return Err(BootstrapError::InstallationMismatch);
        }
        Ok(kek)
    }
    pub async fn initialize(
        &self,
        request: &InitializationRequest,
        authority: &impl LocalSetupAuthorization,
    ) -> Result<ControllerKey, BootstrapError> {
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (request, authority);
            Err(BootstrapError::UnsupportedPlatform)
        }
        #[cfg(target_os = "linux")]
        {
            if !authority.permits(request) {
                return Err(BootstrapError::NotAuthorized);
            }
            self.boundary(Boundary::BeforeSetup)?;
            // Separate file description per operation: flock must also exclude concurrent
            // setup calls using this same object, not just independently opened processes.
            let directory = self.directory.reopen()?;
            let _lock = directory.lock()?;
            self.boundary(Boundary::OwnershipAcquired)?;
            let mut tx = self.store.pool.begin_immediate().await?;
            let state: String =
                sqlx::query_scalar("SELECT state FROM controller_installation WHERE singleton=1")
                    .fetch_one(&mut *tx)
                    .await?;
            match state.as_str() {
                "ready" => return Err(BootstrapError::AlreadyInitialized),
                "pending" => return Err(BootstrapError::InterruptedInstallation),
                "fresh" => {}
                _ => return Err(BootstrapError::RecoveryRequired),
            }
            let recorded: Vec<u8> = sqlx::query_scalar(
                "SELECT birth_identity FROM controller_installation WHERE singleton=1",
            )
            .fetch_one(&mut *tx)
            .await?;
            if recorded.as_slice() != self.database_identity()?.as_slice() {
                return Err(BootstrapError::RecoveryRequired);
            }
            if directory.has_material()? {
                return Err(BootstrapError::InterruptedInstallation);
            }
            let count: i64 = sqlx::query_scalar("SELECT count(*) FROM projects")
                .fetch_one(&mut *tx)
                .await?;
            if count != 0 {
                return Err(BootstrapError::RecoveryRequired);
            }
            sqlx::query("UPDATE controller_installation SET state='pending',request_id=? WHERE singleton=1 AND state='fresh'")
                .bind(request.request_id.as_str()).execute(&mut *tx).await?;
            tx.commit().await?;
            let mut material = Zeroizing::new([0u8; 32]);
            self.boundary(Boundary::BeforeRandomness)?;
            self.fill_entropy(material.as_mut())?;
            let mut installation = [0u8; 16];
            let mut id = [0u8; 16];
            self.fill_entropy(&mut installation)?;
            self.fill_entropy(&mut id)?;
            let key = ControllerKey {
                material,
                metadata: KeyMetadata {
                    installation: InstallationIdentity(installation),
                    key: KeyIdentifier(id),
                    format_version: FORMAT,
                    key_version: KEY_VERSION,
                },
                kek: None,
            };
            self.boundary(Boundary::KeyGenerated)?;
            if !authority.permits(request) {
                return Err(BootstrapError::NotAuthorized);
            }
            directory.publish(KEY_VERSION, &encode(&key), |b| self.boundary(b))?;
            self.boundary(Boundary::Published)?;
            directory.validate()?;
            if !authority.permits(request) {
                return Err(BootstrapError::NotAuthorized);
            }
            let verifier = verifier(&key.metadata, &key.material)?
                .finalize()
                .into_bytes();
            let mut tx = self.store.pool.begin_immediate().await?;
            let changed = sqlx::query("UPDATE controller_installation SET state='ready',installation_id=?,key_id=?,format_version=?,key_version=?,verifier=? WHERE singleton=1 AND state='pending' AND request_id=?")
                .bind(key.metadata.installation.0.as_slice()).bind(key.metadata.key.0.as_slice())
                .bind(i64::from(FORMAT)).bind(1i64).bind(verifier.as_slice())
                .bind(request.request_id.as_str()).execute(&mut *tx).await?.rows_affected();
            if changed != 1 {
                return Err(BootstrapError::DatabaseStateMismatch);
            }
            self.boundary(Boundary::BeforeStateCommit)?;
            tx.commit().await?;
            self.boundary(Boundary::StateCommitted)?;
            directory.validate()?;
            // Read the published descriptor again; verify persistence instead of returning
            // a generated key while the configured pathname refers to something else.
            let loaded = self.load_existing().await?;
            self.boundary(Boundary::BeforeAcknowledgement)?;
            Ok(loaded)
        }
    }
    fn fill_entropy(&self, bytes: &mut [u8]) -> Result<(), BootstrapError> {
        #[cfg(test)]
        {
            (self.entropy)(bytes)
        }
        #[cfg(not(test))]
        {
            getrandom::fill(bytes).map_err(|_| BootstrapError::RandomnessFailure)
        }
    }
    fn boundary(&self, boundary: Boundary) -> Result<(), BootstrapError> {
        #[cfg(test)]
        {
            (self.hook)(boundary)
        }
        #[cfg(not(test))]
        {
            let _ = boundary;
            Ok(())
        }
    }
}
// Internal checkpoints have no caller-selectable fault behavior in production.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Boundary {
    ReadOpened,
    ReadComplete,
    BeforeSetup,
    OwnershipAcquired,
    BeforeRandomness,
    KeyGenerated,
    TemporaryCreated,
    ContentsWritten,
    FileSynced,
    BeforePublication,
    Published,
    BeforeStateCommit,
    StateCommitted,
    BeforeAcknowledgement,
}
// Retained exclusively-created file and protected parent, verified before SQLx
// opens the pathname and again before eligibility is recorded.
pub(super) struct DatabaseBirth {
    #[cfg(target_os = "linux")]
    directory: custody::Directory,
    file: std::fs::File,
    path: PathBuf,
}
pub(super) fn new_database_guard(path: &Path, file: std::fs::File) -> Option<DatabaseBirth> {
    #[cfg(target_os = "linux")]
    {
        let directory =
            custody::Directory::open(path.parent()?, ServiceIdentity::current(), &[]).ok()?;
        if !directory.matches_file(path.file_name()?, &file).ok()? {
            return None;
        }
        file.sync_all().ok()?;
        directory.sync().ok()?;
        Some(DatabaseBirth {
            directory,
            file,
            path: path.to_path_buf(),
        })
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (path, file);
        None
    }
}
pub(super) async fn mark_new_database(
    store: &PlanStore,
    birth: &DatabaseBirth,
) -> Result<(), StoreError> {
    #[cfg(target_os = "linux")]
    {
        if !birth
            .directory
            .matches_file(
                birth.path.file_name().ok_or(StoreError::InvalidPath)?,
                &birth.file,
            )
            .map_err(|_| StoreError::InvalidPath)?
        {
            return Err(StoreError::InvalidPath);
        }
        sqlx::query("UPDATE controller_installation SET state='fresh',birth_identity=? WHERE singleton=1 AND state='recovery' AND NOT EXISTS(SELECT 1 FROM projects)")
            .bind(birth.directory.file_identity(birth.path.file_name().ok_or(StoreError::InvalidPath)?).map_err(|_|StoreError::InvalidPath)?.as_slice())
            .execute(&store.pool).await?;
        Ok(())
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (store, birth);
        Ok(())
    }
}
fn header(metadata: &KeyMetadata) -> [u8; HEADER] {
    let mut b = [0u8; HEADER];
    b[..8].copy_from_slice(MAGIC);
    b[8..12].copy_from_slice(&metadata.format_version.to_be_bytes());
    b[12..28].copy_from_slice(&metadata.installation.0);
    b[28..44].copy_from_slice(&metadata.key.0);
    b[44..52].copy_from_slice(&metadata.key_version.to_be_bytes());
    b
}
fn encode(key: &ControllerKey) -> Zeroizing<[u8; FILE_BYTES]> {
    encode_parts(&key.metadata, &key.material)
}
fn encode_parts(metadata: &KeyMetadata, material: &[u8; 32]) -> Zeroizing<[u8; FILE_BYTES]> {
    let mut b = Zeroizing::new([0u8; FILE_BYTES]);
    b[..HEADER].copy_from_slice(&header(metadata));
    b[HEADER..].copy_from_slice(material);
    b
}
fn decode(bytes: &[u8; FILE_BYTES]) -> Result<ControllerKey, BootstrapError> {
    let WrappingKey { metadata, material } = decode_version(bytes, KEY_VERSION)?;
    Ok(ControllerKey {
        metadata,
        material,
        kek: None,
    })
}
fn decode_version(bytes: &[u8; FILE_BYTES], expected: u64) -> Result<WrappingKey, BootstrapError> {
    if &bytes[..8] != MAGIC {
        return Err(BootstrapError::InvalidKeyMaterial);
    }
    let format = u32::from_be_bytes(
        bytes[8..12]
            .try_into()
            .map_err(|_| BootstrapError::InvalidKeyMaterial)?,
    );
    let version = u64::from_be_bytes(
        bytes[44..52]
            .try_into()
            .map_err(|_| BootstrapError::InvalidKeyMaterial)?,
    );
    if format != FORMAT || version != expected {
        return Err(BootstrapError::UnsupportedVersion);
    }
    let mut material = Zeroizing::new([0u8; 32]);
    material.copy_from_slice(&bytes[HEADER..]);
    Ok(WrappingKey {
        material,
        metadata: KeyMetadata {
            installation: InstallationIdentity(
                bytes[12..28]
                    .try_into()
                    .map_err(|_| BootstrapError::InvalidKeyMaterial)?,
            ),
            key: KeyIdentifier(
                bytes[28..44]
                    .try_into()
                    .map_err(|_| BootstrapError::InvalidKeyMaterial)?,
            ),
            format_version: format,
            key_version: version,
        },
    })
}
/// Nonsecret proof that a key file holds the recorded key.
fn verifier(metadata: &KeyMetadata, material: &[u8; 32]) -> Result<Hmac<Sha256>, BootstrapError> {
    let mut mac =
        Hmac::<Sha256>::new_from_slice(material).map_err(|_| BootstrapError::InvalidKeyMaterial)?;
    mac.update(DOMAIN);
    mac.update(&header(metadata));
    Ok(mac)
}
fn verify(
    metadata: &KeyMetadata,
    material: &[u8; 32],
    recorded: &[u8],
) -> Result<(), BootstrapError> {
    verifier(metadata, material)?
        .verify_slice(recorded)
        .map_err(|_| BootstrapError::InstallationMismatch)
}
