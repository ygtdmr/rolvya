use super::super::{
    human_auth::sessions::https::{BrowserAssets, HumanBrowserServer, asset_kind},
    worker_auth::https::{HttpsWorkerServer, tls::ServerIdentity},
};
use super::*;
use crate::orchestration::planning::PlanningAuthority;
use crate::orchestration::runtime::{
    ClosedRuntime, RuntimeAuthority, RuntimeClock, RuntimeConfig, RuntimeExit, RuntimeMode,
    RuntimeSupervisor,
};
use std::{future::Future, time::Duration};
/// Starts the control loop on the service's stop signal; returns its mode and task.
type RuntimeLauncher = Box<
    dyn FnOnce(
            tokio::sync::watch::Receiver<bool>,
        ) -> (RuntimeMode, tokio::task::JoinHandle<RuntimeExit>)
        + Send,
>;
fn launcher<R: RuntimeAuthority, C: RuntimeClock>(
    supervisor: RuntimeSupervisor<R, C>,
) -> RuntimeLauncher {
    Box::new(move |stop| (supervisor.mode(), tokio::spawn(supervisor.run(stop))))
}
#[derive(Serialize)]
pub struct Readiness {
    pub version: u32,
    pub configuration_valid: bool,
    pub persistent_storage_qualified: bool,
    pub database_ready: bool,
    pub controller_key_loaded: bool,
    pub authentication_available: bool,
    pub browser_https_ready: bool,
    pub email_delivery_available: bool,
    pub backup_verified: bool,
    /// `not_configured`, `never`, `stale` or `recent`. Recorded copies, not a new check.
    pub offsite_backup: &'static str,
    pub restore_last_verified: bool,
    pub external_reconciliation_required: bool,
    pub worker_infrastructure_qualified: bool,
    pub provider_entitlement_verified: bool,
    pub financial_hard_gate_ready: bool,
    pub billable_execution_allowed: bool,
    /// Durable heartbeat of the installed control loop, read independently.
    pub control_loop_running: bool,
    pub control_loop_mode: Option<String>,
    /// `not_configured`, `never`, `stale` or `recent`. Freshness, not verification.
    pub activity_checkpoint: &'static str,
    pub qualification_blockers: Vec<crate::controller_keys::qualification::Domain>,
}
pub struct ControllerService {
    operator: HostOperator,
    server: std::sync::Arc<HumanBrowserServer>,
    runtime: RuntimeLauncher,
    /// ADR 0057; admits no worker.
    worker: Option<(std::sync::Arc<HttpsWorkerServer>, std::net::SocketAddr)>,
    /// RC-04 simulated worker infrastructure; absent from production builds.
    #[cfg(feature = "offline-validation")]
    fleet: Option<super::super::worker_auth::offline::OfflineFleet>,
}
impl ControllerService {
    /// Ordinary startup loads an existing current schema/key; no setup or migrations.
    pub async fn prepare(config: DeploymentConfig) -> Result<Self, OperationError> {
        // Independent of the CLI entry check, and of which build this is.
        if config.is_offline_validation() {
            return Err(OperationError::InvalidConfiguration);
        }
        config.validate_host()?;
        if !persistent_storage(&config)? {
            return Err(OperationError::UnsafeFilesystem);
        }
        let operator = HostOperator::open_existing(config).await?;
        let key = operator
            .bootstrap
            .load_existing()
            .await
            .map_err(|_| OperationError::RecoveryRequired)?;
        drop(key);
        let assets = validated_assets(&operator.config).await?;
        let identity = tls_identity(&operator.config)?;
        Self::build(operator, identity, assets, None, None)
            .await?
            .with_worker_listener()
            .await
    }
    /// ADR 0057: adds the configured worker listener, if any.
    pub(super) async fn with_worker_listener(mut self) -> Result<Self, OperationError> {
        let config = &self.operator.config;
        if let Some(worker) = &config.worker_listener {
            let (chain, key, host) = worker_tls_files(worker)?;
            let identity = ServerIdentity::from_own_der(chain, key, &host)
                .map_err(|_| OperationError::Unauthorized)?;
            let server = HttpsWorkerServer::open_installed(
                &self.operator.bootstrap,
                identity,
                worker.allowed_networks.clone(),
            )
            .await
            .map_err(|_| OperationError::Unavailable)?;
            self.worker = Some((server, worker.listen));
        }
        Ok(self)
    }
    /// RC-04 offline-validation composition. Exists only in the offline build.
    /// Loopback-only TLS without WebPKI trust, the offline planner, and the
    /// offline runtime over the production registry with the offline
    /// entitlement verifier. Persistent-storage qualification is not required:
    /// offline runs may use disposable storage.
    #[cfg(feature = "offline-validation")]
    pub async fn prepare_offline(config: DeploymentConfig) -> Result<Self, OperationError> {
        use crate::controller_keys::provider_accounts::ProviderRegistry;
        use crate::controller_keys::worker_auth::offline::OfflineFleet;
        use crate::offline::{OfflineGit, OfflinePlanner, OfflineRuntime};
        if !config.is_offline_validation() {
            return Err(OperationError::InvalidConfiguration);
        }
        let operator = HostOperator::open_existing(config).await?;
        let key = operator
            .bootstrap
            .load_existing()
            .await
            .map_err(|_| OperationError::RecoveryRequired)?;
        drop(key);
        let assets = validated_assets(&operator.config).await?;
        let identity = offline_tls_identity(&operator.config)?;
        let billing = std::sync::Arc::new(crate::offline::billing::OfflineBilling::default());
        let registry = std::sync::Arc::new(
            ProviderRegistry::open_offline(&operator.bootstrap)
                .await
                .map_err(|_| OperationError::RecoveryRequired)?
                .with_billing(billing.clone()),
        );
        let host = url::Url::parse(&operator.config.canonical_origin)
            .ok()
            .and_then(|u| u.host_str().map(str::to_owned))
            .ok_or(OperationError::InvalidConfiguration)?;
        let git = std::sync::Arc::new(
            OfflineGit::open(
                &operator.bootstrap,
                registry.clone(),
                operator.store.clone(),
            )
            .await
            .map_err(|_| OperationError::RecoveryRequired)?,
        );
        let planner =
            crate::controller_keys::secret_broker::SecretBroker::open_offline(&operator.bootstrap)
                .await
                .map_err(|_| OperationError::RecoveryRequired)?;
        let fleet = OfflineFleet::open(
            &operator.bootstrap,
            registry.clone(),
            billing,
            git.clone(),
            offline_tls_identity(&operator.config)?,
            host,
        )
        .await
        .map_err(|_| OperationError::RecoveryRequired)?;
        let supervisor = RuntimeSupervisor::new(
            operator.store.clone(),
            OfflineRuntime::new(registry.clone(), fleet.adapter(), &git),
            crate::admission::SystemClock,
            RuntimeConfig {
                idle: Duration::from_secs(1),
                pass: crate::orchestration::PassLimits {
                    // Worker messages arrive only over the worker HTTPS listener;
                    // the loop must not play the worker itself.
                    events: 0,
                    ..Default::default()
                },
                ..RuntimeConfig::default()
            },
        )
        .map_err(|_| OperationError::InvalidConfiguration)?;
        let mut service = Self::build(
            operator,
            identity,
            assets,
            Some(launcher(supervisor)),
            Some(std::sync::Arc::new(OfflinePlanner::new(
                git,
                registry.clone(),
                planner,
            ))),
        )
        .await?;
        HumanBrowserServer::install_provider_registry(&mut service.server, registry)
            .map_err(|_| OperationError::Unavailable)?;
        if let Some(mail) = service.operator.config.offline_email.clone() {
            let mail =
                crate::controller_keys::human_auth::operational_mail::OperationalEmail::offline(
                    &service.operator.bootstrap,
                    mail,
                    &service.operator.config.canonical_origin,
                )
                .await?;
            HumanBrowserServer::install_mail(&mut service.server, std::sync::Arc::new(mail))
                .map_err(|_| OperationError::Unavailable)?;
        }
        service.fleet = Some(fleet);
        Ok(service)
    }
    /// Production composes only [`ClosedRuntime`] and [`ClosedPlanning`]: the loop runs, admits nothing.
    async fn build(
        operator: HostOperator,
        identity: ServerIdentity,
        assets: BrowserAssets,
        runtime: Option<RuntimeLauncher>,
        planning: Option<std::sync::Arc<dyn PlanningAuthority>>,
    ) -> Result<Self, OperationError> {
        let report = readiness(&operator).await?;
        if !report.authentication_available {
            return Err(OperationError::RecoveryRequired);
        }
        let unfinished:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM controller_restore_holds r WHERE NOT EXISTS(SELECT 1 FROM controller_operation_events e WHERE e.request_id=r.restore_id AND e.kind='key_recovered'))").fetch_one(&operator.store.pool).await?;
        if unfinished {
            return Err(OperationError::RecoveryRequired);
        }
        let server = HumanBrowserServer::open_operational(
            &operator.bootstrap,
            identity,
            &operator.config.canonical_origin,
            assets,
            operator.config.email.clone(),
            operator.config.support_url.clone(),
        )
        .await
        .map_err(|_| OperationError::Unavailable)?;
        let mut server = server;
        if let Some(proxy) = &operator.config.reverse_proxy {
            HumanBrowserServer::install_proxy(&mut server, proxy.trusted_addresses.clone())
                .map_err(|_| OperationError::Unavailable)?;
        }
        if let Some(access) = &operator.config.github {
            let github = crate::controller_keys::github_app::GitHubRemote::open_receiver(
                &operator.bootstrap,
                access,
            )
            .await
            .map_err(|_| OperationError::RecoveryRequired)?;
            HumanBrowserServer::install_github(&mut server, std::sync::Arc::new(github))
                .map_err(|_| OperationError::Unavailable)?;
        }
        if let Some(access) = &operator.config.model {
            let registry = crate::controller_keys::provider_accounts::ProviderRegistry::open_live(
                &operator.bootstrap,
                access,
            )
            .await
            .map_err(|_| OperationError::RecoveryRequired)?;
            HumanBrowserServer::install_model(
                &mut server,
                access.clone(),
                std::sync::Arc::new(registry),
            )
            .map_err(|_| OperationError::Unavailable)?;
        }
        if let Some(archive) = operator.activity().await? {
            HumanBrowserServer::install_activity(&mut server, archive)
                .map_err(|_| OperationError::Unavailable)?;
        }
        if let Some(planning) = planning {
            HumanBrowserServer::install_planning(&mut server, planning)
                .map_err(|_| OperationError::Unavailable)?;
        }
        let runtime = match runtime {
            Some(runtime) => runtime,
            None => launcher(
                RuntimeSupervisor::new(
                    operator.store.clone(),
                    ClosedRuntime,
                    crate::admission::SystemClock,
                    RuntimeConfig::default(),
                )
                .map_err(|_| OperationError::InvalidConfiguration)?,
            ),
        };
        Ok(Self {
            operator,
            server,
            runtime,
            worker: None,
            #[cfg(feature = "offline-validation")]
            fleet: None,
        })
    }
    /// Serves the human panel, backups and the closed control loop. No paid
    /// scheduler or provider constructor is started.
    pub async fn serve(
        self,
        shutdown: impl Future<Output = ()> + Send,
    ) -> Result<(), OperationError> {
        let listener = tokio::net::TcpListener::bind(self.operator.config.listen)
            .await
            .map_err(|_| OperationError::Unavailable)?;
        self.serve_listener(listener, shutdown).await
    }
    pub(super) async fn serve_listener(
        self,
        listener: tokio::net::TcpListener,
        shutdown: impl Future<Output = ()> + Send,
    ) -> Result<(), OperationError> {
        // Bound first, so that a wrong worker address stops the start instead of being missed.
        let worker = match self.worker {
            Some((server, address)) => Some((
                server,
                tokio::net::TcpListener::bind(address)
                    .await
                    .map_err(|_| OperationError::Unavailable)?,
            )),
            None => None,
        };
        println!(
            "{{\"event\":\"human_https_listener_bound\",\"billable_execution_allowed\":false}}"
        );
        let (stop, mut stopped) = tokio::sync::watch::channel(false);
        let worker = worker.map(|(server, listener)| {
            println!(
                "{{\"event\":\"worker_https_listener_bound\",\"billable_execution_allowed\":false}}"
            );
            tokio::spawn(server.serve(listener, std::future::pending()))
        });
        let (mode, mut runtime) = (self.runtime)(stop.subscribe());
        println!(
            "{{\"event\":\"control_loop_started\",\"mode\":\"{}\",\"billable_execution_allowed\":false}}",
            match mode {
                RuntimeMode::Closed => "closed",
                RuntimeMode::Synthetic => "synthetic",
            }
        );
        #[cfg(feature = "offline-validation")]
        let fleet = self
            .fleet
            .map(|fleet| tokio::spawn(fleet.run(stop.subscribe())));
        let operator = std::sync::Arc::new(self.operator);
        let backups = operator.clone();
        // Separate from local backups, so that a slow or failing network cannot delay them.
        let mut offsite = operator
            .config
            .offsite_backup
            .is_some()
            .then(|| tokio::spawn(copy_offsite(operator.clone(), stop.subscribe())));
        let background = tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(60));
            loop {
                tokio::select! {_=stopped.changed()=>break,_=interval.tick()=>{}}
                for class in [BackupClass::Frequent, BackupClass::Daily] {
                    if *stopped.borrow() {
                        return;
                    }
                    if backups.scheduled_backup(class).await.is_err() {
                        eprintln!("controller backup verification unavailable");
                    }
                }
                if backups.retain_backups().await.is_err() {
                    eprintln!("controller retention verification unavailable");
                }
            }
        });
        let result = self
            .server
            .serve(listener, shutdown)
            .await
            .map_err(|_| OperationError::Unavailable);
        let _ = stop.send(true);
        // Nobody is admitted there, so no connection is worth waiting for.
        if let Some(worker) = worker {
            worker.abort();
            let _ = worker.await;
        }
        // Durable state is transactional, so aborting a stuck fleet loses no
        // authority; an unfinished attempt is fenced by its lease.
        #[cfg(feature = "offline-validation")]
        if let Some(mut fleet) = fleet
            && tokio::time::timeout(Duration::from_secs(15), &mut fleet)
                .await
                .is_err()
        {
            fleet.abort();
            let _ = fleet.await;
        }
        // A copy is recorded only after its readback, so an aborted one is repeated later.
        if let Some(offsite) = &mut offsite
            && tokio::time::timeout(Duration::from_secs(5), &mut *offsite)
                .await
                .is_err()
        {
            offsite.abort();
            let _ = offsite.await;
        }
        let mut background = background;
        if tokio::time::timeout(Duration::from_secs(15), &mut background)
            .await
            .is_err()
        {
            background.abort();
            let _ = background.await;
            runtime.abort();
            let _ = runtime.await;
            return Err(OperationError::RecoveryRequired);
        }
        // Each pass is transactional, so aborting a stuck loop loses no authority;
        // the stale heartbeat then reads as not running.
        match tokio::time::timeout(Duration::from_secs(15), &mut runtime).await {
            Ok(Ok(RuntimeExit::Stopped)) => {}
            Ok(_) => eprintln!("controller control loop liveness unavailable"),
            Err(_) => {
                runtime.abort();
                let _ = runtime.await;
                return Err(OperationError::RecoveryRequired);
            }
        }
        operator.store.check_integrity().await?;
        operator.store.close().await;
        result
    }
    #[cfg(test)]
    pub(super) async fn fixture(
        operator: HostOperator,
        identity: ServerIdentity,
        assets: BrowserAssets,
    ) -> Result<Self, OperationError> {
        Self::build(operator, identity, assets, None, None).await
    }
    /// Test-only composition with a synthetic control loop and planner.
    #[cfg(test)]
    pub(super) async fn fixture_with<R: RuntimeAuthority, C: RuntimeClock>(
        operator: HostOperator,
        identity: ServerIdentity,
        assets: BrowserAssets,
        runtime: RuntimeSupervisor<R, C>,
        planning: std::sync::Arc<dyn PlanningAuthority>,
    ) -> Result<Self, OperationError> {
        Self::build(
            operator,
            identity,
            assets,
            Some(launcher(runtime)),
            Some(planning),
        )
        .await
    }
}
/// Copies new recovery points off this host. After a failure it waits 1, 2, 4 and 8 minutes,
/// then 15, the interval at which new points appear.
async fn copy_offsite(
    operator: std::sync::Arc<HostOperator>,
    mut stopped: tokio::sync::watch::Receiver<bool>,
) {
    let mut failures = 0u32;
    loop {
        let minutes = match failures {
            0 | 1 => 1,
            2..=4 => 1 << (failures - 1),
            _ => 15,
        };
        tokio::select! {
            _ = stopped.changed() => return,
            _ = tokio::time::sleep(Duration::from_secs(60 * minutes)) => {}
        }
        match operator.copy_offsite().await {
            Ok(_) => failures = 0,
            Err(e) => {
                failures += 1;
                eprintln!("controller off-host backup copy failed: {e}");
            }
        }
    }
}
impl HostOperator {
    pub async fn readiness(&self) -> Result<Readiness, OperationError> {
        self.config.validate_host()?;
        readiness(self).await
    }
}
async fn readiness(op: &HostOperator) -> Result<Readiness, OperationError> {
    op.store.check_integrity().await?;
    op.bootstrap
        .load_existing()
        .await
        .map_err(|_| OperationError::RecoveryRequired)?;
    let auth:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM human_enrollment e JOIN human_login_policy p ON p.singleton=e.singleton WHERE e.state='ready' AND p.password=1)").fetch_one(&op.store.pool).await?;
    let restored: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM controller_restore_holds h WHERE NOT EXISTS(SELECT 1 FROM projects) OR EXISTS(SELECT 1 FROM projects p WHERE NOT EXISTS(SELECT 1 FROM controller_restore_releases r WHERE r.restore_id=h.restore_id AND r.project_id=p.project_id)))")
            .fetch_one(&op.store.pool)
            .await?;
    let backup = op.backup_current().await?;
    let restore_verified: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM controller_operation_events WHERE kind='key_recovered')",
    )
    .fetch_one(&op.store.pool)
    .await?;
    let liveness = op.store.runtime_liveness(now()?).await?;
    Ok(Readiness {
        version: 1,
        configuration_valid: true,
        persistent_storage_qualified: persistent_storage(&op.config)?,
        database_ready: true,
        controller_key_loaded: true,
        authentication_available: auth,
        browser_https_ready: false,
        email_delivery_available: false,
        backup_verified: backup,
        offsite_backup: op.offsite_state().await?,
        restore_last_verified: restore_verified,
        external_reconciliation_required: restored,
        worker_infrastructure_qualified: false,
        provider_entitlement_verified: false,
        financial_hard_gate_ready: true,
        billable_execution_allowed: false,
        activity_checkpoint: op.activity_state().await?,
        control_loop_running: liveness.control_loop_running,
        control_loop_mode: liveness.mode,
        qualification_blockers: crate::controller_keys::qualification::REQUIRED.to_vec(),
    })
}
fn persistent_storage(config: &DeploymentConfig) -> Result<bool, OperationError> {
    for p in [
        config
            .database
            .parent()
            .ok_or(OperationError::UnsafeFilesystem)?,
        config.custody.as_path(),
        config.backup_destination.as_path(),
        config
            .backup_key
            .parent()
            .ok_or(OperationError::UnsafeFilesystem)?,
    ] {
        if !files::PrivateDirectory::open(p)?.persistent()? {
            return Ok(false);
        }
    }
    Ok(true)
}
fn tls_identity(config: &DeploymentConfig) -> Result<ServerIdentity, OperationError> {
    let (chain, key, host) = tls_files(config)?;
    if config.reverse_proxy.is_some() {
        ServerIdentity::from_own_der(chain, key, &host)
    } else {
        ServerIdentity::from_der(chain, key, &host)
    }
    .map_err(|_| OperationError::Unauthorized)
}
/// The most certificates the controller serves, counted over all configured files.
const MAX_CHAIN: usize = 8;
/// Every configured certificate, leaf first. One file holds one or more DER certificates
/// back to back, so a renewal may change the chain length without a configuration change.
fn certificate_chain(
    files: &[PathBuf],
) -> Result<Vec<rustls::pki_types::CertificateDer<'static>>, OperationError> {
    let mut chain = Vec::new();
    for path in files {
        let bytes = files::private_file(path, 16384)?;
        let mut rest = &bytes[..];
        // An empty file is an error, not an absent certificate.
        loop {
            let length = der_sequence(rest).ok_or(OperationError::InvalidConfiguration)?;
            if chain.len() == MAX_CHAIN {
                return Err(OperationError::InvalidConfiguration);
            }
            let (certificate, next) = rest.split_at(length);
            chain.push(certificate.to_vec().into());
            rest = next;
            if rest.is_empty() {
                break;
            }
        }
    }
    Ok(chain)
}
/// Length of the DER SEQUENCE at the start of `bytes`, header included, if it is complete.
/// Only the split is decided here; chain verification parses the certificates themselves.
fn der_sequence(bytes: &[u8]) -> Option<usize> {
    let (header, content) = match *bytes {
        [0x30, n @ 0..=0x7f, ..] => (2, usize::from(n)),
        [0x30, 0x81, n, ..] => (3, usize::from(n)),
        [0x30, 0x82, high, low, ..] => (4, usize::from(u16::from_be_bytes([high, low]))),
        _ => return None,
    };
    let length = header + content;
    (length <= bytes.len()).then_some(length)
}
type TlsFiles = (
    Vec<rustls::pki_types::CertificateDer<'static>>,
    rustls::pki_types::PrivateKeyDer<'static>,
    String,
);
/// The configured certificate chain, private key and canonical host name, as read by `serve`.
pub(super) fn tls_files(config: &DeploymentConfig) -> Result<TlsFiles, OperationError> {
    identity_files(
        &config.certificate_chain,
        &config.tls_key,
        &config.canonical_origin,
    )
}
/// The same for the worker listener, which has exactly one certificate.
pub(super) fn worker_tls_files(worker: &WorkerListenerConfig) -> Result<TlsFiles, OperationError> {
    let files = identity_files(
        std::slice::from_ref(&worker.certificate),
        &worker.tls_key,
        &worker.origin,
    )?;
    if files.0.len() != 1 {
        return Err(OperationError::InvalidConfiguration);
    }
    Ok(files)
}
fn identity_files(
    certificates: &[PathBuf],
    key: &Path,
    origin: &str,
) -> Result<TlsFiles, OperationError> {
    let chain = certificate_chain(certificates)?;
    let key = private_key(key)?;
    let origin = url::Url::parse(origin).map_err(|_| OperationError::InvalidConfiguration)?;
    let host = origin
        .host_str()
        .ok_or(OperationError::InvalidConfiguration)?
        .to_owned();
    Ok((chain, key, host))
}
fn private_key(path: &Path) -> Result<rustls::pki_types::PrivateKeyDer<'static>, OperationError> {
    let bytes = files::private_file(path, 16384)?;
    Ok(rustls::pki_types::PrivateKeyDer::try_from(&bytes[..])
        .map_err(|_| OperationError::InvalidConfiguration)?
        .clone_key())
}
#[cfg(feature = "offline-validation")]
fn offline_tls_identity(config: &DeploymentConfig) -> Result<ServerIdentity, OperationError> {
    let chain = certificate_chain(&config.certificate_chain)?;
    ServerIdentity::offline(chain, private_key(&config.tls_key)?)
        .map_err(|_| OperationError::InvalidConfiguration)
}
async fn validated_assets(config: &DeploymentConfig) -> Result<BrowserAssets, OperationError> {
    if asset_digest(&config.assets)? != config.asset_sha256 {
        return Err(OperationError::Integrity);
    }
    BrowserAssets::load(&config.assets)
        .await
        .map_err(|_| OperationError::Integrity)
}
/// Nonsecret digest to pin the reviewed browser build in host configuration:
/// every served file (ADR 0051 code-split distribution, at most 128 files).
pub fn asset_digest(directory: &Path) -> Result<String, OperationError> {
    use std::os::unix::fs::MetadataExt;
    let mut entries = std::fs::read_dir(directory)
        .map_err(|_| OperationError::UnsafeFilesystem)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| OperationError::UnsafeFilesystem)?;
    if !(5..=128).contains(&entries.len()) {
        return Err(OperationError::Integrity);
    }
    entries.sort_by_key(|e| e.file_name());
    let mut hash = Sha256::new();
    hash.update(b"rolvya/browser-distribution/v1\0");
    for e in entries {
        let m =
            std::fs::symlink_metadata(e.path()).map_err(|_| OperationError::UnsafeFilesystem)?;
        if !m.is_file()
            || m.nlink() != 1
            || m.mode() & 0o022 != 0
            || (m.uid() != 0 && m.uid() != rustix::process::geteuid().as_raw())
            || m.len() > 4 * 1024 * 1024
        {
            return Err(OperationError::UnsafeFilesystem);
        }
        let name = e
            .file_name()
            .into_string()
            .map_err(|_| OperationError::Integrity)?;
        match asset_kind(&name) {
            Some((_, limit)) if m.len() <= limit => {}
            _ => return Err(OperationError::Integrity),
        }
        let b = std::fs::read(e.path()).map_err(|_| OperationError::Storage)?;
        if b.len() as u64 != m.len() {
            return Err(OperationError::Integrity);
        }
        hash.update((name.len() as u64).to_be_bytes());
        hash.update(name.as_bytes());
        hash.update((b.len() as u64).to_be_bytes());
        hash.update(b);
    }
    Ok(hex(&hash.finalize()))
}
