//! PROD-01 host checks. `check-tls` verifies renewed certificate files before the service
//! restarts on them; `qualify-storage` records evidence about the authoritative storage.
//! Neither command opens the controller database or changes controller state.
use super::files::PrivateDirectory;
use super::*;
use crate::controller_keys::worker_auth::https::tls::ServerIdentity;
use sqlx::{ConnectOptions, Connection};
use std::time::Instant;

/// Report renewal as due within 30 days of expiry, the usual ACME renewal point.
pub(super) const RENEWAL_WINDOW_SECONDS: i64 = 30 * 86400;
/// Mount options that defeat durable writes or make the directory unusable.
const UNSAFE_OPTIONS: [&str; 3] = ["ro", "nobarrier", "barrier=0"];

#[derive(Debug, Serialize)]
pub struct TlsCheck {
    pub version: u32,
    pub host: String,
    pub chain_certificates: usize,
    /// Last second (Unix time) at which the whole chain still verifies.
    pub valid_until: i64,
    pub remaining_seconds: i64,
    pub renewal_due: bool,
    /// The worker listener's own certificate, if one is configured.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worker_listener: Option<WorkerTlsCheck>,
}
#[derive(Debug, Serialize)]
pub struct WorkerTlsCheck {
    pub host: String,
    pub valid_until: i64,
    pub remaining_seconds: i64,
}
#[derive(Debug, Serialize)]
pub struct StorageCheck {
    pub version: u32,
    pub directories: Vec<DirectoryCheck>,
    pub sqlite_wal: SqliteCheck,
    /// A software probe cannot prove durability across power loss. That needs the host
    /// provider's storage guarantee, recorded separately by the operator.
    pub power_loss_verified: bool,
    pub qualified: bool,
}
#[derive(Debug, Serialize)]
pub struct DirectoryCheck {
    pub role: &'static str,
    /// Filesystem type as the kernel reports it for the containing mount.
    pub filesystem: Option<String>,
    /// Recognized persistent ext4, XFS or Btrfs, as `serve` requires.
    pub persistent: bool,
    pub mount_options: Vec<String>,
    pub unsafe_options: Vec<String>,
    /// Exclusive write, file fsync, no-replace rename and directory fsync, then readback.
    pub durable_publish_micros: u64,
    pub ok: bool,
}
#[derive(Debug, Serialize)]
pub struct SqliteCheck {
    pub journal_mode: String,
    pub synchronous_full: bool,
    pub commit_micros: u64,
    pub ok: bool,
}

impl HostOperator {
    /// Verifies the configured certificate chain and key exactly as `serve` would, without
    /// a listener, and reports when they expire. Run it after renewal and before a restart.
    pub fn check_tls(config: &DeploymentConfig) -> Result<TlsCheck, OperationError> {
        config.validate_host()?;
        if config.is_offline_validation() {
            return Err(OperationError::InvalidConfiguration);
        }
        let (chain, key, host) = service::tls_files(config)?;
        let chain_certificates = chain.len();
        let until = if config.reverse_proxy.is_some() {
            ServerIdentity::own_validity(&chain, key, &host)
        } else {
            ServerIdentity::public_validity(&chain, key, &host)
        }
        .map_err(|_| OperationError::Unauthorized)?;
        let valid_until = i64::try_from(until).map_err(|_| OperationError::Integrity)?;
        let remaining_seconds = valid_until - now()?;
        let worker_listener = match &config.worker_listener {
            Some(worker) => {
                let (chain, key, host) = service::worker_tls_files(worker)?;
                let until = ServerIdentity::own_validity(&chain, key, &host)
                    .map_err(|_| OperationError::Unauthorized)?;
                let valid_until = i64::try_from(until).map_err(|_| OperationError::Integrity)?;
                Some(WorkerTlsCheck {
                    host,
                    valid_until,
                    remaining_seconds: valid_until - now()?,
                })
            }
            None => None,
        };
        Ok(TlsCheck {
            version: 1,
            host,
            chain_certificates,
            valid_until,
            remaining_seconds,
            renewal_due: remaining_seconds <= RENEWAL_WINDOW_SECONDS,
            worker_listener,
        })
    }
    /// Probes every authoritative directory and a WAL-mode SQLite commit in the database
    /// directory. Probe files use fresh random names and are removed afterwards.
    pub async fn qualify_storage(
        config: &DeploymentConfig,
    ) -> Result<StorageCheck, OperationError> {
        config.validate_host()?;
        let mounts = std::fs::read_to_string("/proc/self/mountinfo")
            .map_err(|_| OperationError::UnsafeFilesystem)?;
        let invalid = OperationError::InvalidConfiguration;
        let database = config.database.parent().ok_or(invalid)?;
        let roles = [
            ("database", database),
            ("custody", config.custody.as_path()),
            ("scratch", config.scratch.as_path()),
            ("backup_destination", config.backup_destination.as_path()),
            ("backup_key", config.backup_key.parent().ok_or(invalid)?),
        ];
        let mut directories = Vec::new();
        for (role, path) in roles {
            directories.push(directory(role, path, &mounts)?);
        }
        let sqlite_wal = sqlite(&PrivateDirectory::open(database)?).await?;
        let qualified = sqlite_wal.ok && directories.iter().all(|d| d.ok);
        Ok(StorageCheck {
            version: 1,
            directories,
            sqlite_wal,
            power_loss_verified: false,
            qualified,
        })
    }
}
pub(super) fn directory(
    role: &'static str,
    path: &Path,
    mounts: &str,
) -> Result<DirectoryCheck, OperationError> {
    let dir = PrivateDirectory::open(path)?;
    let persistent = dir.persistent()?;
    let (filesystem, mount_options) = match mount(mounts, path) {
        Some((kind, options)) => (Some(kind), options),
        None => (None, Vec::new()),
    };
    let unsafe_options: Vec<String> = mount_options
        .iter()
        .filter(|o| UNSAFE_OPTIONS.contains(&o.as_str()))
        .cloned()
        .collect();
    let name = format!("storage-probe-{}", random_id()?);
    let mut bytes = vec![0; 4096];
    getrandom::fill(&mut bytes).map_err(|_| OperationError::Unavailable)?;
    let started = Instant::now();
    dir.publish(&name, &bytes)?;
    let durable_publish_micros = micros(started);
    let back = dir.read(&name, bytes.len());
    let removed = dir.remove(&name);
    let readback = matches!(&back, Ok(b) if **b == bytes);
    removed?;
    Ok(DirectoryCheck {
        role,
        ok: persistent && filesystem.is_some() && unsafe_options.is_empty() && readback,
        filesystem,
        persistent,
        mount_options,
        unsafe_options,
        durable_publish_micros,
    })
}
async fn sqlite(dir: &PrivateDirectory) -> Result<SqliteCheck, OperationError> {
    let name = format!("storage-probe-{}.sqlite", random_id()?);
    // Created private first, so SQLite's journal files inherit the restricted mode.
    dir.publish(&name, &[])?;
    let result = commit(&dir.path.join(&name)).await;
    let mut cleanup = Ok(());
    for file in [format!("{name}-wal"), format!("{name}-shm"), name] {
        if dir.present(&file)? {
            cleanup = cleanup.and(dir.remove(&file));
        }
    }
    let check = result?;
    cleanup?;
    Ok(check)
}
async fn commit(path: &Path) -> Result<SqliteCheck, OperationError> {
    let mut c = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(false)
        .journal_mode(sqlx::sqlite::SqliteJournalMode::Wal)
        .synchronous(sqlx::sqlite::SqliteSynchronous::Full)
        .disable_statement_logging()
        .connect()
        .await?;
    sqlx::query("CREATE TABLE probe(id INTEGER PRIMARY KEY, value BLOB NOT NULL)")
        .execute(&mut c)
        .await?;
    let started = Instant::now();
    let mut tx = c.begin().await?;
    sqlx::query("INSERT INTO probe(value) VALUES(randomblob(4096))")
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    let commit_micros = micros(started);
    let journal_mode: String = sqlx::query_scalar("PRAGMA journal_mode")
        .fetch_one(&mut c)
        .await?;
    let synchronous: i64 = sqlx::query_scalar("PRAGMA synchronous")
        .fetch_one(&mut c)
        .await?;
    sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
        .execute(&mut c)
        .await?;
    let integrity: Vec<String> = sqlx::query_scalar("PRAGMA integrity_check")
        .fetch_all(&mut c)
        .await?;
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM probe")
        .fetch_one(&mut c)
        .await?;
    c.close().await?;
    // SQLite reports FULL as 2.
    let synchronous_full = synchronous == 2;
    Ok(SqliteCheck {
        ok: sqlite_ok(&journal_mode, synchronous_full, &integrity, rows),
        journal_mode,
        synchronous_full,
        commit_micros,
    })
}
pub(super) fn sqlite_ok(
    journal_mode: &str,
    synchronous_full: bool,
    integrity: &[String],
    rows: i64,
) -> bool {
    journal_mode == "wal" && synchronous_full && integrity == ["ok"] && rows == 1
}
fn micros(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX)
}
/// The filesystem type and combined mount and superblock options of the mount that holds
/// `path`, from `/proc/self/mountinfo` (the longest matching mount point wins).
pub(super) fn mount(mountinfo: &str, path: &Path) -> Option<(String, Vec<String>)> {
    let mut best: Option<(usize, String, Vec<String>)> = None;
    for line in mountinfo.lines() {
        let (left, right) = line.split_once(" - ")?;
        let left: Vec<&str> = left.split(' ').collect();
        let right: Vec<&str> = right.split(' ').collect();
        let (Some(point), Some(options), Some(kind), Some(extra)) =
            (left.get(4), left.get(5), right.first(), right.get(2))
        else {
            return None;
        };
        let point = unescape(point);
        if !path.starts_with(&point) {
            continue;
        }
        let depth = Path::new(&point).components().count();
        if best.as_ref().is_some_and(|(d, _, _)| *d >= depth) {
            continue;
        }
        let mut all: Vec<String> = options.split(',').map(str::to_owned).collect();
        for o in extra.split(',') {
            if !all.iter().any(|a| a == o) {
                all.push(o.to_owned());
            }
        }
        best = Some((depth, (*kind).to_owned(), all));
    }
    best.map(|(_, kind, options)| (kind, options))
}
/// mountinfo escapes space, tab, newline and backslash as three octal digits.
fn unescape(field: &str) -> String {
    let bytes = field.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\'
            && i + 3 < bytes.len()
            && (b'0'..=b'3').contains(&bytes[i + 1])
            && bytes[i + 2..i + 4]
                .iter()
                .all(|b| (b'0'..=b'7').contains(b))
        {
            out.push(
                (bytes[i + 1] - b'0') * 64 + (bytes[i + 2] - b'0') * 8 + (bytes[i + 3] - b'0'),
            );
            i += 4;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}
