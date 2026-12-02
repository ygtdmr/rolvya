//! RC-06 host side of the activity archive: local storage and signing.
use super::files::PrivateDirectory;
use super::*;
use crate::controller_keys::activity::{
    ActivityArchive, ActivityError, ActivitySigner, ActivityStore, MigrationReport, Pace,
    ProjectReport,
};
use rolvya_domain::ids::ProjectId;
use std::{future::Future, pin::Pin, sync::Arc};

/// A checkpoint older than this leaves recent activity unprotected for too long.
const STALE_SECONDS: i64 = 48 * 3600;

impl From<ActivityError> for OperationError {
    fn from(e: ActivityError) -> Self {
        match e {
            ActivityError::Unverified(_) => Self::Integrity,
            ActivityError::Conflict => Self::Conflict,
            ActivityError::Storage | ActivityError::Throttled(_) => Self::Storage,
            ActivityError::ResourceLimit => Self::ResourceLimit,
        }
    }
}
/// A protected local directory. Its administrator can replace its content, so it is
/// never reported as independently protected.
pub(super) struct DirectoryStore(PrivateDirectory);
impl DirectoryStore {
    pub(super) fn open(path: &Path) -> Result<Self, OperationError> {
        Ok(Self(PrivateDirectory::open(path)?))
    }
    fn put(&self, name: &str, bytes: &[u8]) -> Result<(), OperationError> {
        // Left by an interrupted run; the caller holds the only writer lock.
        let pending = format!(".{name}.pending");
        if self.0.present(&pending)? {
            self.0.remove(&pending)?;
        }
        if self.0.present(name)? {
            return if self.0.read(name, bytes.len())?.as_slice() == bytes {
                Ok(())
            } else {
                Err(OperationError::Conflict)
            };
        }
        self.0.publish(name, bytes)
    }
}
impl ActivityStore for DirectoryStore {
    fn put_new<'a>(
        &'a self,
        name: &'a str,
        bytes: &'a [u8],
    ) -> Pin<Box<dyn Future<Output = Result<(), ActivityError>> + Send + 'a>> {
        Box::pin(async move {
            self.put(name, bytes).map_err(|e| match e {
                // A present object of another size or content.
                OperationError::Conflict | OperationError::ResourceLimit => ActivityError::Conflict,
                _ => ActivityError::Storage,
            })
        })
    }
    fn get<'a>(
        &'a self,
        name: &'a str,
        limit: usize,
    ) -> Pin<Box<dyn Future<Output = Result<Option<Vec<u8>>, ActivityError>> + Send + 'a>> {
        Box::pin(async move {
            if !self.0.present(name).map_err(|_| ActivityError::Storage)? {
                return Ok(None);
            }
            match self.0.read(name, limit) {
                Ok(bytes) => Ok(Some(bytes.to_vec())),
                Err(OperationError::ResourceLimit) => {
                    Err(ActivityError::Unverified("object_oversized"))
                }
                Err(_) => Err(ActivityError::Storage),
            }
        })
    }
    fn independently_protected(&self) -> bool {
        false
    }
}

/// Real time; the run itself waits, so no worker or service capacity is held.
struct HostPace;
const HOST_WAIT_SECONDS: i64 = 60;
impl Pace for HostPace {
    fn now(&self) -> i64 {
        now().unwrap_or(i64::MAX)
    }
    fn jitter(&self, base: i64) -> i64 {
        let bound = crate::controller_keys::activity::storage::jitter_bound(base);
        let mut b = [0u8; 8];
        if bound <= 0
            || ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut b).is_err()
        {
            return 0;
        }
        (u64::from_be_bytes(b) % (bound as u64 + 1)) as i64
    }
    fn wait(&self, until: i64) -> Pin<Box<dyn Future<Output = bool> + Send + '_>> {
        Box::pin(async move {
            let left = until.saturating_sub(self.now());
            if left > HOST_WAIT_SECONDS {
                return false;
            }
            if left > 0 {
                tokio::time::sleep(std::time::Duration::from_secs(left as u64)).await;
            }
            true
        })
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivityReport {
    pub verified: bool,
    pub independently_protected: bool,
    pub projects: Vec<ProjectReport>,
}

impl HostOperator {
    /// A new signing seed and its public key, each in a new restricted file.
    /// Returns the digest to place in the configuration.
    pub fn generate_activity_key(seed: &Path, public: &Path) -> Result<String, OperationError> {
        Self::generate_protection_secret(seed)?;
        let signer = ActivitySigner::from_seed(&files::private_file(seed, 32)?)?;
        let directory =
            PrivateDirectory::open(public.parent().ok_or(OperationError::UnsafeFilesystem)?)?;
        directory.publish(
            public
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or(OperationError::UnsafeFilesystem)?,
            &signer.public(),
        )?;
        Ok(hex(&Sha256::digest(signer.public())))
    }
    /// The configured archive, without any private key.
    pub(super) async fn activity(&self) -> Result<Option<Arc<ActivityArchive>>, OperationError> {
        let Some(c) = &self.config.activity else {
            return Ok(None);
        };
        let public = files::private_file(&c.public_key, 32)?;
        if hex(&Sha256::digest(&public)) != c.public_key_sha256 {
            return Err(OperationError::Unauthorized);
        }
        let key = self
            .bootstrap
            .load_existing()
            .await
            .map_err(|_| OperationError::RecoveryRequired)?;
        let mut archive = ActivityArchive::new(
            Arc::new(DirectoryStore::open(&c.archive)?),
            Arc::new(DirectoryStore::open(&c.checkpoints)?),
            public.to_vec(),
            &key,
        );
        for t in &c.targets {
            archive = archive.with_target(
                &t.id,
                Arc::new(DirectoryStore::open(&t.archive)?),
                Arc::new(DirectoryStore::open(&t.checkpoints)?),
            )?;
        }
        Ok(Some(Arc::new(archive)))
    }
    /// RC-07: continues every Owner-approved migration of archive history between
    /// allowed targets. Waits for an approved retry delay of at most one minute;
    /// a longer wait ends the run, and the next scheduled run resumes.
    pub async fn migrate_activity(&self) -> Result<Vec<MigrationReport>, OperationError> {
        self.config.validate_host()?;
        let c = self
            .config
            .activity
            .as_ref()
            .ok_or(OperationError::InvalidConfiguration)?;
        let archive = self
            .activity()
            .await?
            .ok_or(OperationError::InvalidConfiguration)?;
        let directory = PrivateDirectory::open(&c.checkpoints)?;
        let _lock = directory.lock()?;
        archive
            .migrate(&self.store, &HostPace)
            .await
            .map_err(|e| match e {
                // A restore hold: nothing external runs until it is reconciled.
                ActivityError::Conflict => OperationError::RecoveryRequired,
                e => e.into(),
            })
    }
    async fn activity_projects(&self) -> Result<Vec<ProjectId>, OperationError> {
        sqlx::query_scalar::<_, String>("SELECT project_id FROM projects ORDER BY project_id")
            .fetch_all(&self.store.pool)
            .await?
            .into_iter()
            .map(|p| ProjectId::new(p).map_err(|_| OperationError::Integrity))
            .collect()
    }
    /// Copies and signs new activity of every project. `seed` is read here and only
    /// here; it must be outside every configured directory. One project's failure
    /// does not stop the others, and any failure is the result.
    pub async fn archive_activity(&self, seed: &Path) -> Result<usize, OperationError> {
        self.config.validate_host()?;
        let c = self
            .config
            .activity
            .as_ref()
            .ok_or(OperationError::InvalidConfiguration)?;
        let parent = seed.parent().ok_or(OperationError::UnsafeFilesystem)?;
        if self
            .config
            .protected_directories()?
            .iter()
            .any(|d| parent.starts_with(d) || d.starts_with(parent))
        {
            return Err(OperationError::UnsafeFilesystem);
        }
        let archive = self
            .activity()
            .await?
            .ok_or(OperationError::InvalidConfiguration)?;
        let directory = PrivateDirectory::open(&c.checkpoints)?;
        let _lock = directory.lock()?;
        let signer = ActivitySigner::from_seed(&files::private_file(seed, 32)?)?;
        let mut created = 0;
        let mut failure = None;
        for project in self.activity_projects().await? {
            match archive
                .archive(&self.store, &project, &signer, now()?)
                .await
            {
                Ok(n) => created += n,
                Err(e) => failure = Some(e),
            }
        }
        failure.map_or(Ok(created), |e| Err(e.into()))
    }
    pub async fn verify_activity(&self) -> Result<ActivityReport, OperationError> {
        self.config.validate_host()?;
        let archive = self
            .activity()
            .await?
            .ok_or(OperationError::InvalidConfiguration)?;
        let mut projects = Vec::new();
        for project in self.activity_projects().await? {
            projects.push(archive.verify(&self.store, &project).await?);
        }
        Ok(ActivityReport {
            verified: projects.iter().all(|p| p.problems.is_empty()),
            independently_protected: archive.independently_protected(),
            projects,
        })
    }
    /// Shown by readiness. It states freshness, not verification.
    pub(super) async fn activity_state(&self) -> Result<&'static str, OperationError> {
        if self.config.activity.is_none() {
            return Ok("not_configured");
        }
        let latest: Option<i64> =
            sqlx::query_scalar("SELECT max(recorded_at) FROM activity_checkpoints")
                .fetch_one(&self.store.pool)
                .await?;
        Ok(match latest {
            None => "never",
            Some(at) if now()?.saturating_sub(at) > STALE_SECONDS => "stale",
            Some(_) => "recent",
        })
    }
}
