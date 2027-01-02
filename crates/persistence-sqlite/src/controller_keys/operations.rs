//! Restricted controller-host operations. No HTTP administration or execution activation.
use super::{ControllerBootstrap, ControllerKey};
use crate::PlanStore;
use serde::{Deserialize, Serialize};
use std::{
    fmt,
    path::{Path, PathBuf},
};
mod activity;
mod backup;
mod config;
mod envelope;
pub(crate) mod files;
mod github_intake;
mod host_checks;
mod model_intake;
#[cfg(feature = "offline-validation")]
mod offline;
mod offsite;
pub(crate) mod operator;
mod qualification;
mod recovery;
pub(crate) mod release;
mod rotation;
pub use qualification::{
    AccountInspection, ExposureInspection, QualificationInspection, QualificationRevocation,
};
mod service;
pub use backup::{
    BackupClass, BackupDestination, BackupManifest, BackupReceipt, FilesystemDestination,
};
pub use config::{
    ActivityConfig, ActivityTarget, DeploymentConfig, ReverseProxy, WorkerListenerConfig,
};
pub use github_intake::{GitHubAppIntake, GitHubAppReferences, StoredVersions};
pub use host_checks::{DirectoryCheck, SqliteCheck, StorageCheck, TlsCheck, WorkerTlsCheck};
#[cfg(test)]
pub(in crate::controller_keys) use model_intake::api_key;
pub use model_intake::{ModelKeyIntake, ModelKeyReference};
pub use offsite::{OffsiteConfig, OffsitePoint, OffsiteReceipt};
pub use operator::{EnrollmentSpec, HostOperator, OperatorRequest, SignedEnrollment};
pub use recovery::RestoreReceipt;
pub use rotation::{RotationReceipt, RotationStep};
pub use service::asset_digest;
pub use service::{ControllerService, Readiness};
use sha2::{Digest, Sha256};
use sqlx::Row;
use zeroize::Zeroizing;

pub(super) fn now() -> Result<i64, OperationError> {
    crate::finance::now().map_err(|_| OperationError::Unavailable)
}
pub(super) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
pub(super) fn random_id() -> Result<String, OperationError> {
    let mut b = [0; 32];
    getrandom::fill(&mut b).map_err(|_| OperationError::Unavailable)?;
    Ok(hex(&b))
}
pub(super) fn canonical<T: Serialize>(v: &T) -> Result<Vec<u8>, OperationError> {
    serde_json::to_vec(v).map_err(|_| OperationError::Integrity)
}
pub(super) fn one(n: u64) -> Result<(), OperationError> {
    if n == 1 {
        Ok(())
    } else {
        Err(OperationError::Storage)
    }
}

/// The restore guard of one project. A hold ends only through the project Owner's exact
/// release of every hold (see [`release`]); no command, option or configuration ends it.
pub(crate) async fn external_authority_available(
    c: &mut sqlx::SqliteConnection,
    project: &rolvya_domain::ids::ProjectId,
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar("SELECT NOT EXISTS(SELECT 1 FROM controller_restore_holds h WHERE NOT EXISTS(SELECT 1 FROM controller_restore_releases r WHERE r.restore_id=h.restore_id AND r.project_id=?))")
        .bind(project.as_str())
        .fetch_one(c)
        .await
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OperationError {
    InvalidConfiguration,
    UnsafeFilesystem,
    Unauthorized,
    Conflict,
    Unavailable,
    Storage,
    Integrity,
    ResourceLimit,
    RecoveryRequired,
}
impl fmt::Display for OperationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "controller operation: {self:?}")
    }
}
impl std::error::Error for OperationError {}
impl From<sqlx::Error> for OperationError {
    fn from(_: sqlx::Error) -> Self {
        Self::Storage
    }
}
impl From<crate::StoreError> for OperationError {
    fn from(_: crate::StoreError) -> Self {
        Self::Integrity
    }
}

#[cfg(test)]
pub(in crate::controller_keys) mod tests;
